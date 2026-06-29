# Scholarly Providers Module Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Port the multi-source scholarly-metadata search subsystem from `~/Researcher` into `scihub-rs` as an optional `scihub::providers` module, fully decoupled from the existing Sci-Hub client.

**Architecture:** A new `src/providers/` module gated behind an off-by-default `providers` cargo feature. It defines a `Provider` trait, a `RawPaper` record, DOI normalization + dedup, five concrete providers (OpenAlex, Semantic Scholar, Crossref, arXiv, Europe PMC), and two orchestration helpers (`build_providers`, `gather_papers`). Provider errors fold into the crate's existing `Error` enum via a new `Provider` variant. No logger; per-provider failures are returned to the caller.

**Tech Stack:** Rust 2024, reqwest 0.13, async-trait, serde/serde_json, quick-xml (arXiv Atom), futures (concurrent fan-out), thiserror.

---

## Notes for the implementer

- The source being ported lives at `~/Researcher/researcher/src/providers/`. This plan contains the fully-converted code; you do **not** need to read the originals.
- Two mechanical conversions are applied throughout vs. the Researcher originals:
  1. `anyhow::Result` / `anyhow::Context` → the crate's `crate::error::Result` and a `provider_err(...)` helper that builds `Error::Provider`.
  2. `gather_papers` drops its `Option<Arc<Mutex<Vec<String>>>>` logger and the `crate::DOIScraper::log` calls; it returns failures in a `Gathered` struct.
- `reqwest`'s `json` feature is intentionally **not** enabled: every provider fetches with `.text()` and parses with `serde_json::from_str`, so it is unused.
- All commands run from the repo root `/home/user/projects/scihub-rs`.

---

## Task 1: Add the `providers` cargo feature and optional dependencies

**Files:**
- Modify: `Cargo.toml`

- [ ] **Step 1: Add optional deps and the feature block**

In `Cargo.toml`, add these entries to `[dependencies]` (after `hex`):

```toml
async-trait = { version = "0.1", optional = true }
serde = { version = "1", features = ["derive"], optional = true }
serde_json = { version = "1", optional = true }
quick-xml = { version = "0.36", optional = true }
futures = { version = "0.3", optional = true }
```

Then add a new `[features]` section (place it directly after the `[dependencies]` block, before `[dev-dependencies]`):

```toml
[features]
providers = ["dep:async-trait", "dep:serde", "dep:serde_json", "dep:quick-xml", "dep:futures"]
```

- [ ] **Step 2: Verify the manifest resolves with the feature off and on**

Run: `cargo build`
Expected: builds clean, none of the new crates compile (they are optional and unused).

Run: `cargo build --features providers`
Expected: the new crates download and compile; the crate builds (the `providers` module does not exist yet, so nothing references them — that is fine, an unused optional dep that is enabled simply compiles).

- [ ] **Step 3: Commit**

```bash
git add Cargo.toml Cargo.lock
git commit -m "Add providers feature and optional deps"
```

---

## Task 2: Add the `Provider` error variant

**Files:**
- Modify: `src/error.rs`

- [ ] **Step 1: Add the variant**

In `src/error.rs`, add this variant to the `Error` enum (place it after the `NoDirectUrl` variant):

```rust
    #[error("provider {source} failed: {message}")]
    Provider { source: String, message: String },
```

- [ ] **Step 2: Verify it compiles**

Run: `cargo build`
Expected: builds clean (the variant is unused for now; that is acceptable for an enum variant).

- [ ] **Step 3: Commit**

```bash
git add src/error.rs
git commit -m "Add Provider error variant"
```

---

## Task 3: Create the providers module core (types, trait, dedup)

**Files:**
- Create: `src/providers/mod.rs`
- Modify: `src/lib.rs`

- [ ] **Step 1: Create `src/providers/mod.rs` with the core types, helper, and dedup logic plus tests**

```rust
use std::collections::HashMap;

use crate::error::{Error, Result};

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
}
```

- [ ] **Step 2: Wire the module into `src/lib.rs` behind the feature**

In `src/lib.rs`, add this line alongside the other `pub mod` declarations (after `pub mod search;`):

```rust
#[cfg(feature = "providers")]
pub mod providers;
```

- [ ] **Step 3: Run the core tests**

Run: `cargo test --features providers providers::tests`
Expected: PASS — `normalize_strips_scheme_and_lowercases`, `dedup_by_doi_keeps_richer_abstract`, `dedup_falls_back_to_title_when_no_doi`, `distinct_papers_are_kept` (4 tests).

- [ ] **Step 4: Confirm the default build is untouched**

Run: `cargo build`
Expected: builds clean; `providers` module is not compiled.

- [ ] **Step 5: Commit**

```bash
git add src/providers/mod.rs src/lib.rs
git commit -m "Add providers module core: RawPaper, trait, normalize_doi, merge_dedup"
```

---

## Task 4: Add the OpenAlex provider

**Files:**
- Create: `src/providers/openalex.rs`
- Modify: `src/providers/mod.rs` (add `pub mod openalex;`)

- [ ] **Step 1: Declare the submodule**

At the top of `src/providers/mod.rs`, directly under `use crate::error::{Error, Result};`, add:

```rust
pub mod openalex;
```

- [ ] **Step 2: Create `src/providers/openalex.rs`**

```rust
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
```

- [ ] **Step 3: Run the test**

Run: `cargo test --features providers openalex`
Expected: PASS — `parses_title_doi_year_and_reconstructs_abstract`.

- [ ] **Step 4: Commit**

```bash
git add src/providers/openalex.rs src/providers/mod.rs
git commit -m "Add OpenAlex provider"
```

---

## Task 5: Add the Semantic Scholar provider

**Files:**
- Create: `src/providers/semantic_scholar.rs`
- Modify: `src/providers/mod.rs` (add `pub mod semantic_scholar;`)

- [ ] **Step 1: Declare the submodule**

In `src/providers/mod.rs`, under `pub mod openalex;`, add:

```rust
pub mod semantic_scholar;
```

- [ ] **Step 2: Create `src/providers/semantic_scholar.rs`**

```rust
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
```

- [ ] **Step 3: Run the test**

Run: `cargo test --features providers semantic_scholar`
Expected: PASS — `parses_doi_abstract_and_handles_nulls`.

- [ ] **Step 4: Commit**

```bash
git add src/providers/semantic_scholar.rs src/providers/mod.rs
git commit -m "Add Semantic Scholar provider"
```

---

## Task 6: Add the Crossref provider

**Files:**
- Create: `src/providers/crossref.rs`
- Modify: `src/providers/mod.rs` (add `pub mod crossref;`)

- [ ] **Step 1: Declare the submodule**

In `src/providers/mod.rs`, under `pub mod semantic_scholar;`, add:

```rust
pub mod crossref;
```

- [ ] **Step 2: Create `src/providers/crossref.rs`**

```rust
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
    #[serde(rename = "DOI")]
    doi: String,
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
                .unwrap_or_else(|| format!("https://doi.org/{}", it.doi));
            RawPaper {
                title: it.title.into_iter().next().unwrap_or_default(),
                abstract_text,
                doi: Some(it.doi),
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
```

- [ ] **Step 3: Run the test**

Run: `cargo test --features providers crossref`
Expected: PASS — `parses_and_strips_jats`.

- [ ] **Step 4: Commit**

```bash
git add src/providers/crossref.rs src/providers/mod.rs
git commit -m "Add Crossref provider"
```

---

## Task 7: Add the arXiv provider

**Files:**
- Create: `src/providers/arxiv.rs`
- Modify: `src/providers/mod.rs` (add `pub mod arxiv;`)

- [ ] **Step 1: Declare the submodule**

In `src/providers/mod.rs`, under `pub mod crossref;`, add:

```rust
pub mod arxiv;
```

- [ ] **Step 2: Create `src/providers/arxiv.rs`**

```rust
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
            .get("http://export.arxiv.org/api/query")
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
```

- [ ] **Step 3: Run the test**

Run: `cargo test --features providers arxiv`
Expected: PASS — `parses_entries_title_summary_doi_year_and_url`.

- [ ] **Step 4: Commit**

```bash
git add src/providers/arxiv.rs src/providers/mod.rs
git commit -m "Add arXiv provider"
```

---

## Task 8: Add the Europe PMC provider

**Files:**
- Create: `src/providers/europepmc.rs`
- Modify: `src/providers/mod.rs` (add `pub mod europepmc;`)

- [ ] **Step 1: Declare the submodule**

In `src/providers/mod.rs`, under `pub mod arxiv;`, add:

```rust
pub mod europepmc;
```

- [ ] **Step 2: Create `src/providers/europepmc.rs`**

```rust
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
```

- [ ] **Step 3: Run the test**

Run: `cargo test --features providers europepmc`
Expected: PASS — `parses_doi_abstract_year_and_builds_url`.

- [ ] **Step 4: Commit**

```bash
git add src/providers/europepmc.rs src/providers/mod.rs
git commit -m "Add Europe PMC provider"
```

---

## Task 9: Add the orchestration helpers (`build_providers`, `gather_papers`)

**Files:**
- Modify: `src/providers/mod.rs`

- [ ] **Step 1: Write the failing orchestration tests**

Append this test module content into the existing `#[cfg(test)] mod tests` block in `src/providers/mod.rs` (add the three functions and the two mock structs inside the existing `mod tests`, after the `distinct_papers_are_kept` test):

```rust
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
            Box::new(OkProvider(
                "a",
                vec![paper(Some("10.1/a"), "A", "x", "a")],
            )),
            Box::new(OkProvider(
                "b",
                vec![paper(Some("10.2/b"), "B", "y", "b")],
            )),
        ];
        let out = gather_papers(providers, "q", 1).await.unwrap();
        assert_eq!(out.papers.len(), 1);
        assert!(out.failures.is_empty());
    }

    #[tokio::test]
    async fn gather_records_failures_but_keeps_successes() {
        let providers: Vec<Box<dyn Provider>> = vec![
            Box::new(OkProvider(
                "a",
                vec![paper(Some("10.1/a"), "A", "x", "a")],
            )),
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
        assert!(matches!(err, Error::Provider { .. }));
    }
```

- [ ] **Step 2: Run the tests to confirm they fail to compile**

Run: `cargo test --features providers gather`
Expected: FAIL — compilation error, `gather_papers` and `Gathered` not found.

- [ ] **Step 3: Implement `Gathered`, `build_providers`, and `gather_papers`**

Add this to `src/providers/mod.rs`, after the `merge_dedup` function (and before the `#[cfg(test)]` block). Also add the two `use` lines at the top of the file, under the existing `use crate::error::{Error, Result};`:

```rust
use futures::future::join_all;
use reqwest::Client;
```

Then the implementation:

```rust
/// Construct enabled providers from a comma-separated sources string.
/// Returns the providers plus any unrecognized source names (skipped).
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

/// Run all providers concurrently, merge + dedup the successes, truncate to
/// max. Per-provider failures are collected into `failures`. Errors only if
/// every provider fails.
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
```

- [ ] **Step 4: Add tokio as a dev-dependency feature if needed**

The orchestration tests use `#[tokio::test]`. Confirm `tokio` is available in tests: `tests/logic.rs` and the crate already use it, and `[dev-dependencies]` lists `tokio` with `macros` + `rt-multi-thread`. No change needed. (If `cargo test --features providers` reports `tokio::test` unresolved, add `tokio` to `[dev-dependencies]` features — it is already present, so this should not happen.)

- [ ] **Step 5: Run the orchestration tests**

Run: `cargo test --features providers gather`
Expected: PASS — `gather_merges_and_truncates`, `gather_records_failures_but_keeps_successes`, `gather_errors_when_all_fail`.

- [ ] **Step 6: Commit**

```bash
git add src/providers/mod.rs
git commit -m "Add build_providers and gather_papers orchestration"
```

---

## Task 10: Full verification and README note

**Files:**
- Modify: `README.md`

- [ ] **Step 1: Add a short providers note to `README.md`**

Add this section to `README.md`, directly before the `## License` section:

```markdown
## Providers (optional)

Enable the `providers` feature for a multi-source scholarly-metadata search
that is independent of the Sci-Hub client:

```toml
[dependencies]
scihub-rs = { version = "0.1", features = ["providers"] }
```

`scihub::providers` queries OpenAlex, Semantic Scholar, Crossref, arXiv, and
Europe PMC concurrently, merges and deduplicates the results, and returns typed
`RawPaper` records. Build the set with `build_providers(...)` and run it with
`gather_papers(...)`. The caller supplies the `reqwest::Client`; per-provider
failures are returned rather than logged.
```

- [ ] **Step 2: Verify the default build and tests (providers absent)**

Run: `cargo build`
Expected: builds clean.

Run: `cargo test`
Expected: PASS — the existing 6 logic tests + 1 doctest; no providers code compiled.

- [ ] **Step 3: Verify the full feature build, tests, and clippy**

Run: `cargo build --features providers`
Expected: builds clean.

Run: `cargo test --features providers`
Expected: PASS — all existing tests plus the 4 core dedup tests, 5 provider parse tests, and 3 orchestration tests.

Run: `cargo clippy --all-targets --features providers`
Expected: no warnings.

- [ ] **Step 4: Commit**

```bash
git add README.md
git commit -m "Document optional providers feature"
```

---

## Self-Review Notes

- **Spec coverage:** module layout (Tasks 3-8), feature gate (Task 1), `Error::Provider` fold (Task 2), trait + `RawPaper` + `normalize_doi` + `merge_dedup` (Task 3), all five providers (Tasks 4-8), `build_providers` + logger-free `gather_papers` returning `Gathered` (Task 9), tests run under `--features providers` while default `cargo test` stays green (Tasks 3/10), verification (Task 10). README note is in-scope per spec ("short note that the module exists").
- **Deviation from spec:** the spec's feature list included `reqwest/json`; it is omitted because every provider uses `.text()` + `serde_json::from_str` and never reqwest's JSON helpers. Recorded here intentionally.
- **Type consistency:** `provider_err(&str, impl Display) -> Error`, `Provider::search -> Result<Vec<RawPaper>>`, `Gathered { papers, failures }`, and `gather_papers(Vec<Box<dyn Provider>>, &str, usize) -> Result<Gathered>` are used identically across all tasks.
