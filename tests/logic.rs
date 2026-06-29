// Unit tests for classify and generate_name. No network.

use scihub::{classify, generate_name, IdKind};

#[test]
fn classify_url_direct() {
    assert_eq!(classify("https://example.com/paper.pdf"), IdKind::UrlDirect);
    assert_eq!(classify("http://example.com/paper.pdf"), IdKind::UrlDirect);
}

#[test]
fn classify_url_non_direct() {
    assert_eq!(classify("https://example.com/paper"), IdKind::UrlNonDirect);
}

#[test]
fn classify_pmid() {
    assert_eq!(classify("12345678"), IdKind::Pmid);
}

#[test]
fn classify_doi() {
    assert_eq!(classify("10.1038/nphys1170"), IdKind::Doi);
}

#[test]
fn generate_name_hash_and_tail() {
    // md5("") = d41d8cd98f00b204e9800998ecf8427e
    let name = generate_name("https://host.sci-hub.io/abc/long-paper-filename.pdf", b"");
    assert!(name.starts_with("d41d8cd98f00b204e9800998ecf8427e-"));
    // tail is the last 20 chars of the basename.
    assert!(name.ends_with("g-paper-filename.pdf"));
}

#[test]
fn generate_name_strips_view_fragment() {
    let name = generate_name("https://host/paper.pdf#view=FitH", b"");
    assert!(name.ends_with("paper.pdf"));
    assert!(!name.contains("#view"));
}
