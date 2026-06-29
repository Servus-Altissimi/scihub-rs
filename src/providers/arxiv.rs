use async_trait::async_trait;
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use reqwest::Client;

use crate::error::Result;
use crate::providers::{provider_err, Provider, RawPaper};

pub fn parse_arxiv(xml: &str) -> Result<Vec<RawPaper>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut papers = Vec::new();
    let mut in_entry = false;
    let mut cur_tag: Option<String> = None;

    let mut title = String::new();
    let mut summary = String::new();
    let mut id = String::new();
    let mut doi: Option<String> = None;
    let mut year: Option<i32> = None;

    fn local(name: &[u8]) -> String {
        let s = String::from_utf8_lossy(name);
        s.rsplit(':').next().unwrap_or(&s).to_string()
    }

    loop {
        match reader.read_event().map_err(|e| provider_err("arxiv", e))? {
            Event::Start(e) => {
                let name = local(e.name().as_ref());
                if name == "entry" {
                    in_entry = true;
                    title.clear();
                    summary.clear();
                    id.clear();
                    doi = None;
                    year = None;
                } else if in_entry {
                    cur_tag = Some(name);
                }
            }
            Event::Text(t) => {
                if !in_entry {
                    continue;
                }
                let text = t.unescape().unwrap_or_default().to_string();
                match cur_tag.as_deref() {
                    Some("title") => title.push_str(&text),
                    Some("summary") => summary.push_str(&text),
                    Some("id") => id.push_str(&text),
                    Some("doi") => doi = Some(text),
                    Some("published") => {
                        year = text.get(0..4).and_then(|y| y.parse::<i32>().ok());
                    }
                    _ => {}
                }
            }
            Event::End(e) => {
                let name = local(e.name().as_ref());
                if name == "entry" {
                    in_entry = false;
                    papers.push(RawPaper {
                        title: title.trim().to_string(),
                        abstract_text: summary.trim().to_string(),
                        doi: doi.clone(),
                        url: id.trim().to_string(),
                        year,
                        source: "arxiv".to_string(),
                    });
                } else if in_entry {
                    cur_tag = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(papers)
}

pub struct Arxiv {
    client: Client,
}

impl Arxiv {
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

#[async_trait]
impl Provider for Arxiv {
    fn name(&self) -> &str {
        "arxiv"
    }

    async fn search(&self, subject: &str, max: usize) -> Result<Vec<RawPaper>> {
        let query = format!("all:{}", subject);
        let body = self
            .client
            .get("https://export.arxiv.org/api/query")
            .query(&[
                ("search_query", query.as_str()),
                ("max_results", &max.to_string()),
            ])
            .send()
            .await
            .map_err(|e| provider_err("arxiv", e))?
            .text()
            .await?;
        parse_arxiv(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:arxiv="http://arxiv.org/schemas/atom">
  <entry>
    <id>http://arxiv.org/abs/2001.0001v1</id>
    <title>Attention Models</title>
    <summary>We propose attention.</summary>
    <published>2020-01-02T00:00:00Z</published>
    <arxiv:doi>10.4/ARX</arxiv:doi>
  </entry>
  <entry>
    <id>http://arxiv.org/abs/2002.0002v2</id>
    <title>No DOI Here</title>
    <summary>Body two.</summary>
    <published>2021-05-01T00:00:00Z</published>
  </entry>
</feed>"#;

    #[test]
    fn parses_entries_title_summary_doi_year_and_url() {
        let out = parse_arxiv(SAMPLE).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].title, "Attention Models");
        assert_eq!(out[0].abstract_text, "We propose attention.");
        assert_eq!(out[0].doi.as_deref(), Some("10.4/ARX"));
        assert_eq!(out[0].year, Some(2020));
        assert_eq!(out[0].url, "http://arxiv.org/abs/2001.0001v1");
        assert_eq!(out[1].doi, None);
        assert_eq!(out[1].url, "http://arxiv.org/abs/2002.0002v2");
        assert_eq!(out[0].source, "arxiv");
    }
}
