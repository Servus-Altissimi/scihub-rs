// Search Google Scholar and print results.
// cargo run --example search -- "quantum entanglement"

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
    let query = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "quantum entanglement".to_string());

    let sh = SciHub::new().await?;
    let papers = sh.search(&query, 10).await?;
    for p in &papers {
        println!("{}\n  {}", p.name.trim(), p.url);
    }
    Ok(())
}
