use qa_hermitcrab::{
    ClauseHippo256, Hcom1OperatorReasoner, HermitCrabMemoryEngine, RecallRequest,
    sync_workspace_sources,
};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("usage: ab_bench_helper <workspace_root> <brain_db> <hce1_path> <hcom1_path>");
        std::process::exit(2);
    }
    let ws_root = PathBuf::from(&args[1]);
    let brain_db = PathBuf::from(&args[2]);
    let hce1_path = PathBuf::from(&args[3]);
    let hcom1_path = PathBuf::from(&args[4]);

    let t0 = Instant::now();
    let mut eng = HermitCrabMemoryEngine::open(&brain_db).expect("open brain db");
    let hce1 = Arc::new(ClauseHippo256::load_hce1(&hce1_path).expect("load hce1"));
    let hcom1 = Arc::new(Hcom1OperatorReasoner::load_hcom1(&hcom1_path).expect("load hcom1"));
    eng.attach_clause_hippo_256(hce1).expect("attach hce1");
    eng.attach_hcom1_reasoner(hcom1);
    let sync_rep = sync_workspace_sources(&mut eng, &ws_root, None).expect("sync workspace");
    let cv_stats = eng.sync_code_vectors_with_budget(&ws_root, 512);
    let init_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let ready = json!({
        "ready": true,
        "init_ms": (init_ms * 10.0).round() / 10.0,
        "status": eng.status(),
        "code_vectors": cv_stats,
        "sync": sync_rep,
    });
    println!("{}", ready);
    let _ = io::stdout().flush();

    let stdin = io::stdin();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                println!("{}", json!({ "error": format!("bad json: {e}") }));
                let _ = io::stdout().flush();
                continue;
            }
        };
        let query = req["query"].as_str().unwrap_or("");
        let top_k = req["top_k"].as_u64().unwrap_or(5) as usize;
        let resp = eng.recall(&RecallRequest {
            query: query.to_string(),
            scope: None,
            source_kind: None,
            include_stale: false,
            top_k,
        });
        let hits: Vec<Value> = resp
            .hits
            .iter()
            .take(top_k.min(3))
            .map(|h| {
                let compact_content: String = h.content.chars().take(480).collect();
                let locs: Vec<String> = h
                    .resolved_anchors
                    .iter()
                    .take(4)
                    .map(|a| format!("{}:L{}-L{} ({})", a.file_path, a.start_line, a.end_line, a.symbol))
                    .collect();
                json!({
                    "ref": h.source_ref,
                    "kind": h.source_kind,
                    "title": h.title,
                    "summary": compact_content,
                    "anchors": h.anchors.iter().take(4).collect::<Vec<_>>(),
                    "exact_lines": locs,
                    "score": (h.score * 100.0).round() / 100.0,
                })
            })
            .collect();
        let code_hits: Vec<Value> = resp
            .code_hits
            .iter()
            .take(3)
            .map(|c| {
                json!({
                    "loc": format!("{}:L{}-L{}", c.file_path, c.start_line, c.end_line),
                    "symbol": c.symbol,
                    "sig": c.signature,
                    "doc": c.summary,
                })
            })
            .collect();
        let out = json!({
            "latency_ms": (resp.latency_ms * 100.0).round() / 100.0,
            "confident": resp.confident,
            "operator_judgment": resp.operator_judgment,
            "hits": hits,
            "code_hits": code_hits,
        });
        println!("{}", out);
        let _ = io::stdout().flush();
    }
}
