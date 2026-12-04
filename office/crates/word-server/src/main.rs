use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--tool") => rust_docx::tool_rpc::stdio(),
        None => rust_docx::server::serve().await,
        Some(_) => anyhow::bail!("usage: rust-docx [--tool]"),
    }
}
