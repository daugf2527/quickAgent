#![deny(warnings)]

fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--tool") => rust_pptx::tool_rpc::serve(),
        _ => anyhow::bail!("usage: ppt-server --tool"),
    }
}
