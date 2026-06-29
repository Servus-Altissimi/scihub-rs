use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;

use crate::error::Result;
use crate::providers::{provider_err, Provider, RawPaper};

#[derive(Deserialize)]
struct CrResponse {
    message: CrMessage,
}

#[derive(Deserialize)]
struct CrMessage {
    #[serde(default)]
    items: Vec<CrItem>,
}

#[derive(Deserialize)]
struct CrItem {
    #[serde(default)]
    #[serde(rename = "DOI")]
    doi: Option<String>,
    #[serde(default)]
    title: Vec<String>,
    #[serde(default)]
    #[serde(rename = "abstract")]
    abstract_text: Option<String>,
    #[serde(default)]
    #[serde(rename = "URL")]
    url: Option<String>,
    #[serde(default)]
    published: Option<CrDate>,
}

#[derive(Deserialize)]
struct CrDate {
    #[serde(default)]
    #[serde(rename = "date-parts")]
    date_parts: Vec<Vec<i32>>,
}

// Remove JATS/XML tags from a Crossref abstract and collapse whitespace.
fn strip_jats(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_crossref(body: &str) -> Result<Vec<RawPaper>> {
    let resp: CrResponse =
        serde_json::from_str(body).map_err(|e| provider_err("crossref", e))?;
    Ok(resp
        .message
        .items
        .into_iter()
        .map(|it| {
            let year = it
                .published
                .and_then(|d| d.date_parts.into_iter().next())
                .and_then(|parts| parts.into_iter().next());
            let abstract_text = it.abstract_text.map(|a| strip_jats(&a)).unwrap_or_default();
            let url = it
                .url
                .or_else(|| it.doi.as_ref().map(|d| format!("https://doi.org/{}", d)))
                .unwrap_or_default();
            RawPaper {
                title: it.title.into_iter().next().unwrap_or_default(),
                abstract_text,
                doi: it.doi,
                url,
                year,
                source: "crossref".to_string(),
            }
        })
        .collect())
}

pub struct Crossref {
    client: Client,
    mailto: String,
}

impl Crossref {
    pub fn new(client: Client, mailto: String) -> Self {
        Self { client, mailto }
    }
}

#[async_trait]
impl Provider for Crossref {
    fn name(&self) -> &str {
        "crossref"
    }

    async fn search(&self, subject: &str, max: usize) -> Result<Vec<RawPaper>> {
        let mut req = self
            .client
            .get("https://api.crossref.org/works")
            .query(&[("query", subject), ("rows", &max.to_string())]);
        if !self.mailto.is_empty() {
            req = req.query(&[("mailto", &self.mailto)]);
        }
        let body = req
            .send()
            .await
            .map_err(|e| provider_err("crossref", e))?
            .text()
            .await?;
        parse_crossref(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "message": {
        "items": [
          {
            "DOI": "10.3/CR",
            "title": ["Quantum Foo"],
            "abstract": "<jats:p>An <jats:italic>abstract</jats:italic> body.</jats:p>",
            "URL": "https://doi.org/10.3/CR",
            "published": {"date-parts": [[2019, 6]]}
          }
        ]
      }
    }"#;

    #[test]
    fn parses_and_strips_jats() {
        let out = parse_crossref(SAMPLE).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "Quantum Foo");
        assert_eq!(out[0].doi.as_deref(), Some("10.3/CR"));
        assert_eq!(out[0].abstract_text, "An abstract body.");
        assert_eq!(out[0].year, Some(2019));
        assert_eq!(out[0].source, "crossref");
    }
}
