use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;

use crate::error::Result;
use crate::providers::{provider_err, Provider, RawPaper};

#[derive(Deserialize)]
struct S2Response {
    #[serde(default)]
    data: Vec<S2Paper>,
}

#[derive(Deserialize)]
struct S2Paper {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    #[serde(rename = "abstract")]
    abstract_text: Option<String>,
    #[serde(default)]
    year: Option<i32>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    #[serde(rename = "externalIds")]
    external_ids: Option<S2Ids>,
}

#[derive(Deserialize)]
struct S2Ids {
    #[serde(default)]
    #[serde(rename = "DOI")]
    doi: Option<String>,
}

pub fn parse_semantic_scholar(body: &str) -> Result<Vec<RawPaper>> {
    let resp: S2Response =
        serde_json::from_str(body).map_err(|e| provider_err("semantic_scholar", e))?;
    Ok(resp
        .data
        .into_iter()
        .map(|p| {
            let doi = p.external_ids.and_then(|e| e.doi);
            RawPaper {
                title: p.title.unwrap_or_default(),
                abstract_text: p.abstract_text.unwrap_or_default(),
                doi: doi.clone(),
                url: p
                    .url
                    .or_else(|| doi.map(|d| format!("https://doi.org/{}", d)))
                    .unwrap_or_default(),
                year: p.year,
                source: "semantic_scholar".to_string(),
            }
        })
        .collect())
}

pub struct SemanticScholar {
    client: Client,
    api_key: String,
}

impl SemanticScholar {
    pub fn new(client: Client, api_key: String) -> Self {
        Self { client, api_key }
    }
}

#[async_trait]
impl Provider for SemanticScholar {
    fn name(&self) -> &str {
        "semantic_scholar"
    }

    async fn search(&self, subject: &str, max: usize) -> Result<Vec<RawPaper>> {
        let mut req = self
            .client
            .get("https://api.semanticscholar.org/graph/v1/paper/search")
            .query(&[
                ("query", subject),
                ("limit", &max.to_string()),
                ("fields", "title,abstract,externalIds,year,url"),
            ]);
        if !self.api_key.is_empty() {
            req = req.header("x-api-key", &self.api_key);
        }
        let body = req
            .send()
            .await
            .map_err(|e| provider_err("semantic_scholar", e))?
            .text()
            .await?;
        parse_semantic_scholar(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "data": [
        {
          "title": "Graph Nets",
          "abstract": "We study graphs.",
          "year": 2020,
          "url": "https://www.semanticscholar.org/paper/abc",
          "externalIds": {"DOI": "10.2/GN", "ArXiv": "2001.0001"}
        },
        {
          "title": "No DOI Paper",
          "abstract": null,
          "year": null,
          "url": "https://www.semanticscholar.org/paper/def",
          "externalIds": {}
        }
      ]
    }"#;

    #[test]
    fn parses_doi_abstract_and_handles_nulls() {
        let out = parse_semantic_scholar(SAMPLE).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].doi.as_deref(), Some("10.2/GN"));
        assert_eq!(out[0].abstract_text, "We study graphs.");
        assert_eq!(out[0].year, Some(2020));
        assert_eq!(out[1].doi, None);
        assert_eq!(out[1].abstract_text, "");
        assert_eq!(out[0].source, "semantic_scholar");
    }
}
