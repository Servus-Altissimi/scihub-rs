//   ___      _   _   _      _
//  / __| __ (_) | || |_  _ | |__
//  \__ \/ _|| | | __ | || || '_ \
//  |___/\__||_| |_||_|\_,_||_.__/
//
// MIT License
//
// Copyright (c) 2026 Servus Altissimi (pseudonym)
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! Async Sci-Hub client.
//!
//! Search Google Scholar and fetch or download papers from Sci-Hub by DOI,
//! PMID, or URL.
//!
//! ```no_run
//! # async fn run() -> Result<(), scihub::Error> {
//! use scihub::SciHub;
//!
//! let mut sh = SciHub::new().await?;
//! let papers = sh.search("quantum entanglement", 5).await?;
//! for p in &papers {
//!     println!("{} -> {}", p.name, p.url);
//! }
//!
//! sh.download("10.1038/nphys1170", ".", None).await?;
//! # Ok(())
//! # }
//! ```

pub use tokio;

pub mod client;
pub mod error;
pub mod fetch;
pub mod search;

#[cfg(feature = "providers")]
pub mod providers;

pub use client::SciHub;
pub use error::{Error, Result};
pub use fetch::{classify, generate_name, FetchedPaper, IdKind};
pub use search::Paper;
