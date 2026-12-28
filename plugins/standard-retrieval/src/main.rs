use anyhow::{Context, Result};
use std::{env, io::Read};
#[tokio::main]
async fn main() -> Result<()> {
    if env::args().nth(1).as_deref() == Some("--schema") {
        println!("{}", include_str!("../tool.json"));
        return Ok(());
    }
    let base = env::var("RAG_V2_BASE_URL").context("set RAG_V2_BASE_URL in the host")?;
    env::var("STANDARD_LIBRARIES").context("set STANDARD_LIBRARIES as JSON in the host")?;
    let mut input = String::new();
    std::io::stdin()
        .take(24 * 1024 * 1024)
        .read_to_string(&mut input)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    println!(
        "{}",
        standard_retrieval::run(&client, &base, &serde_json::from_str(&input)?).await?
    );
    Ok(())
}
