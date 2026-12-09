#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> anyhow::Result<()> {
    codex_workspace_mcp::memory_trim::configure_allocator();
    codex_workspace_mcp::run_cli()
}
