use std::path::{Path, PathBuf};

use md5::{Digest, Md5};
use regex::Regex;
use reqwest::header::CONTENT_TYPE;
use scraper::{Html, Selector};

use crate::client::SciHub;
use crate::error::{Error, Result};

/// A fetched paper.
#[derive(Debug, Clone)]
pub struct FetchedPaper {
    pub pdf: Vec<u8>,
    pub url: String,
    /// Filename: md5 then last 20 chars of the url.
    pub name: String,
}

/// Kind of paper identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdKind {
    UrlDirect,
    UrlNonDirect,
    Pmid,
    Doi,
}

const MAX_ATTEMPTS: usize = 10;

impl SciHub {
    /// Fetch a paper by DOI, PMID, or URL. A non-PDF response means a captcha,
    /// so the mirror is rotated and an error returned.
    pub async fn fetch(&mut self, identifier: &str) -> Result<FetchedPaper> {
        let url = match self.get_direct_url(identifier).await {
            Ok(url) => url,
            // Captcha: rotate to the next mirror, then surface the cause.
            Err(e @ Error::CaptchaNeeded { .. }) => {
                self.change_base_url()?;
                return Err(e);
            }
            Err(e) => return Err(e),
        };

        let res = self.http.get(&url).send().await?;
        let final_url = res.url().to_string();
        let is_pdf = res
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| v == "application/pdf")
            .unwrap_or(false);

        if !is_pdf {
            self.change_base_url()?;
            return Err(Error::CaptchaNeeded {
                identifier: identifier.to_owned(),
                url,
            });
        }

        let content = res.bytes().await?.to_vec();
        let name = generate_name(&final_url, &content);
        Ok(FetchedPaper {
            pdf: content,
            url,
            name,
        })
    }

    /// Fetch a paper and write it under destination, retrying up to
    /// MAX_ATTEMPTS times across mirrors.
    pub async fn download(
        &mut self,
        identifier: &str,
        destination: impl AsRef<Path>,
        path: Option<&str>,
    ) -> Result<FetchedPaper> {
        let mut last_err = None;
        let mut captcha_err = None;
        for attempt in 0..MAX_ATTEMPTS {
            match self.fetch(identifier).await {
                Ok(paper) => {
                    let filename = path.unwrap_or(&paper.name);
                    let dest: PathBuf = destination.as_ref().join(filename);
                    save(&paper.pdf, &dest)?;
                    return Ok(paper);
                }
                Err(e) => {
                    // Captcha outranks a trailing "not found" as the reported cause.
                    if matches!(e, Error::CaptchaNeeded { .. }) {
                        captcha_err = Some(e);
                    } else {
                        last_err = Some(e);
                    }
                    let delay = std::time::Duration::from_millis(100 * (attempt as u64 + 1));
                    tokio::time::sleep(delay).await;
                }
            }
        }
        Err(final_download_error(captcha_err, last_err))
    }

    // Direct urls pass through, everything else resolves via Sci-Hub. doi.org
    // links are normalized to bare DOIs first.
    pub(crate) async fn get_direct_url(&self, identifier: &str) -> Result<String> {
        let identifier = normalize_identifier(identifier);
        match classify(&identifier) {
            IdKind::UrlDirect => Ok(identifier),
            _ => self.search_direct_url(&identifier).await,
        }
    }

    // The paper sits in an iframe, so return its src. A captcha page (no iframe)
    // becomes CaptchaNeeded so callers can rotate mirrors.
    async fn search_direct_url(&self, identifier: &str) -> Result<String> {
        let page_url = format!("{}{}", self.base_url, identifier);
        let body = self.http.get(&page_url).send().await?.text().await?;

        match resolve_direct_url(&body) {
            Resolved::Direct(src) => Ok(src),
            Resolved::Captcha => Err(Error::CaptchaNeeded {
                identifier: identifier.to_owned(),
                url: page_url,
            }),
            Resolved::None => Err(Error::NoDirectUrl(identifier.to_owned())),
        }
    }
}

// Outcome of parsing a mirror's identifier page.
#[derive(Debug, PartialEq, Eq)]
enum Resolved {
    // iframe src for the PDF (protocol-relative links fixed to http).
    Direct(String),
    // Mirror served a captcha challenge instead of the article.
    Captcha,
    // Neither an iframe nor a captcha was found.
    None,
}

// Captcha pages POST to a /captcha/solution/<id> endpoint, a stable marker.
fn resolve_direct_url(html: &str) -> Resolved {
    let src = {
        let doc = Html::parse_document(html);
        let sel = Selector::parse("iframe").unwrap();
        doc.select(&sel)
            .next()
            .and_then(|f| f.value().attr("src"))
            .map(|s| {
                if s.starts_with("//") {
                    format!("http:{}", s)
                } else {
                    s.to_owned()
                }
            })
    };

    match src {
        Some(s) => Resolved::Direct(s),
        None if html.contains("/captcha/") => Resolved::Captcha,
        None => Resolved::None,
    }
}

// Strip a doi.org / dx.doi.org resolver prefix so the link routes through the
// mirror as a bare DOI rather than being concatenated onto the mirror URL.
fn normalize_identifier(identifier: &str) -> String {
    let s = identifier.trim();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return rest.to_string();
        }
    }
    s.to_string()
}

/// Classify an identifier as a URL, PMID, or DOI.
pub fn classify(identifier: &str) -> IdKind {
    if identifier.starts_with("http") {
        if identifier.ends_with("pdf") {
            IdKind::UrlDirect
        } else {
            IdKind::UrlNonDirect
        }
    } else if !identifier.is_empty() && identifier.chars().all(|c| c.is_ascii_digit()) {
        IdKind::Pmid
    } else {
        IdKind::Doi
    }
}

/// Filename for a paper: md5 of content, a dash, last 20 chars of url basename.
pub fn generate_name(url: &str, content: &[u8]) -> String {
    let basename = url.rsplit('/').next().unwrap_or(url);
    let re = Regex::new("#view=(.+)").unwrap();
    let basename = re.replace(basename, "");

    let hash = hex::encode(Md5::digest(content));

    let tail: String = {
        let chars: Vec<char> = basename.chars().collect();
        let start = chars.len().saturating_sub(20);
        chars[start..].iter().collect()
    };

    format!("{}-{}", hash, tail)
}

// Prefer a captcha cause over a trailing "not found": it means mirrors walled
// us rather than the paper being absent.
fn final_download_error(captcha_err: Option<Error>, last_err: Option<Error>) -> Error {
    captcha_err.or(last_err).unwrap_or(Error::OutOfUrls)
}

fn save(data: &[u8], path: &Path) -> Result<()> {
    std::fs::write(path, data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_iframe_src_fixing_protocol_relative() {
        let html = r#"<html><body><iframe src="//sci-hub.ru/downloads/x.pdf"></iframe></body></html>"#;
        assert_eq!(
            resolve_direct_url(html),
            Resolved::Direct("http://sci-hub.ru/downloads/x.pdf".to_owned())
        );
    }

    #[test]
    fn detects_captcha_page_without_iframe() {
        let html = r#"<html><body><div id="captcha"></div>
            <script>fetch('/captcha/solution/17279210', {})</script></body></html>"#;
        assert_eq!(resolve_direct_url(html), Resolved::Captcha);
    }

    #[test]
    fn reports_none_when_neither_iframe_nor_captcha() {
        let html = r#"<html><body><p>article not found</p></body></html>"#;
        assert_eq!(resolve_direct_url(html), Resolved::None);
    }

    #[test]
    fn strips_doi_resolver_prefix_to_bare_doi() {
        assert_eq!(
            normalize_identifier("https://doi.org/10.1590/S1414-753X2012000200010"),
            "10.1590/S1414-753X2012000200010"
        );
        assert_eq!(
            normalize_identifier("http://dx.doi.org/10.2/Y"),
            "10.2/Y"
        );
        assert_eq!(normalize_identifier("  https://doi.org/10.3/z  "), "10.3/z");
    }

    #[test]
    fn final_error_prefers_captcha_over_not_found() {
        let captcha = Error::CaptchaNeeded {
            identifier: "10.1/x".into(),
            url: "https://sci-hub.ru/10.1/x".into(),
        };
        let not_found = Error::NoDirectUrl("10.1/x".into());
        let picked = final_download_error(Some(captcha), Some(not_found));
        assert!(matches!(picked, Error::CaptchaNeeded { .. }));
    }

    #[test]
    fn final_error_falls_back_to_last_when_no_captcha() {
        let not_found = Error::NoDirectUrl("10.1/x".into());
        let picked = final_download_error(None, Some(not_found));
        assert!(matches!(picked, Error::NoDirectUrl(_)));
    }

    #[test]
    fn final_error_defaults_to_out_of_urls() {
        let picked = final_download_error(None, None);
        assert!(matches!(picked, Error::OutOfUrls));
    }

    #[test]
    fn leaves_bare_doi_pmid_and_real_urls_untouched() {
        assert_eq!(normalize_identifier("10.1038/nphys1170"), "10.1038/nphys1170");
        assert_eq!(normalize_identifier("12345678"), "12345678");
        assert_eq!(
            normalize_identifier("https://example.com/paper.pdf"),
            "https://example.com/paper.pdf"
        );
    }
}
