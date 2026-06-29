use thiserror::Error;

/// Errors returned by the Sci-Hub client.
#[derive(Debug, Error)]
pub enum Error {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("No Sci-Hub mirrors left to try (none discovered, or every mirror was exhausted/blocked)")]
    OutOfUrls,

    #[error(
        "Sci-Hub served a captcha for {identifier} (mirror {url}); could not retrieve the PDF. \
         The mirror is rate-limiting this IP; try again later or from a different network"
    )]
    CaptchaNeeded { identifier: String, url: String },

    #[error(
        "Google Scholar returned a captcha for query \"{0}\". \
         Build with the `providers` feature to fall back to metadata providers"
    )]
    SearchCaptcha(String),

    #[error(
        "No PDF found for {0} on any Sci-Hub mirror. The paper may not be hosted there, \
         every mirror may have served a captcha, or the identifier was not a valid DOI/PMID/URL"
    )]
    NoDirectUrl(String),

    #[error("provider {provider} failed: {message}")]
    Provider { provider: String, message: String },

    #[error("invalid proxy: {0}")]
    InvalidProxy(String),

    #[error("url parse error: {0}")]
    Url(#[from] url::ParseError),
}

pub type Result<T> = std::result::Result<T, Error>;
