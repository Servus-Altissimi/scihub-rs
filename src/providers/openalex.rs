use std::collections::HashMap;

use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;

use crate::error::Result;
use crate::providers::{provider_err, Provider, RawPaper};

#[derive(Deserialize)]
struct OaResponse {
    results: Vec<OaWork>,
}

#[derive(Deserialize)]
struct OaWork {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    doi: Option<String>,
    #[serde(default)]
    publication_year: Option<i32>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    abstract_inverted_index: Option<HashMap<String, Vec<usize>>>,
}

// Rebuild plain-text abstract from OpenAlex's inverted index.
fn reconstruct_abstract(idx: &HashMap<String, Vec<usize>>) -> String {
    let mut positions: Vec<(usize, &str)> = Vec::new();
    for (word, locs) in idx {
        for &loc in locs {
            positions.push((loc, word.as_str()));
        }
    }
    positions.sort_by_key(|(loc, _)| *loc);
    positions
        .into_iter()
        .map(|(_, w)| w)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_openalex(body: &str) -> Result<Vec<RawPaper>> {
    let resp: OaResponse =
        serde_json::from_str(body).map_err(|e| provider_err("openalex", e))?;
    Ok(resp
        .results
        .into_iter()
        .map(|w| {
            let abstract_text = w
                .abstract_inverted_index
                .as_ref()
                .map(reconstruct_abstract)
                .unwrap_or_default();
            let url = w.doi.clone().or(w.id.clone()).unwrap_or_default();
            RawPaper {
                title: w.title.unwrap_or_default(),
                abstract_text,
                doi: w.doi,
                url,
                year: w.publication_year,
                source: "openalex".to_string(),
            }
        })
        .collect())
}

pub struct OpenAlex {
    client: Client,
    mailto: String,
}

impl OpenAlex {
    pub fn new(client: Client, mailto: String) -> Self {
        Self { client, mailto }
    }
}

#[async_trait]
impl Provider for OpenAlex {
    fn name(&self) -> &str {
        "openalex"
    }

    async fn search(&self, subject: &str, max: usize) -> Result<Vec<RawPaper>> {
        let mut req = self
            .client
            .get("https://api.openalex.org/works")
            .query(&[("search", subject), ("per-page", &max.to_string())]);
        if !self.mailto.is_empty() {
            req = req.query(&[("mailto", &self.mailto)]);
        }
        let body = req
            .send()
            .await
            .map_err(|e| provider_err("openalex", e))?
            .text()
            .await?;
        parse_openalex(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "results": [
        {
          "title": "Deep Learning",
          "doi": "https://doi.org/10.1/DL",
          "publication_year": 2021,
          "id": "https://openalex.org/W1",
          "abstract_inverted_index": {"Neural": [0], "nets": [1], "learn": [2]}
        }
      ]
    }"#;

    #[test]
    fn parses_title_doi_year_and_reconstructs_abstract() {
        let out = parse_openalex(SAMPLE).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "Deep Learning");
        assert_eq!(out[0].doi.as_deref(), Some("https://doi.org/10.1/DL"));
        assert_eq!(out[0].year, Some(2021));
        assert_eq!(out[0].abstract_text, "Neural nets learn");
        assert_eq!(out[0].source, "openalex");
    }
}
