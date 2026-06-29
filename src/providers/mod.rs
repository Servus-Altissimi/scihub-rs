use std::collections::HashMap;

use crate::error::{Error, Result};
use futures::future::join_all;
use reqwest::Client;

pub mod openalex;
pub mod semantic_scholar;
pub mod crossref;
pub mod arxiv;
pub mod europepmc;

#[derive(Debug, Clone)]
pub struct RawPaper {
    pub title: String,
    pub abstract_text: String,
    pub doi: Option<String>,
    pub url: String,
    pub year: Option<i32>,
    pub source: String,
}

#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    async fn search(&self, subject: &str, max: usize) -> Result<Vec<RawPaper>>;
}

// Build an Error::Provider tagged with the provider name.
// Note: the struct field is `provider` (not `source`) because thiserror
// reserves `source` for fields implementing std::error::Error.
pub(crate) fn provider_err(name: &str, e: impl std::fmt::Display) -> Error {
    Error::Provider {
        provider: name.to_string(),
        message: e.to_string(),
    }
}

/// Normalize a DOI: trim, lowercase, strip scheme/host and doi: prefix.
pub fn normalize_doi(doi: &str) -> String {
    let mut s = doi.trim().to_lowercase();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "http://dx.doi.org/",
        "https://dx.doi.org/",
        "doi:",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    s.trim().to_string()
}

/// Merge papers from all providers, deduping by normalized DOI when present,
/// else by normalized title plus year. On collision keep the longer abstract.
pub fn merge_dedup(papers: Vec<RawPaper>) -> Vec<RawPaper> {
    fn key(p: &RawPaper) -> String {
        match &p.doi {
            Some(d) => format!("doi:{}", normalize_doi(d)),
            None => {
                let title = p
                    .title
                    .to_lowercase()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if title.is_empty() {
                    format!("url:{}", p.url)
                } else {
                    format!(
                        "title:{}|{}",
                        title,
                        p.year.map(|y| y.to_string()).unwrap_or_default()
                    )
                }
            }
        }
    }

    let mut map: HashMap<String, RawPaper> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for mut p in papers {
        if let Some(d) = &p.doi {
            p.doi = Some(normalize_doi(d));
        }
        let k = key(&p);
        match map.get_mut(&k) {
            Some(existing) => {
                if p.abstract_text.len() > existing.abstract_text.len() {
                    existing.abstract_text = p.abstract_text;
                }
            }
            None => {
                order.push(k.clone());
                map.insert(k, p);
            }
        }
    }
    order.into_iter().filter_map(|k| map.remove(&k)).collect()
}

/// Construct enabled providers from a comma-separated sources string.
pub fn build_providers(
    sources: &str,
    client: Client,
    mailto: String,
    s2_key: String,
) -> (Vec<Box<dyn Provider>>, Vec<String>) {
    let mut providers: Vec<Box<dyn Provider>> = Vec::new();
    let mut skipped = Vec::new();
    for raw in sources.split(',') {
        let name = raw.trim().to_lowercase();
        if name.is_empty() {
            continue;
        }
        match name.as_str() {
            "openalex" => providers.push(Box::new(openalex::OpenAlex::new(
                client.clone(),
                mailto.clone(),
            ))),
            "semantic_scholar" => providers.push(Box::new(
                semantic_scholar::SemanticScholar::new(client.clone(), s2_key.clone()),
            )),
            "crossref" => providers.push(Box::new(crossref::Crossref::new(
                client.clone(),
                mailto.clone(),
            ))),
            "arxiv" => providers.push(Box::new(arxiv::Arxiv::new(client.clone()))),
            "europepmc" => providers.push(Box::new(europepmc::EuropePmc::new(client.clone()))),
            other => skipped.push(other.to_string()),
        }
    }
    (providers, skipped)
}

/// Result of a gather run: merged papers plus per-provider failures.
#[derive(Debug)]
pub struct Gathered {
    pub papers: Vec<RawPaper>,
    pub failures: Vec<(String, String)>,
}

/// Run all providers concurrently, merge + dedup the successes, truncate to max. 
/// Per-provider failures are collected into `failures`. 
pub async fn gather_papers(
    providers: Vec<Box<dyn Provider>>,
    subject: &str,
    max: usize,
) -> Result<Gathered> {
    let futures = providers.iter().map(|p| {
        let name = p.name().to_string();
        async move {
            let r = p.search(subject, max).await;
            (name, r)
        }
    });
    let results = join_all(futures).await;

    let mut all = Vec::new();
    let mut failures = Vec::new();
    let mut ok_count = 0usize;
    for (name, res) in results {
        match res {
            Ok(mut papers) => {
                ok_count += 1;
                all.append(&mut papers);
            }
            Err(e) => failures.push((name, e.to_string())),
        }
    }
    if ok_count == 0 {
        return Err(Error::Provider {
            provider: "all".to_string(),
            message: "all providers failed".to_string(),
        });
    }
    let mut papers = merge_dedup(all);
    papers.truncate(max);
    Ok(Gathered { papers, failures })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_scheme_and_lowercases() {
        assert_eq!(normalize_doi("https://doi.org/10.1234/ABc"), "10.1234/abc");
        assert_eq!(normalize_doi("http://dx.doi.org/10.1/X"), "10.1/x");
        assert_eq!(normalize_doi("  10.5/Y  "), "10.5/y");
        assert_eq!(normalize_doi("doi:10.7/Z"), "10.7/z");
    }

    fn paper(doi: Option<&str>, title: &str, abstract_text: &str, source: &str) -> RawPaper {
        RawPaper {
            title: title.into(),
            abstract_text: abstract_text.into(),
            doi: doi.map(|d| d.into()),
            url: "u".into(),
            year: None,
            source: source.into(),
        }
    }

    #[test]
    fn dedup_by_doi_keeps_richer_abstract() {
        let input = vec![
            paper(Some("https://doi.org/10.1/A"), "T", "short", "openalex"),
            paper(Some("10.1/a"), "T", "a much longer abstract body", "crossref"),
        ];
        let out = merge_dedup(input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].abstract_text, "a much longer abstract body");
    }

    #[test]
    fn dedup_falls_back_to_title_when_no_doi() {
        let input = vec![
            paper(None, "Same  Title", "x", "arxiv"),
            paper(None, "same title", "y", "europepmc"),
        ];
        let out = merge_dedup(input);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn distinct_papers_are_kept() {
        let input = vec![
            paper(Some("10.1/a"), "A", "x", "openalex"),
            paper(Some("10.2/b"), "B", "y", "crossref"),
        ];
        assert_eq!(merge_dedup(input).len(), 2);
    }

    struct OkProvider(&'static str, Vec<RawPaper>);

    #[async_trait::async_trait]
    impl Provider for OkProvider {
        fn name(&self) -> &str {
            self.0
        }
        async fn search(&self, _subject: &str, _max: usize) -> Result<Vec<RawPaper>> {
            Ok(self.1.clone())
        }
    }

    struct ErrProvider(&'static str);

    #[async_trait::async_trait]
    impl Provider for ErrProvider {
        fn name(&self) -> &str {
            self.0
        }
        async fn search(&self, _subject: &str, _max: usize) -> Result<Vec<RawPaper>> {
            Err(provider_err(self.0, "boom"))
        }
    }

    #[tokio::test]
    async fn gather_merges_and_truncates() {
        let providers: Vec<Box<dyn Provider>> = vec![
            Box::new(OkProvider("a", vec![paper(Some("10.1/a"), "A", "x", "a")])),
            Box::new(OkProvider("b", vec![paper(Some("10.2/b"), "B", "y", "b")])),
        ];
        let out = gather_papers(providers, "q", 1).await.unwrap();
        assert_eq!(out.papers.len(), 1);
        assert!(out.failures.is_empty());
    }

    #[tokio::test]
    async fn gather_records_failures_but_keeps_successes() {
        let providers: Vec<Box<dyn Provider>> = vec![
            Box::new(OkProvider("a", vec![paper(Some("10.1/a"), "A", "x", "a")])),
            Box::new(ErrProvider("b")),
        ];
        let out = gather_papers(providers, "q", 10).await.unwrap();
        assert_eq!(out.papers.len(), 1);
        assert_eq!(out.failures.len(), 1);
        assert_eq!(out.failures[0].0, "b");
    }

    #[tokio::test]
    async fn gather_errors_when_all_fail() {
        let providers: Vec<Box<dyn Provider>> =
            vec![Box::new(ErrProvider("a")), Box::new(ErrProvider("b"))];
        let err = gather_papers(providers, "q", 10).await.unwrap_err();
        assert!(matches!(err, Error::Provider { ref provider, ref message }
            if provider == "all" && message == "all providers failed"));
    }

    #[tokio::test]
    async fn gather_with_no_providers_errors() {
        let providers: Vec<Box<dyn Provider>> = vec![];
        let err = gather_papers(providers, "q", 10).await.unwrap_err();
        assert!(matches!(err, Error::Provider { .. }));
    }
}
