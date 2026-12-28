//! Derive restrictions only from the admitted user message, never tool arguments.
use super::{Session, question_evidence::parts};
use crate::server::agent_service;
use anyhow::{Context, Result, ensure};
use regex::Regex;
use rusqlite::params;
use serde_json::{Value, json};
use standard_retrieval::standard_edition::{EDITION, first, key};
use std::{collections::BTreeSet, sync::LazyLock};

static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"((?:19|20)[0-9]{2})[-年/]([0-9]{1,2})[-月/]([0-9]{1,2})日?").unwrap()
});
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"((?:19|20)[0-9]{2})\s*年?版").unwrap());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"《([^《》\n]{4,80})》").unwrap());
static BASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:GB|JGJ|DL|SL|NB|TB|CJJ|JTG|DB[0-9]+)(?:[/／]T)?[ \t]*[0-9]{2,9}(?:\.[0-9]+)*",
    )
    .unwrap()
});

pub(super) fn from_turn(s: &Session<'_>, args: &Value) -> Result<Option<Value>> {
    if args["action"] == "libraries" || s.task.starts_with("task_sub_") {
        return Ok(None);
    }
    let db = agent_service::open_db(s.state.workspace.root())?;
    let raw:String=db.query_row("SELECT data FROM agent_task_events WHERE task_id=?1 AND kind='user/message' AND json_extract(data,'$.turn')=?2 ORDER BY seq LIMIT 1",params![s.task,s.turn],|r|r.get(0))?;
    let msg: Value = serde_json::from_str(&raw)?;
    let prompt = msg["message"]["content"]
        .as_array()
        .context("无法确认本轮问题")?
        .iter()
        .filter(|v| v["type"] == "text")
        .filter_map(|v| v["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    policy(&prompt, args)
}

fn policy(prompt: &str, args: &Value) -> Result<Option<Value>> {
    let questions = parts(prompt);
    if questions.is_empty() {
        return for_lookup(prompt, args);
    }
    let ids = args["question_ids"].as_array();
    let mut common = None;
    let head = prompt
        .split_once(
            questions
                .values()
                .min_by_key(|s| s.as_ptr())
                .unwrap()
                .trim(),
        )
        .map_or("", |p| p.0);
    let mut seen = false;
    if let Some(ids) = ids {
        ensure!(
            !ids.is_empty()
                && ids.iter().all(|v| v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .is_some_and(|n| questions.contains_key(&n))),
            "请使用原题号"
        );
    }
    for (&n, part) in &questions {
        if ids.is_some_and(|list| !list.contains(&json!(n))) {
            continue;
        }
        let current = for_lookup(&format!("{head}\n{part}"), args)?;
        ensure!(
            !seen || current == common,
            "不同版本的题目须按原题号分开查询"
        );
        common = current;
        seen = true;
    }
    Ok(common)
}
fn for_lookup(prompt: &str, args: &Value) -> Result<Option<Value>> {
    if DATE.find_iter(prompt).count() < 2 {
        return one(prompt);
    }
    let mut days = BTreeSet::new();
    for d in DATE.captures_iter(prompt) {
        let day = chrono::NaiveDate::from_ymd_opt(d[1].parse()?, d[2].parse()?, d[3].parse()?)
            .context("基准日期无效")?;
        days.insert(day.to_string());
    }
    let requested = args["as_of_date"].as_str().unwrap_or("");
    ensure!(
        days.contains(requested),
        "请按原题日期逐次调用，每次用 as_of_date 指定其中一天，分别给出版本和出处。可选日期 {days:?}"
    );
    let single = DATE.replace_all(prompt, " ");
    one(&format!("{single} 截至{requested}"))
}

fn one(prompt: &str) -> Result<Option<Value>> {
    let mut edition = edition_only(prompt)?;
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?:^|[^不非别勿要])(?:只|仅|限定|限于)(?:允许|需要|要|限)?(?:检索|查询|搜索|依据|参考|使用|采用|看|查|找|用|按|搜|从|在)?\s*(?:现行规范库里?的?|本库的?|现行的?)?\s*((?:国家标准|行业标准|地方标准|团体标准|企业标准|国标|行标|地标|团标|企标)(?:\s*(?:和|及|或|、|与)\s*(?:国家标准|行业标准|地方标准|团体标准|企业标准|国标|行标|地标|团标|企标))*)"
    ).unwrap()
    });
    let mut categories = BTreeSet::new();
    for m in LIMIT.captures_iter(prompt) {
        for (short, long, key) in [
            ("国标", "国家标准", "national"),
            ("行标", "行业标准", "industry"),
            ("地标", "地方标准", "local"),
            ("团标", "团体标准", "group"),
            ("企标", "企业标准", "enterprise"),
        ] {
            if m[1].contains(short) || m[1].contains(long) {
                categories.insert(key);
            }
        }
    }
    if !categories.is_empty() {
        edition.get_or_insert_with(|| json!({}))["standard_categories"] = json!(categories);
    }
    Ok(edition)
}
// For an explicit identity question the number is a hypothesis. Bind both
// retrieval and citation checks to the named original, even on a negative answer.
pub(super) fn identity_title(prompt: &str) -> Option<&str> {
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:编号|标准号|文件号|代号)\s*(?:是不是|是否为|是|为)\s*$").unwrap()
    });
    static AFTER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:是|是不是|是否为)(?:它|该文件|这份文件|这份标准|该标准|原件)?的?(?:编号|文件编号|标准号|文件号|代号)(?:吗|么|[？?])").unwrap()
    });
    let title = TITLE.captures(prompt)?;
    let code = EDITION.find(prompt)?;
    if TITLE.find_iter(prompt).count() != 1
        || EDITION.find_iter(prompt).count() != 1
        || title.get(0)?.end() > code.start()
        || DATE.is_match(prompt)
        || YEAR.is_match(prompt)
        || [
            "旧版",
            "老版",
            "历史版",
            "废止版",
            "上一版",
            "现行",
            "当前有效",
            "只查该版",
        ]
        .iter()
        .any(|w| prompt.contains(w))
    {
        return None;
    }
    let suffix = prompt[code.end()..].trim();
    let direct = BEFORE.is_match(&prompt[..code.start()])
        && matches!(suffix, "吗" | "吗？" | "吗?" | "？" | "?");
    (direct || AFTER.is_match(suffix)).then(|| title.get(1).unwrap().as_str())
}

fn normalize_wrapped_codes(prompt: &str) -> String {
    // Rejoin standard edition codes broken across terminal/markdown line wraps
    // e.g. "Q/ZSD1422004-\n  │ 2020" -> "Q/ZSD1422004-2020"
    static WRAPPED_YEAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([-—－–‑])[ \t]*\r?\n[ \t│|]*((?:19|20)[0-9]{2})\b").unwrap()
    });
    WRAPPED_YEAR.replace_all(prompt, "$1$2").into_owned()
}

fn edition_only(prompt: &str) -> Result<Option<Value>> {
    let normalized = normalize_wrapped_codes(prompt);
    let prompt = normalized.as_str();
    if let Some(title) = identity_title(prompt) {
        return Ok(Some(
            json!({"mode":"DISCOVER","title":title,"codes":[],"year":"","as_of_date":"","require_selection":false}),
        ));
    }
    let mut codes: BTreeSet<_> = EDITION
        .find_iter(prompt)
        .filter_map(|m| first(m.as_str()))
        .collect();
    let mut title = String::new();
    let mut year = String::new();
    let mut mode = if codes.len() > 1 { "COMPARE" } else { "EXACT" };
    if codes.is_empty() {
        if let Some(m) = BASE.find(prompt) {
            codes.insert(key(m.as_str()));
        } else if let Some(c) = TITLE.captures(prompt) {
            if !["标准", "规范", "规程", "导则", "企标"]
                .iter()
                .any(|s| prompt.contains(s))
            {
                return Ok(None);
            }
            ensure!(TITLE.find_iter(prompt).count() == 1, "多本规范请按题号分开");
            title = c[1].to_string();
        } else {
            return Ok(None);
        }
        if let Some(c) = YEAR.captures(prompt) {
            year = c[1].to_owned();
            if let Some(code) = codes.pop_first() {
                codes.insert(format!("{code}-{year}"));
            }
        } else {
            mode = if prompt.contains("现行") || prompt.contains("当前有效") {
                "CURRENT"
            } else {
                "DISCOVER"
            }
        }
    }
    let mut day = String::new();
    if let Some(c) = DATE.captures(prompt) {
        ensure!(
            DATE.find_iter(prompt).count() == 1,
            "多个基准日期请分题查询"
        );
        day = chrono::NaiveDate::from_ymd_opt(c[1].parse()?, c[2].parse()?, c[3].parse()?)
            .context("基准日期无效")?
            .to_string();
        if matches!(mode, "CURRENT" | "DISCOVER") {
            mode = "AS_OF"
        }
    }
    let require_selection = mode == "DISCOVER"
        && ["旧版", "老版", "原版", "上一版", "历史版", "废止版"]
            .iter()
            .any(|v| prompt.contains(v));
    let allow_cross_check = mode == "COMPARE"
        || [
            "废止",
            "替代",
            "代替",
            "上位",
            "下位",
            "冲突",
            "全文强制",
            "强制性国标",
            "强制性国家标准",
            "通用规范",
            "新条文",
            "新版",
            "对比",
            "比较",
        ]
        .iter()
        .any(|v| prompt.contains(v));
    let mut scope = json!({"mode":mode,"codes":codes,"title":title,"year":year,"as_of_date":day,"require_selection":require_selection});
    if allow_cross_check {
        scope["allow_cross_check"] = json!(true);
    }
    Ok(Some(scope))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguish_candidate_from_constraint() {
        for q in [
            "查《安全检查与隐患整改（发布）》原文，GB/T 33000-2016 是它的编号吗？",
            "《安全检查与隐患整改》的编号是不是 GB/T 33000-2016？",
        ] {
            let r = one(q).unwrap().unwrap();
            assert_eq!(r["mode"], "DISCOVER");
            assert_eq!(r["codes"], json!([]));
            assert!(r["title"].as_str().unwrap().starts_with("安全检查"));
        }
        for q in [
            "按 GB/T 33000-2016 核对《安全检查与隐患整改》",
            "《安全检查与隐患整改》按 GB/T 33000-2016 查旧版",
            "《安全检查与隐患整改》GB/T 33000-2016 是现行的吗？",
        ] {
            assert_eq!(one(q).unwrap().unwrap()["mode"], "EXACT");
        }
    }
    #[test]
    fn category_stays_with_question() {
        assert_eq!(
            one("只查现行规范库里的行业标准，JGJ 276-2012 是国标还是行标？")
                .unwrap()
                .unwrap()["standard_categories"],
            json!(["industry"])
        );
        assert_eq!(
            one("只看国标和团标").unwrap().unwrap()["standard_categories"],
            json!(["group", "national"])
        );
        assert!(one("不要只查企标").unwrap().is_none());
        assert!(policy("1. 只查企标\n2. 只查行标", &json!({})).is_err());
        assert_eq!(
            policy("1. 只查企标\n2. 只查行标", &json!({"question_ids":[1]}))
                .unwrap()
                .unwrap()["standard_categories"],
            json!(["enterprise"])
        );
    }
    #[test]
    fn abolition_and_upper_law_question_allows_cross_check() {
        let q = "我编施工方案准备继续引用《建筑地基基础设计规范》GB 50007-2011 的第 5.1.3 条和第 6.1.1 条作为强制性依据，这样写合规吗？有没有被哪本上位全文强制规范废止？对应的现行新条文号是什么？";
        let r = one(q).unwrap().unwrap();
        assert_eq!(r["mode"], "EXACT");
        assert_eq!(r["codes"], json!(["GB 50007-2011"]));
        assert_eq!(r["allow_cross_check"], json!(true));
        let pinned = one("按 GB 50007-2011 查第 5.1.3 条原文").unwrap().unwrap();
        assert_eq!(pinned["mode"], "EXACT");
        assert!(pinned.get("allow_cross_check").is_none());
    }
    #[test]
    fn wrapped_enterprise_code_is_preserved_in_compare() {
        let q = "同时涉及 DL/T 5181-2017、DB52/T 1609-2021、T/CDSA 305.26-2022 以及企标 Q/ZSD1422004-\n  │ 2020。";
        let r = one(q).unwrap().unwrap();
        assert_eq!(r["mode"], "COMPARE");
        assert_eq!(
            r["codes"],
            json!([
                "DB52/T 1609-2021",
                "DL/T 5181-2017",
                "Q/ZSD1422004-2020",
                "T/CDSA 305.26-2022"
            ])
        );
    }
    #[test]
    fn multiple_dates_require_one_of_the_requested_days() {
        let prompt = "按 GB 12523，2025年12月31日和2026年1月1日分别引用哪一版？";
        for day in ["2025-12-31", "2026-01-01"] {
            let scope = policy(prompt, &json!({"as_of_date":day})).unwrap().unwrap();
            assert_eq!(scope["mode"], "AS_OF");
            assert_eq!(scope["as_of_date"], day);
        }
        assert!(policy(prompt, &json!({"as_of_date":"2026-03-01"})).is_err());
        assert!(policy(prompt, &json!({})).is_err());
    }
    #[test]
    fn scopes_follow_original_question() {
        let q = "1. 按 GB 12523—2011 查\n2. 按 GB 12523-2025 查";
        assert!(policy(q, &json!({})).is_err());
        assert_eq!(
            policy(q, &json!({"question_ids":[1],"message":"GB 12523-2025"}))
                .unwrap()
                .unwrap()["codes"],
            json!(["GB 12523-2011"])
        );
        assert!(policy(q, &json!({"question_ids":[3]})).is_err());
        assert_eq!(
            one("按2023年4月1日 GB 12523").unwrap().unwrap()["mode"],
            "AS_OF"
        );
        assert_eq!(
            one("按2016版《建筑施工高处作业安全技术规范》")
                .unwrap()
                .unwrap()["year"],
            "2016"
        );
        assert_eq!(one("按现行 GB 12523").unwrap().unwrap()["mode"], "CURRENT");
        assert_eq!(
            one("GB 12523-2011 对比 GB 12523-2025").unwrap().unwrap()["mode"],
            "COMPARE"
        );
        assert_eq!(
            one("查旧版 GB 12523").unwrap().unwrap()["require_selection"],
            true
        );
        assert!(one("普通工作问题").unwrap().is_none());
    }
}
