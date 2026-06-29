use scraper::{Html, Selector};

use crate::client::{SciHub, SCHOLARS_BASE_URL};
use crate::error::Result;

/// A Google Scholar search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paper {
    pub name: String,
    pub url: String,
}

impl SciHub {
    /// Search Google Scholar for up to limit results.
    ///
    /// Pages in steps of 10 until enough results are found or a page comes back
    /// empty. A captcha gives an error, no results gives an empty vec.
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Paper>> {
        let mut results: Vec<Paper> = Vec::new();
        let mut start = 0;

        loop {
            let start_s = start.to_string();
            let url = reqwest::Url::parse_with_params(
                SCHOLARS_BASE_URL,
                &[("q", query), ("start", start_s.as_str())],
            )?;
            let body = self.http.get(url).send().await?.text().await?;

            // Parser isn't Send, so collect results before the next await.
            let page = parse_results_page(&body);

            if page.is_empty() {
                if body.contains("CAPTCHA") {
                    // Scholar walled us. Fall back to providers if compiled in.
                    #[cfg(feature = "providers")]
                    return self.search_via_providers(query, limit).await;
                    #[cfg(not(feature = "providers"))]
                    return Err(crate::error::Error::SearchCaptcha(query.to_owned()));
                }
                return Ok(results);
            }

            for paper in page {
                results.push(paper);
                if results.len() >= limit {
                    results.truncate(limit);
                    return Ok(results);
                }
            }

            start += 10;
        }
    }

    /// Fallback search via the no-key metadata providers (crossref, arxiv,
    /// openalex, europepmc) when Google Scholar serves a captcha.
    #[cfg(feature = "providers")]
    async fn search_via_providers(&self, query: &str, limit: usize) -> Result<Vec<Paper>> {
        let (providers, _skipped) = crate::providers::build_providers(
            "crossref,arxiv,openalex,europepmc",
            self.http.clone(),
            String::new(),
            String::new(),
        );
        let gathered = crate::providers::gather_papers(providers, query, limit).await?;
        Ok(raw_to_papers(gathered.papers))
    }
}

// Map provider RawPapers onto the leaner search Paper shape (title -> name).
#[cfg(feature = "providers")]
fn raw_to_papers(raw: Vec<crate::providers::RawPaper>) -> Vec<Paper> {
    raw.into_iter()
        .map(|p| Paper {
            name: p.title,
            url: p.url,
        })
        .collect()
}

// Pull papers out of one results page. Skip entries with a nested table.
// Prefer the PDF link, fall back to the title link.
fn parse_results_page(html: &str) -> Vec<Paper> {
    let doc = Html::parse_document(html);
    let result_sel = Selector::parse("div.gs_r").unwrap();
    let table_sel = Selector::parse("table").unwrap();
    let pdf_sel = Selector::parse("div.gs_ggs.gs_fl a").unwrap();
    let title_sel = Selector::parse("h3.gs_rt").unwrap();
    let title_link_sel = Selector::parse("h3.gs_rt a").unwrap();

    let mut papers = Vec::new();

    for entry in doc.select(&result_sel) {
        if entry.select(&table_sel).next().is_some() {
            continue;
        }

        let source = entry
            .select(&pdf_sel)
            .next()
            .and_then(|a| a.value().attr("href"))
            .or_else(|| {
                entry
                    .select(&title_link_sel)
                    .next()
                    .and_then(|a| a.value().attr("href"))
            });

        let Some(source) = source else { continue };

        let name = entry
            .select(&title_sel)
            .next()
            .map(|h| h.text().collect::<String>())
            .unwrap_or_default();

        papers.push(Paper {
            name,
            url: source.to_owned(),
        });
    }

    papers
}

#[cfg(all(test, feature = "providers"))]
mod tests {
    use super::*;
    use crate::providers::RawPaper;

    #[test]
    fn maps_raw_papers_to_search_papers() {
        let raw = vec![RawPaper {
            title: "Entanglement Entropy".into(),
            abstract_text: "body".into(),
            doi: Some("10.1/x".into()),
            url: "https://example.org/x".into(),
            year: Some(2020),
            source: "crossref".into(),
        }];
        let papers = raw_to_papers(raw);
        assert_eq!(
            papers,
            vec![Paper {
                name: "Entanglement Entropy".into(),
                url: "https://example.org/x".into(),
            }]
        );
    }
}
