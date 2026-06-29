// Fetch a paper by DOI and save it to the current directory.
// cargo run --example fetch_doi -- 10.1038/nphys1170

use scihub::SciHub;

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        // Print Display (the explanatory message), not Debug.
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), scihub::Error> {
    let identifier = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "10.1038/nphys1170".to_string());

    let mut sh = SciHub::new().await?;
    let paper = sh.download(&identifier, ".", None).await?;
    println!("saved {} ({} bytes) from {}", paper.name, paper.pdf.len(), paper.url);
    Ok(())
}
