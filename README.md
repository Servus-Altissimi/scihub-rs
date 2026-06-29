# scihub-rs

Async [Sci-Hub](https://sci-hub.ru) client for Rust.

Finds live mirrors, searches Google Scholar, and fetches papers by DOI, PMID, or URL. A sort-of port of [`scihub.py`](https://github.com/zaytoun/scihub.py) with the same API logic. Async-only, built on `reqwest` + `tokio`. The library import name is `scihub`.

## Features

- Search Google Scholar and get normalized `Paper { name, url }` results.
- Fetch papers by DOI, PMID, or URL. Direct PDF URLs are used as-is, everything else resolves through Sci-Hub. `doi.org` and `dx.doi.org` links are normalized to bare DOIs.
- `download` saves to disk and retries up to 10 times, rotating mirrors between attempts.
- Mirror discovery from the [Wikipedia Sci-Hub page](https://en.wikipedia.org/wiki/Sci-Hub), which tracks the current live mirror list. A captcha-gated response advances to the next mirror.
- Browser-like traffic: full, current User-Agent strings plus the headers a real browser sends, to reduce bot detection.
- Optional fallback to scholarly-metadata providers when Google Scholar serves a captcha. On by default, see [Providers](#providers).
- Proxy support for any `reqwest` scheme (HTTP or SOCKS5).

## Requirements

- A tokio async runtime, re-exported as `scihub::tokio` (no separate dependency required).
- Network access to `scholar.google.com`, `en.wikipedia.org`, and the active Sci-Hub mirrors.
- TLS is via rustls, no system OpenSSL needed.

## Install

```toml
[dependencies]
scihub-rs = "0.1"
```

The `providers` feature is enabled by default. To build the lean Sci-Hub-only client, disable default features:

```toml
[dependencies]
scihub-rs = { version = "0.1", default-features = false }
```

## Quick start

```rust
use scihub::SciHub;

#[scihub::tokio::main]
async fn main() -> Result<(), scihub::Error> {
    let mut sh = SciHub::new().await?;

    let papers = sh.search("quantum entanglement", 5).await?;
    for p in &papers {
        println!("{} -> {}", p.name.trim(), p.url);
    }

    let paper = sh.download("10.1038/nphys1170", ".", None).await?;
    println!("saved {} ({} bytes)", paper.name, paper.pdf.len());
    Ok(())
}
```

## API

| Method | Description |
|--------|-------------|
| `SciHub::new()` | Discover live mirrors, select the first as the active base url. |
| `set_proxy(proxy)` | Route requests through a proxy. |
| `search(query, limit)` | Up to `limit` Google Scholar results as `Vec<Paper>`. |
| `fetch(identifier)` | Resolve and download a paper to memory as `FetchedPaper`. |
| `download(identifier, dir, path)` | `fetch` plus save to disk, retrying up to 10 times. |

Identifiers are classified by `classify` into URL / PMID / DOI. Failures surface as the `Error` enum. A captcha-gated fetch errors with `Error::CaptchaNeeded`, an exhausted mirror list with `Error::OutOfUrls`, and an unresolvable identifier with `Error::NoDirectUrl`. After a full mirror rotation a captcha outranks a trailing "not found" as the reported cause, so you can tell "mirrors walled this IP" apart from "paper not hosted".

## Proxy

```rust
sh.set_proxy("socks5://user:pass@host:port")?;
```

## Examples

```sh
cargo run --example search    -- "quantum entanglement"
cargo run --example fetch_doi -- 10.1038/nphys1170
```

## Captchas

Sci-Hub mirrors and Google Scholar gate automated traffic behind captchas, mostly by IP reputation. Browser-like headers cut the captcha rate from a clean residential IP but do not defeat a captcha when the IP itself is flagged. There is no programmatic bypass. When Scholar serves a captcha, `search` falls back to the metadata providers below.

## TLS

The client sets `danger_accept_invalid_certs(true)` because Sci-Hub mirrors serve incomplete certificate chains that rustls won't follow. This is insecure and kept only for behavioral parity with the original.

## Providers

The `providers` feature adds a multi-source scholarly-metadata search that is independent of the Sci-Hub client. It is enabled by default and powers the `search` captcha fallback. Disable it with `default-features = false` for a leaner build.

`scihub::providers` queries OpenAlex, Semantic Scholar, Crossref, arXiv, and Europe PMC concurrently, merges and deduplicates the results, and returns typed `RawPaper` records. Build the set with `build_providers(...)` and run it with `gather_papers(...)`. The caller supplies the `reqwest::Client`.
