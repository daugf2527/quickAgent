//! Read-only skill and Blueprint defaults. No installation into the user's project.
use super::js_modules::{ParsedJsModule, parse_js_module};
use serde_json::{Value, json};
use std::sync::LazyLock;

pub(crate) const NAME: &str = "portrait-flow-sketch";
const SKILL: &str = include_str!("../../../../.agents/skills/portrait-flow-sketch/SKILL.md");
const MODULES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/portrait_modules.rs"));

pub(crate) fn description() -> &'static str {
    SKILL.lines().find_map(|s| s.strip_prefix("description: ")).unwrap_or(NAME)
}

pub(crate) fn read(name: &str) -> Option<Value> {
    (name == NAME).then(|| json!({
        "skill": NAME, "scope": "bundled", "source": "builtin:portrait-flow-sketch",
        "content": SKILL, "tools": [],
        "blueprints": MODULES.iter().map(|(ns, _)| ns).collect::<Vec<_>>()
    }))
}

pub(crate) fn requested(plugin: Option<&str>, prompt: &str) -> bool {
    let text = prompt.trim_start();
    plugin == Some("design") || text.contains(NAME) || text.starts_with("当前处于矢量绘图与 UI 设计工作台")
        || text.strip_prefix("<studio-view-context")
            .and_then(|rest| rest.split_once("</studio-view-context>"))
            .is_some_and(|(context, _)| context.contains("design.*") || context.contains(".qdesign"))
}

pub(super) fn extend(modules: &mut Vec<ParsedJsModule>, errors: &mut Vec<String>) {
    for &(ns, source) in MODULES {
        if modules.iter().any(|m| m.namespace == ns) {
            continue;
        }
        match parse_js_module(ns, source) {
            Ok(module) => modules.push(module),
            Err(err) => errors.push(format!("{NAME}/{ns}: {err}")),
        }
    }
}

pub(super) fn standalone() -> Option<String> {
    static BUNDLE: LazyLock<Option<String>> = LazyLock::new(|| {
        let (mut modules, mut errors) = (Vec::new(), Vec::new());
        extend(&mut modules, &mut errors);
        super::js_modules::bundle_modules_for_vm_with_diagnostics(&modules, errors).ok().flatten()
    });
    BUNDLE.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent_program::{Runtime, State, libraries, runtime::blueprint::preload};
    use crate::server::builtin_plugins::blueprint::turn_vm_bundle;
    use std::fs;

    fn evaluate(bundle: &str, expression: &str, count: usize) -> Value {
        let libs = libraries::builtin();
        let mut repl = Runtime::new_repl(libs.clone()).unwrap();
        let report = preload(&mut repl, &libs, bundle);
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        assert_eq!(report.loaded, count);
        repl.prepare_segment(expression, libs, false).unwrap();
        match repl.next() {
            State::Returned(value) => value,
            other => panic!("expected a pure Blueprint result, got {other:?}"),
        }
    }

    #[test]
    fn empty_workspace_has_the_skill_and_executable_knowledge_without_seeding_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let skill = read(NAME).unwrap();
        assert!(SKILL.lines().any(|line| line == format!("name: {NAME}")));
        assert!(skill["content"].as_str().unwrap().contains("阴影线"));
        assert!(read("other").is_none());
        assert_eq!(skill["blueprints"].as_array().unwrap().len(), 4);
        assert!(MODULES.iter().all(|(_, src)| !src.contains("task_") && !src.contains("provenance")));
        assert!(turn_vm_bundle(Some(root), false).is_none());
        let bundle = turn_vm_bundle(Some(root), true).unwrap();
        assert_eq!(turn_vm_bundle(None, true).as_deref(), Some(bundle.as_str()));
        let result = evaluate(&bundle, r#"
            const d = BP.domain;
            return [d.portrait_study.PortraitFeature.rules.length,
                d.design_studio.StylusSimulation.rules.join(' ').includes('柳叶'),
                new d.painting_review.StageReview().target('structure').scale,
                typeof d.proportion_study.ProportionStudy];
        "#, 4);
        assert!(result[0].as_u64().unwrap() > 0);
        assert_eq!(result[1], true);
        assert_eq!(result[2], 0.25);
        assert_eq!(result[3], "function");
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    }

    #[test]
    fn project_module_wins_and_drawing_cache_does_not_leak_into_other_turns() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join(".quickagent/blueprint/modules/domain");
        fs::create_dir_all(&dir).unwrap();
        let local = "export class Local { static value = 'local'; }";
        let file = dir.join("portrait_study.js");
        fs::write(&file, local).unwrap();
        let combined = turn_vm_bundle(Some(root), true).unwrap();
        let other = turn_vm_bundle(Some(root), false).unwrap();
        assert_eq!(evaluate(&combined, "return BP.domain.portrait_study.Local.value;", 4), "local");
        assert_eq!(evaluate(&other, "return Object.keys(BP.domain);", 1), json!(["portrait_study"]));
        assert_eq!(turn_vm_bundle(Some(root), true).unwrap(), combined);
        assert_eq!(fs::read_to_string(file).unwrap(), local);
    }

    #[test]
    fn drawing_context_or_explicit_skill_only() {
        assert!(requested(Some("design"), "继续"));
        assert!(requested(None, "/portrait-flow-sketch 画眼睛"));
        assert!(requested(None, "<studio-view-context label=\"绘图\">支持 design.*</studio-view-context>"));
        assert!(!requested(None, "普通编程任务"));
        assert!(!requested(None, "<studio-view-context>Excel</studio-view-context>"));
    }
}
