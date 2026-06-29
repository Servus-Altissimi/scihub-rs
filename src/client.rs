use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use scraper::{Html, Selector};

use crate::error::{Error, Result};

// Google Scholar search endpoint.
pub const SCHOLARS_BASE_URL: &str = "https://scholar.google.com/scholar";

// Scraped to find live Sci-Hub mirrors clunky yet up-to-date
pub const WIKIPEDIA_SCIHUB_URL: &str = "https://en.wikipedia.org/wiki/Sci-Hub";

// User-Agents to pick from, one per client. Full strings, since truncated
// UAs are an obvious bot tell.
pub const USER_AGENTS: [&str; 20] = [
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Safari/537.36",
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Gecko/20100101 Firefox/125.0",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Gecko/20100101 Firefox/124.0",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:125.0) Gecko/20100101 Firefox/125.0",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 14.4; rv:125.0) Gecko/20100101 Firefox/125.0",
    "Mozilla/5.0 (X11; Linux x86_64; rv:125.0) Gecko/20100101 Firefox/125.0",
    "Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:124.0) Gecko/20100101 Firefox/124.0",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Safari/605.1.15",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.3 Safari/605.1.15",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_4_1) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4.1 Safari/605.1.15",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36 Edg/124.0.0.0",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 13_6) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/123.0.0.0 Safari/537.36",
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/121.0.0.0 Safari/537.36",
];

fn random_user_agent() -> &'static str {
    USER_AGENTS[fastrand::usize(..USER_AGENTS.len())]
}

/// Async Sci-Hub client.
///
/// Discovers mirrors when built, searches Google Scholar, and fetches papers
/// by DOI, PMID, or URL. Fetch and download rotate mirrors, so they take
/// &mut self.
pub struct SciHub {
    pub(crate) http: reqwest::Client,
    // Remaining mirrors, index 0 is active.
    pub(crate) available_base_url_list: Vec<String>,
    // Active mirror, always trailing-slashed.
    pub(crate) base_url: String,
    // Kept so the client can be rebuilt when it changes.
    pub(crate) proxy: Option<String>,
}

impl SciHub {
    /// Build a client and discover mirrors. Does network I/O. First mirror
    /// found becomes the active one.
    pub async fn new() -> Result<Self> {
        let http = build_http(None)?;
        let available_base_url_list = get_available_scihub_urls(&http).await?;
        let base_url = format!("{}/", available_base_url_list.first().ok_or(Error::OutOfUrls)?);
        Ok(Self {
            http,
            available_base_url_list,
            base_url,
            proxy: None,
        })
    }

    /// Set a proxy for later requests. Takes any reqwest scheme. 
    pub fn set_proxy(&mut self, proxy: &str) -> Result<()> {
        self.proxy = Some(proxy.to_owned());
        self.http = build_http(self.proxy.as_deref())?;
        Ok(())
    }

    // Drop the current mirror and move to the next. Errors when none left.
    pub(crate) fn change_base_url(&mut self) -> Result<()> {
        if self.available_base_url_list.is_empty() {
            return Err(Error::OutOfUrls);
        }
        self.available_base_url_list.remove(0);
        let next = self.available_base_url_list.first().ok_or(Error::OutOfUrls)?;
        self.base_url = format!("{}/", next);
        Ok(())
    }
}

// Build a reqwest client with headers and optional proxy.

// accept_invalid_certs is on because Sci-Hub mirrors serve incomplete cert
// chains that reqwest won't follow. Insecure imo.
pub(crate) fn build_http(proxy: Option<&str>) -> Result<reqwest::Client> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(random_user_agent()));
    // Headers a real browser sends on a top-level navigation. Sec-CH-UA is
    // skipped (Chromium-only, would clash with our Firefox/Safari UAs).
    // Accept-Encoding is left to reqwest's gzip feature.
    for (name, value) in [
        (
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
        ),
        ("Accept-Language", "en-US,en;q=0.9"),
        ("Upgrade-Insecure-Requests", "1"),
        ("Sec-Fetch-Dest", "document"),
        ("Sec-Fetch-Mode", "navigate"),
        ("Sec-Fetch-Site", "none"),
        ("Sec-Fetch-User", "?1"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }

    let mut builder = reqwest::Client::builder()
        .default_headers(headers)
        .gzip(true)
        .danger_accept_invalid_certs(true);

    if let Some(p) = proxy {
        let proxy = reqwest::Proxy::all(p).map_err(|e| Error::InvalidProxy(e.to_string()))?;
        builder = builder.proxy(proxy);
    }

    Ok(builder.build()?)
}

// Fetch the mirror list page and extract live mirror origins.
async fn get_available_scihub_urls(http: &reqwest::Client) -> Result<Vec<String>> {
    let body = http.get(WIKIPEDIA_SCIHUB_URL).send().await?.text().await?;
    Ok(extract_mirror_urls(&body))
}

// Parse mirror origins from an HTML page. Keeps anchors whose host contains
// "sci-hub.", normalizes each to scheme://host (dropping paths like /index),
// and dedups by host preferring https.
pub(crate) fn extract_mirror_urls(html: &str) -> Vec<String> {
    // Parser isn't Send, so keep it scoped.
    let hrefs: Vec<String> = {
        let doc = Html::parse_document(html);
        let selector = Selector::parse("a[href]").unwrap();
        doc.select(&selector)
            .filter_map(|a| a.value().attr("href"))
            .map(|href| href.to_owned())
            .collect()
    };

    let mut out: Vec<String> = Vec::new();
    for href in hrefs {
        let Ok(url) = url::Url::parse(&href) else {
            continue;
        };
        let Some(host) = url.host_str() else { continue };
        if !host.contains("sci-hub.") {
            continue;
        }
        let scheme = url.scheme();
        if scheme != "http" && scheme != "https" {
            continue;
        }
        let origin = format!("{}://{}", scheme, host);

        // Dedup by host, preferring an https origin over an existing http one.
        if let Some(slot) = out.iter_mut().find(|u| u.ends_with(host)) {
            if scheme == "https" && slot.starts_with("http://") {
                *slot = origin;
            }
        } else {
            out.push(origin);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Mimics the Wikipedia infobox URL row: /index paths, an http+https dup
    // for one mirror, plus unrelated links that must be filtered out.
    const SAMPLE: &str = r#"<table class="infobox">
      <tr><th>URL</th><td>
        <a class="external text" href="http://sci-hub.ru/index">sci-hub.ru</a>
        <a class="external text" href="https://sci-hub.ru/index">sci-hub.ru</a>
        <a class="external text" href="https://sci-hub.su/index">sci-hub.su</a>
        <a class="external text" href="https://sci-hub.st/index">sci-hub.st</a>
        <a class="external text" href="https://sci-hub.red/index">sci-hub.red</a>
        <a class="external text" href="https://sci-hub.box/index">sci-hub.box</a>
      </td></tr>
      <tr><td>
        <a href="https://en.wikipedia.org/wiki/Alexandra_Elbakyan">Owner</a>
        <a href="/wiki/Shadow_library">Type</a>
      </td></tr>
    </table>"#;

    #[test]
    fn user_agents_are_complete_browser_strings() {
        for ua in USER_AGENTS {
            assert!(ua.starts_with("Mozilla/5.0"), "bad prefix: {ua}");
            // A real UA carries a full engine+browser tail, not a bare
            // "AppleWebKit/537.36". Require a recognizable browser token.
            let complete = ua.contains("Firefox/")
                || (ua.contains("Chrome/") && ua.contains("Safari/"))
                || (ua.contains("Version/") && ua.contains("Safari/"));
            assert!(complete, "truncated/unrealistic UA: {ua}");
            assert!(
                !ua.ends_with("AppleWebKit/537.36"),
                "UA truncated at AppleWebKit: {ua}"
            );
        }
    }

    #[test]
    fn extracts_normalized_deduped_mirror_origins() {
        let urls = extract_mirror_urls(SAMPLE);
        assert_eq!(
            urls,
            vec![
                "https://sci-hub.ru",
                "https://sci-hub.su",
                "https://sci-hub.st",
                "https://sci-hub.red",
                "https://sci-hub.box",
            ]
        );
    }
}
