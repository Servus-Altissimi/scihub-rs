use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;

use crate::error::Result;
use crate::providers::{provider_err, Provider, RawPaper};

#[derive(Deserialize)]
struct EpmcResponse {
    #[serde(rename = "resultList")]
    result_list: EpmcList,
}

#[derive(Deserialize)]
struct EpmcList {
    #[serde(default)]
    result: Vec<EpmcItem>,
}

#[derive(Deserialize)]
struct EpmcItem {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    doi: Option<String>,
    #[serde(default)]
    #[serde(rename = "abstractText")]
    abstract_text: Option<String>,
    #[serde(default)]
    #[serde(rename = "pubYear")]
    pub_year: Option<String>,
}

pub fn parse_europepmc(body: &str) -> Result<Vec<RawPaper>> {
    let resp: EpmcResponse =
        serde_json::from_str(body).map_err(|e| provider_err("europepmc", e))?;
    Ok(resp
        .result_list
        .result
        .into_iter()
        .map(|it| {
            let year = it.pub_year.and_then(|y| y.parse::<i32>().ok());
            let url = match (&it.source, &it.id) {
                (Some(src), Some(id)) => {
                    format!("https://europepmc.org/abstract/{}/{}", src, id)
                }
                _ => it
                    .doi
                    .clone()
                    .map(|d| format!("https://doi.org/{}", d))
                    .unwrap_or_default(),
            };
            RawPaper {
                title: it.title.unwrap_or_default(),
                abstract_text: it.abstract_text.unwrap_or_default(),
                doi: it.doi,
                url,
                year,
                source: "europepmc".to_string(),
            }
        })
        .collect())
}

pub struct EuropePmc {
    client: Client,
}

impl EuropePmc {
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

#[async_trait]
impl Provider for EuropePmc {
    fn name(&self) -> &str {
        "europepmc"
    }

    async fn search(&self, subject: &str, max: usize) -> Result<Vec<RawPaper>> {
        let body = self
            .client
            .get("https://www.ebi.ac.uk/europepmc/webservices/rest/search")
            .query(&[
                ("query", subject),
                ("format", "json"),
                ("pageSize", &max.to_string()),
            ])
            .send()
            .await
            .map_err(|e| provider_err("europepmc", e))?
            .text()
            .await?;
        parse_europepmc(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "resultList": {
        "result": [
          {
            "id": "12345",
            "source": "MED",
            "title": "Gene Study",
            "doi": "10.5/EPMC",
            "abstractText": "We sequenced genes.",
            "pubYear": "2018"
          },
          {
            "id": "67890",
            "source": "PMC",
            "title": "No DOI Study",
            "pubYear": "2017"
          }
        ]
      }
    }"#;

    #[test]
    fn parses_doi_abstract_year_and_builds_url() {
        let out = parse_europepmc(SAMPLE).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].doi.as_deref(), Some("10.5/EPMC"));
        assert_eq!(out[0].abstract_text, "We sequenced genes.");
        assert_eq!(out[0].year, Some(2018));
        assert_eq!(out[0].url, "https://europepmc.org/abstract/MED/12345");
        assert_eq!(out[1].doi, None);
        assert_eq!(out[1].url, "https://europepmc.org/abstract/PMC/67890");
        assert_eq!(out[0].source, "europepmc");
    }
}
