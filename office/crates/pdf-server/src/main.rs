#![deny(warnings)]

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--tool") => rust_pdf::tool_rpc::serve(),
        None => rust_pdf::server::serve().await,
        Some(_) => anyhow::bail!("usage: pdf-server [--tool]"),
    }
}
