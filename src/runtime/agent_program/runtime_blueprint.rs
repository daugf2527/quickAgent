//! Blueprint preload uses ordinary VM segments, but never dispatches host actions.
use super::{Runtime, State};
use crate::runtime::agent_program::libraries::Libraries;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const HEADER: &str = "/* quickagent-blueprint-vm-v1 ";
const HEADER_END: &str = " */\n";
const BOOTSTRAP: &str = r#"const BP = Object.create(null);
globalThis.BP = BP;
const __qa_blueprint_namespace = (path) => {
  let cur = BP;
  for (const segment of path.split('.')) {
    if (!cur[segment]) cur[segment] = Object.create(null);
    if (typeof cur[segment] !== 'object') throw new Error('Blueprint namespace collision: ' + path);
    cur = cur[segment];
  }
  return cur;
};
"#;

pub(crate) struct ModuleSegment {
    pub namespace: String,
    pub dependencies: Vec<String>,
    pub source: String,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    diagnostics: Vec<String>,
    modules: Vec<ModuleEntry>,
}

#[derive(Serialize, Deserialize)]
struct ModuleEntry {
    namespace: String,
    dependencies: Vec<String>,
    bytes: usize,
}

// The concatenation still runs as a regular script for callers that only have the string.
// The runtime uses byte lengths rather than finding delimiters in user-controlled source.
pub(crate) fn encode_bundle(
    segments: Vec<ModuleSegment>,
    diagnostics: Vec<String>,
) -> Result<String> {
    let mut source = String::from(BOOTSTRAP);
    let modules = segments
        .into_iter()
        .map(|module| {
            source.push_str(&module.source);
            ModuleEntry {
                namespace: module.namespace,
                dependencies: module.dependencies,
                bytes: module.source.len(),
            }
        })
        .collect();
    let manifest = serde_json::to_string(&Manifest {
        diagnostics,
        modules,
    })?
    .replace("*/", "*\\/");
    Ok(format!("{HEADER}{manifest}{HEADER_END}{source}"))
}

fn decode_bundle(bundle: &str) -> Result<(Manifest, Vec<&str>)> {
    let (manifest, body) = bundle
        .strip_prefix(HEADER)
        .and_then(|rest| rest.split_once(HEADER_END))
        .context("missing Blueprint VM bundle manifest")?;
    let manifest: Manifest = serde_json::from_str(manifest)?;
    let mut remaining = body
        .strip_prefix(BOOTSTRAP)
        .context("missing Blueprint VM bootstrap")?;
    let mut sources = Vec::with_capacity(manifest.modules.len());
    for module in &manifest.modules {
        let (source, rest) = remaining
            .split_at_checked(module.bytes)
            .context("invalid Blueprint VM segment length")?;
        sources.push(source);
        remaining = rest;
    }
    ensure!(
        remaining.is_empty(),
        "unexpected trailing Blueprint VM bundle source"
    );
    Ok((manifest, sources))
}

#[derive(Default)]
pub(crate) struct PreloadReport {
    pub loaded: usize,
    pub diagnostics: Vec<String>,
}

fn run_segment(repl: &mut Runtime, libs: &Libraries, source: &str) -> Result<()> {
    repl.prepare_segment(source, libs.clone(), false)
        .context("could not compile VM segment")?;
    match repl.next() {
        State::Returned(_) => Ok(()),
        State::Failed(error) => {
            let message = error.get("message").and_then(|v| v.as_str());
            match message {
                Some(message) => bail!("initialization failed: {message}"),
                None => bail!("initialization failed: {error}"),
            }
        }
        State::Action(_) => bail!("host actions are not allowed during module preload"),
        State::Waiting => bail!("waiting is not allowed during module preload"),
    }
}

pub(crate) fn preload(repl: &mut Runtime, libs: &Libraries, bundle: &str) -> PreloadReport {
    let (manifest, sources) = match decode_bundle(bundle) {
        Ok(decoded) => decoded,
        Err(error) => {
            return PreloadReport {
                loaded: 0,
                diagnostics: vec![format!("{error:#}")],
            };
        }
    };
    let mut diagnostics = manifest.diagnostics;
    let mut boot = repl.clone();
    if let Err(error) = run_segment(&mut boot, libs, BOOTSTRAP) {
        diagnostics.push(format!("Blueprint VM bootstrap: {error:#}"));
        return PreloadReport {
            loaded: 0,
            diagnostics,
        };
    }
    *repl = boot;

    let mut loaded = BTreeSet::new();
    for (module, source) in manifest.modules.into_iter().zip(sources) {
        let missing = module
            .dependencies
            .iter()
            .find(|dep| !loaded.contains(*dep));
        let result = if let Some(dep) = missing {
            Err(anyhow!("dependency `{dep}` did not load"))
        } else {
            // Runtime rollback alone does not undo changes to the heap or drop pending
            // actions. Execute on a copy and only commit a completed, successful segment.
            let mut candidate = repl.clone();
            run_segment(&mut candidate, libs, source).map(|()| *repl = candidate)
        };
        match result {
            Ok(()) => {
                loaded.insert(module.namespace);
            }
            Err(error) => diagnostics.push(format!("{}: {error:#}", module.namespace)),
        }
    }
    PreloadReport {
        loaded: loaded.len(),
        diagnostics,
    }
}
