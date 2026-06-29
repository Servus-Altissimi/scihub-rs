# Design: Port Scholarly API Providers into scihub-rs

**Date:** 2026-06-26
**Status:** Approved (pending spec review)

## Goal

Move the multi-source scholarly-metadata search subsystem from the `~/Researcher`
project into `scihub-rs` as a self-contained, optional module. The subsystem
queries scholarly metadata APIs (OpenAlex, Semantic Scholar, Crossref, arXiv,
Europe PMC) in parallel, merges and deduplicates the results into one set, and
returns typed `RawPaper` records (title, abstract, DOI, url, year, source).

The module is exposed as `scihub::providers` and gated behind an optional
`providers` cargo feature. The existing Sci-Hub client (`SciHub`, `search`,
`fetch`, `download`) is unchanged.

## Non-Goals

- No integration with `SciHub`. No convenience method that searches a provider
  and then feeds a resulting DOI into `download`. The two search paths stay
  fully decoupled; callers bridge them if they want to.
- No change to the existing Google Scholar `search()` or to fetch/download.
- No new providers beyond the five being ported. CORE and PubMed stay out
  (as in the original Researcher design).
- No logging side-channel. The Researcher `DOIScraper::log` coupling is removed.
- No README rewrite beyond a short note that the module exists.

## Module Layout

```
src/providers/
  mod.rs               // Provider trait, RawPaper, normalize_doi, merge_dedup,
                       //   build_providers, gather_papers, Gathered
  openalex.rs          // JSON, no key (abstract is an inverted index)
  semantic_scholar.rs  // JSON, optional key
  crossref.rs          // JSON, no key (abstract is JATS XML, stripped)
  arxiv.rs             // Atom XML, parsed with quick-xml
  europepmc.rs         // JSON, no key
```

`lib.rs` gains:

```rust
#[cfg(feature = "providers")]
pub mod providers;
```

No re-exports are added at the crate root; consumers reach the types through
`scihub::providers::*`. This keeps the core prelude unchanged.

## Feature Gate

The module and all of its dependencies compile only when the `providers`
feature is enabled. The feature is off by default, so the core fetch/download
client stays dependency-light.

```toml
[features]
providers = [
    "reqwest/json",
    "dep:async-trait",
    "dep:serde",
    "dep:serde_json",
    "dep:quick-xml",
    "dep:futures",
]

[dependencies]
async-trait = { version = "0.1", optional = true }
serde       = { version = "1", features = ["derive"], optional = true }
serde_json  = { version = "1", optional = true }
quick-xml   = { version = "0.36", optional = true }
futures     = { version = "0.3", optional = true }
```

`reqwest` keeps its existing base features (`rustls`, `socks`); the `providers`
feature adds `json` to it. Pin newest compatible versions at implementation
time.

## Trait and Shared Type

Ported verbatim from Researcher:

```rust
#[derive(Debug, Clone)]
pub struct RawPaper {
    pub title: String,
    pub abstract_text: String,  // empty string if none
    pub doi: Option<String>,    // normalized form, no scheme/host
    pub url: String,
    pub year: Option<i32>,
    pub source: String,         // provider name, for provenance
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    async fn search(&self, subject: &str, max: usize) -> Result<Vec<RawPaper>>;
}
```

`Result` here is `crate::Result` (see Error Handling). `normalize_doi` and
`merge_dedup` move unchanged, along with their unit tests.

## Per-Provider Notes

Unchanged from the Researcher implementation. Each provider:

| Provider | Endpoint | Key | Format |
|----------|----------|-----|--------|
| OpenAlex | `api.openalex.org/works?search={q}&per-page={n}` | none | JSON, abstract is an inverted index reconstructed to text |
| Semantic Scholar | `api.semanticscholar.org/graph/v1/paper/search` | optional `x-api-key` | JSON, DOI under `externalIds.DOI` |
| Crossref | `api.crossref.org/works?query={q}&rows={n}` | none | JSON, title `title[0]`, abstract JATS XML stripped |
| arXiv | `export.arxiv.org/api/query?search_query=all:{q}&max_results={n}` | none | Atom XML via quick-xml |
| Europe PMC | `www.ebi.ac.uk/europepmc/webservices/rest/search` | none | JSON, abstract `abstractText` |

Each provider builds its request from a caller-supplied `reqwest::Client`. It
does **not** use `SciHub`'s internal client: that client sets a random
User-Agent and `danger_accept_invalid_certs(true)`, neither of which suits
polite-pool metadata APIs. Providers that take a `mailto` use it for the
polite-pool query param / User-Agent as before.

## Error Handling

Provider errors fold into the crate's existing `thiserror` `Error` enum. One
new variant:

```rust
#[error("provider {source} failed: {message}")]
Provider { source: String, message: String },
```

- Every provider returns `crate::Result<Vec<RawPaper>>`.
- `anyhow::Context(...)` calls are replaced with
  `map_err(|e| Error::Provider { source: <name>.into(), message: e.to_string() })`.
- `anyhow` is **not** added as a dependency.
- No `.unwrap()` in ported provider code (parser internals that already use
  `unwrap_or_default` on text decoding are fine).

## Orchestration

`build_providers` is ported unchanged in signature:

```rust
pub fn build_providers(
    sources: &str,
    client: reqwest::Client,
    mailto: String,
    s2_key: String,
) -> (Vec<Box<dyn Provider>>, Vec<String>)
```

It returns the constructed providers and the list of unknown/skipped source
names (the caller decides what to do with skips — no internal logging).

`gather_papers` drops the logger parameter and surfaces per-provider failures
through its return value instead:

```rust
pub struct Gathered {
    pub papers: Vec<RawPaper>,           // merged, deduped, truncated to max
    pub failures: Vec<(String, String)>, // (provider name, error string)
}

pub async fn gather_papers(
    providers: Vec<Box<dyn Provider>>,
    subject: &str,
    max: usize,
) -> Result<Gathered>
```

Behavior:

1. Run every provider's `search()` concurrently via `futures::future::join_all`.
2. Collect `Ok` vectors; for each `Err`, push `(name, error_string)` into
   `failures` and continue.
3. If **all** providers failed (zero succeeded), return
   `Err(Error::Provider { source: "all", message: "all providers failed" })`.
4. Otherwise `merge_dedup` the successful papers, truncate to `max`, and return
   `Gathered { papers, failures }`.

## Data Flow

```
build_providers(sources, client, mailto, s2_key)
    -> (Vec<Box<dyn Provider>>, skipped names)
gather_papers(providers, subject, max)
    -> fan out (join_all)
    -> collect Ok, record Err in failures
    -> merge_dedup + truncate
    -> Gathered { papers, failures }
```

The caller owns the `reqwest::Client`, the `mailto`/`s2_key` values, and any
logging or display of `skipped`/`failures`.

## Testing

- All inline `#[cfg(test)]` tests move verbatim with their files: arXiv XML
  parsing, `normalize_doi`, and `merge_dedup` (DOI normalization, DOI-key
  dedup, title-fallback dedup, richer-abstract-wins, truncation).
- Parse functions keep taking `&str`/bytes bodies so they test without network.
- Tests run under `cargo test --features providers`. The default `cargo test`
  must still pass with the providers module absent.

## Verification

- `cargo build` (no features) compiles the lean core unchanged.
- `cargo build --features providers` compiles the module and its deps.
- `cargo test` passes (core only).
- `cargo test --features providers` passes (ported provider + merge tests).
- `cargo clippy --all-targets --features providers` is clean.

## Open Questions

None.
