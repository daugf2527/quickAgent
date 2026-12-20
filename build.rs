//! Ship the curated portrait skill with the core linked by all three desktop builds.
//! Only the named domain modules are inputs, never the workspace database or artwork.
use std::{collections::BTreeSet, env, fs, path::PathBuf};

fn input(path: &str) -> String {
    println!("cargo:rerun-if-changed={path}");
    fs::read_to_string(path).unwrap_or_else(|err| panic!("portrait-flow-sketch: {path}: {err}"))
}

fn main() {
    let names = input(".agents/skills/portrait-flow-sketch/blueprints.txt");
    let mut seen = BTreeSet::new();
    let mut output = String::from("&[\n");
    for name in names.lines().map(str::trim).filter(|s| !s.is_empty()) {
        assert!(
            name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') && seen.insert(name),
            "invalid or duplicate portrait module: {name}"
        );
        let raw = input(&format!(".quickagent/blueprint/modules/domain/{name}.js"));
        // The observer writes one provenance field per class. Omit it before embedding,
        // not at runtime, so task identifiers do not end up in the distributed binary.
        let public = raw
            .lines()
            .filter(|line| !line.trim_start().starts_with("static provenance = ["))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            public.contains("export class ") && !public.contains("task_id")
                && !public.contains("static provenance"),
            "check module format and private metadata in {name}"
        );
        output.push_str(&format!("    (\"domain.{name}\", {public:?}),\n"));
    }
    assert!(!seen.is_empty(), "portrait blueprint list is empty");
    output.push_str("]\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("portrait_modules.rs"), output).unwrap();
}
