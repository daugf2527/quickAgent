//! Pure-JS executable Blueprint modules (`.quickagent/blueprint/modules/**/*.js`).
//!
//! Responsibilities:
//! 1. Cross-platform namespace normalization & safe path resolution (`xiaomi.ev` <-> `xiaomi/ev.js`).
//! 2. SWC syntax validation & AST extraction of classes, `extends` inheritance,
//!    composition properties (`ev = new XiaomiSU7()`), static anchors/rules, and
//!    method bodies (`this.ev.drive()`, `io.read(...)`).
//! 3. Topological JS bundling for live execution inside `run_js` (`bp.<namespace>.<Class>`).

use super::model::{PropertyKind, clean_anchor_ref};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use swc_common::{
    BytePos, FileName, SourceMap, Spanned,
    comments::{Comments, SingleThreadedComments},
    sync::Lrc,
};
use swc_ecma_ast as ast;
use swc_ecma_parser::{EsSyntax, Parser, StringInput, Syntax, lexer::Lexer};
use swc_ecma_visit::{Visit, VisitWith};

pub(super) const MAX_MODULE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct JsModuleFile {
    pub namespace: String,
    pub rel_file: String,
    pub code: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct JsImportBinding {
    pub local: String,
    pub imported: String,
    pub source_namespace: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ParsedJsProperty {
    pub name: String,
    pub kind: PropertyKind,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_class: Option<String>,
    #[serde(default)]
    pub is_static: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ParsedJsCall {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_prop: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_class: Option<String>,
    pub target_method: String,
    #[serde(default)]
    pub order: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ParsedJsMethod {
    pub name: String,
    #[serde(default)]
    pub params: Vec<String>,
    #[serde(default)]
    pub is_async: bool,
    #[serde(default)]
    pub is_static: bool,
    #[serde(default)]
    pub summary: String,
    pub line_start: usize,
    pub line_end: usize,
    #[serde(default)]
    pub calls: Vec<ParsedJsCall>,
    #[serde(default)]
    pub anchor_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ParsedJsClass {
    pub id: String,
    pub namespace: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    #[serde(default)]
    pub summary: String,
    pub line_start: usize,
    pub line_end: usize,
    #[serde(default)]
    pub anchors: Vec<String>,
    #[serde(default)]
    pub rules: Vec<String>,
    #[serde(default)]
    pub provenance: Vec<super::model::TurnProvenance>,
    #[serde(default)]
    pub entity_kind: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub properties: Vec<ParsedJsProperty>,
    #[serde(default)]
    pub methods: Vec<ParsedJsMethod>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ParsedJsModule {
    pub namespace: String,
    pub rel_file: String,
    pub code: String,
    #[serde(default)]
    pub imports: Vec<JsImportBinding>,
    #[serde(default)]
    pub classes: Vec<ParsedJsClass>,
    #[serde(default)]
    pub exported_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub export_aliases: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_export: Option<String>,
}

/// Normalize a module namespace or relative path (`xiaomi/ev.js` or `xiaomi.ev`)
/// into `(dot_namespace, rel_file_posix)` e.g. `("xiaomi.ev", "xiaomi/ev.js")`.
pub(super) fn normalize_namespace(raw: &str) -> Result<(String, String)> {
    let trimmed = raw
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_owned();
    ensure!(!trimmed.is_empty(), "blueprint module namespace is required");
    ensure!(
        !trimmed.contains("..") && !trimmed.contains(':'),
        "invalid blueprint module namespace: {raw}"
    );
    let without_ext = trimmed
        .strip_suffix(".mjs")
        .or_else(|| trimmed.strip_suffix(".js"))
        .unwrap_or(&trimmed);
    let segments: Vec<&str> = without_ext
        .split(['.', '/'])
        .filter(|seg| !seg.is_empty())
        .collect();
    ensure!(
        !segments.is_empty() && segments.len() <= 8,
        "invalid blueprint module namespace depth: {raw}"
    );
    let mut clean_segments = Vec::with_capacity(segments.len());
    for seg in segments {
        ensure!(
            seg.len() <= 64
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                && seg.as_bytes()[0] != b'-',
            "invalid namespace segment `{seg}`"
        );
        clean_segments.push(seg.to_owned());
    }
    let dot_ns = clean_segments.join(".");
    let rel_file = format!("{}.js", clean_segments.join("/"));
    Ok((dot_ns, rel_file))
}

/// Resolve a relative import specifier like `../base/vehicle.js` or `./su7` from `from_ns`.
pub(super) fn resolve_import_namespace(from_ns: &str, spec: &str) -> Option<String> {
    let raw = spec.trim().replace('\\', "/");
    if raw.is_empty() || raw.starts_with("host:") || raw.starts_with("node:") {
        return None;
    }
    let clean = raw
        .strip_suffix(".mjs")
        .or_else(|| raw.strip_suffix(".js"))
        .unwrap_or(&raw);
    let mut parts: Vec<String> = if clean.starts_with('.') {
        let mut base: Vec<String> = from_ns.split('.').map(str::to_owned).collect();
        base.pop(); // directory containing current module
        base
    } else {
        Vec::new()
    };
    for seg in clean.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => {
                if !other
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    return None;
                }
                parts.push(other.to_owned());
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("."))
    }
}

pub(super) fn prop_name_str(name: &ast::PropName) -> Option<String> {
    match name {
        ast::PropName::Ident(id) => Some(id.sym.to_string()),
        ast::PropName::Str(s) => Some(s.value.to_string_lossy().into_owned()),
        ast::PropName::Num(n) => Some(n.value.to_string()),
        _ => None,
    }
}

pub(super) fn provenance_from_expr(expr: &ast::Expr) -> Vec<super::model::TurnProvenance> {
    let ast::Expr::Array(array) = expr else { return Vec::new() };
    array.elems.iter().flatten().filter_map(|element| {
        let ast::Expr::Object(object) = &*element.expr else { return None };
        let mut fields = BTreeMap::new();
        for prop in &object.props {
            let ast::PropOrSpread::Prop(prop) = prop else { continue };
            let ast::Prop::KeyValue(pair) = &**prop else { continue };
            let Some(key) = prop_name_str(&pair.key) else { continue };
            let value = match &*pair.value {
                ast::Expr::Lit(ast::Lit::Num(number)) => serde_json::Value::from(number.value as i64),
                ast::Expr::Lit(ast::Lit::Null(_)) => serde_json::Value::Null,
                other => expr_to_static_str(other).map(serde_json::Value::String)?,
            };
            fields.insert(key, value);
        }
        Some(super::model::TurnProvenance {
            task_id: fields.get("task_id")?.as_str()?.to_owned(),
            turn: fields.get("turn")?.as_u64()? as usize,
            seq: fields.get("seq").and_then(serde_json::Value::as_i64),
            note: fields.get("note").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned(),
            updated_at: fields.get("updated_at").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned(),
        })
    }).collect()
}

pub(super) fn expr_to_static_str(expr: &ast::Expr) -> Option<String> {
    match expr {
        ast::Expr::Lit(ast::Lit::Str(s)) => {
            let v = s.value.to_string_lossy().trim().to_owned();
            (!v.is_empty()).then_some(v)
        }
        ast::Expr::Tpl(tpl) if tpl.exprs.is_empty() => {
            let v = tpl
                .quasis
                .first()
                .map(|q| q.raw.trim().to_owned())
                .unwrap_or_default();
            (!v.is_empty()).then_some(v)
        }
        _ => None,
    }
}

fn split_anchor_and_symbol(raw: &str) -> (&str, Option<&str>) {
    let s = raw.trim();
    if let Some((head, tail)) = s.rsplit_once('#')
        && !head.is_empty()
        && !tail.is_empty()
        && !tail.starts_with('L')
    {
        return (head, Some(tail));
    }
    (s, None)
}

fn expr_to_anchor_entries(expr: &ast::Expr) -> Vec<(String, Option<String>)> {
    fn from_single(expr: &ast::Expr) -> Option<(String, Option<String>)> {
        if let Some(s) = expr_to_static_str(expr) {
            let (path_part, sym) = split_anchor_and_symbol(&s);
            return Some((path_part.to_owned(), sym.map(str::to_owned)));
        }
        if let ast::Expr::Object(obj) = expr {
            let mut file = None;
            let mut symbol = None;
            for prop in &obj.props {
                if let ast::PropOrSpread::Prop(p) = prop
                    && let ast::Prop::KeyValue(kv) = &**p
                    && let Some(key) = prop_name_str(&kv.key)
                    && let Some(val) = expr_to_static_str(&kv.value)
                {
                    match key.as_str() {
                        "file" | "path" | "file_path" => file = Some(val),
                        "symbol" | "name" | "export" => symbol = Some(val),
                        _ => {}
                    }
                }
            }
            if let Some(f) = file {
                let (path_part, inline_sym) = split_anchor_and_symbol(&f);
                let final_sym = symbol.or_else(|| inline_sym.map(str::to_owned));
                return Some((path_part.to_owned(), final_sym));
            }
        }
        None
    }

    match expr {
        ast::Expr::Array(arr) => arr
            .elems
            .iter()
            .flatten()
            .filter_map(|elem| from_single(&elem.expr))
            .collect(),
        other => from_single(other).into_iter().collect(),
    }
}

fn expr_to_string_list(expr: &ast::Expr) -> Vec<String> {
    fn from_single(expr: &ast::Expr) -> Option<String> {
        if let Some(s) = expr_to_static_str(expr) {
            return Some(s);
        }
        if let ast::Expr::Object(obj) = expr {
            for prop in &obj.props {
                if let ast::PropOrSpread::Prop(p) = prop
                    && let ast::Prop::KeyValue(kv) = &**p
                    && let Some(key) = prop_name_str(&kv.key)
                    && matches!(
                        key.as_str(),
                        "rule" | "invariant" | "text" | "summary" | "message"
                    )
                    && let Some(val) = expr_to_static_str(&kv.value)
                {
                    return Some(val);
                }
            }
        }
        None
    }

    match expr {
        ast::Expr::Array(arr) => arr
            .elems
            .iter()
            .flatten()
            .filter_map(|elem| from_single(&elem.expr))
            .collect(),
        other => from_single(other).into_iter().collect(),
    }
}

fn expr_to_literal_summary(expr: &ast::Expr) -> Option<String> {
    match expr {
        ast::Expr::Lit(ast::Lit::Str(s)) => Some(s.value.to_string_lossy().into_owned()),
        ast::Expr::Lit(ast::Lit::Num(n)) => Some(n.value.to_string()),
        ast::Expr::Lit(ast::Lit::Bool(b)) => Some(b.value.to_string()),
        ast::Expr::Lit(ast::Lit::Null(_)) => Some("null".into()),
        ast::Expr::Tpl(tpl) if tpl.exprs.is_empty() => tpl
            .quasis
            .first()
            .map(|q| q.raw.to_string()),
        _ => None,
    }
}

/// Extract qualified or bare class name from `new Foo()`, `new bp.ns.Foo()`, or `extends Bar`.
fn expr_class_ref(expr: &ast::Expr) -> Option<String> {
    match expr {
        ast::Expr::Ident(id) => Some(id.sym.to_string()),
        ast::Expr::Member(member) => {
            let mut segs = Vec::new();
            let mut cur: &ast::Expr = &member.obj;
            let ast::MemberProp::Ident(prop) = &member.prop else {
                return None;
            };
            segs.push(prop.sym.to_string());
            loop {
                match cur {
                    ast::Expr::Ident(id) => {
                        segs.push(id.sym.to_string());
                        break;
                    }
                    ast::Expr::Member(inner) => {
                        let ast::MemberProp::Ident(p) = &inner.prop else {
                            return None;
                        };
                        segs.push(p.sym.to_string());
                        cur = &inner.obj;
                    }
                    _ => return None,
                }
            }
            segs.reverse();
            let joined = segs.join(".");
            let cleaned = joined
                .strip_prefix("BP.")
                .or_else(|| joined.strip_prefix("bp."))
                .unwrap_or(&joined);
            Some(cleaned.to_owned())
        }
        ast::Expr::Paren(p) => expr_class_ref(&p.expr),
        _ => None,
    }
}

fn leading_comment(comments: &SingleThreadedComments, pos: BytePos) -> String {
    let Some(list) = comments.get_leading(pos) else {
        return String::new();
    };
    for comment in list.iter().rev() {
        let cleaned = comment
            .text
            .lines()
            .map(|line| line.trim().trim_start_matches('*').trim())
            .filter(|line| !line.is_empty() && !line.starts_with('@'))
            .collect::<Vec<_>>()
            .join(" ");
        if !cleaned.is_empty() {
            return cleaned.chars().take(200).collect();
        }
    }
    String::new()
}

fn extract_line_comment(line: &str) -> Option<String> {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut in_tpl = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if (in_single || in_double || in_tpl) && b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if !in_double && !in_tpl && b == b'\'' {
            in_single = !in_single;
        } else if !in_single && !in_tpl && b == b'"' {
            in_double = !in_double;
        } else if !in_single && !in_double && b == b'`' {
            in_tpl = !in_tpl;
        } else if !in_single && !in_double && !in_tpl && i + 1 < bytes.len() {
            if b == b'/' && bytes[i + 1] == b'/' {
                let text = line[i + 2..].trim();
                if !text.is_empty() {
                    return Some(text.chars().take(160).collect());
                }
                return None;
            }
            if b == b'/' && bytes[i + 1] == b'*' {
                let rest = &line[i + 2..];
                let body = rest.split("*/").next().unwrap_or(rest).trim().trim_matches('*').trim();
                if !body.is_empty() {
                    return Some(body.chars().take(160).collect());
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

fn call_comment(
    lines: &[&str],
    map: &SourceMap,
    comments: &SingleThreadedComments,
    span: swc_common::Span,
) -> String {
    let hi_line = map.lookup_char_pos(span.hi).line;
    if hi_line >= 1
        && let Some(line) = lines.get(hi_line - 1)
        && let Some(inline) = extract_line_comment(line)
    {
        return inline;
    }
    let lo_line = map.lookup_char_pos(span.lo).line;
    if lo_line >= 2
        && let Some(prev) = lines.get(lo_line - 2)
    {
        let trimmed = prev.trim();
        if trimmed.starts_with("//") || trimmed.starts_with("/*") {
            if let Some(above) = extract_line_comment(trimmed) {
                return above;
            }
        }
    }
    leading_comment(comments, span.lo)
}

struct MethodBodyVisitor<'a> {
    prop_classes: &'a BTreeMap<String, String>,
    local_vars: BTreeMap<String, String>,
    calls: Vec<ParsedJsCall>,
    anchors: BTreeSet<String>,
    lines: &'a [&'a str],
    map: &'a SourceMap,
    comments: &'a SingleThreadedComments,
}

impl<'a> MethodBodyVisitor<'a> {
    fn record_call(&mut self, mut call: ParsedJsCall, span: swc_common::Span) {
        if let Some(existing) = self.calls.iter_mut().find(|c| {
            c.via_prop == call.via_prop
                && c.target_class == call.target_class
                && c.target_method == call.target_method
        }) {
            if existing.comment.is_empty() {
                existing.comment = call_comment(self.lines, self.map, self.comments, span);
            }
            return;
        }
        call.order = self.calls.len() + 1;
        call.comment = call_comment(self.lines, self.map, self.comments, span);
        self.calls.push(call);
    }
}

impl<'a> Visit for MethodBodyVisitor<'a> {
    fn visit_var_declarator(&mut self, decl: &ast::VarDeclarator) {
        if let ast::Pat::Ident(binding) = &decl.name
            && let Some(init) = &decl.init
            && let ast::Expr::New(new_expr) = &**init
            && let Some(cls) = expr_class_ref(&new_expr.callee)
        {
            self.local_vars.insert(binding.id.sym.to_string(), cls);
        }
        decl.visit_children_with(self);
    }

    fn visit_call_expr(&mut self, call: &ast::CallExpr) {
        let call_span = call.span();
        if let ast::Callee::Expr(callee) = &call.callee
            && let ast::Expr::Member(member) = &**callee
            && let ast::MemberProp::Ident(method_ident) = &member.prop
        {
            let method_name = method_ident.sym.to_string();
            match &*member.obj {
                // `this.otherMethod()`
                ast::Expr::This(_) => {
                    self.record_call(
                        ParsedJsCall {
                            via_prop: None,
                            target_class: None,
                            target_method: method_name,
                            order: 0,
                            comment: String::new(),
                        },
                        call_span,
                    );
                }
                // `this.ev.drive()` or `BP.ns.Class.method()`
                ast::Expr::Member(inner) => {
                    if matches!(&*inner.obj, ast::Expr::This(_))
                        && let ast::MemberProp::Ident(prop_ident) = &inner.prop
                    {
                        let prop = prop_ident.sym.to_string();
                        let target_class = self.prop_classes.get(&prop).cloned();
                        self.record_call(
                            ParsedJsCall {
                                via_prop: Some(prop),
                                target_class,
                                target_method: method_name,
                                order: 0,
                                comment: String::new(),
                            },
                            call_span,
                        );
                    } else if let Some(cls) = expr_class_ref(&member.obj)
                        && !matches!(
                            cls.split('.').next().unwrap_or(""),
                            "io" | "git" | "host" | "session" | "blueprint" | "Object" | "Array" | "Math" | "JSON" | "Promise" | "console"
                        )
                    {
                        self.record_call(
                            ParsedJsCall {
                                via_prop: None,
                                target_class: Some(cls),
                                target_method: method_name,
                                order: 0,
                                comment: String::new(),
                            },
                            call_span,
                        );
                    }
                }
                // `new XiaomiSU7().drive()`
                ast::Expr::New(new_expr) => {
                    if let Some(cls) = expr_class_ref(&new_expr.callee) {
                        self.record_call(
                            ParsedJsCall {
                                via_prop: None,
                                target_class: Some(cls),
                                target_method: method_name,
                                order: 0,
                                comment: String::new(),
                            },
                            call_span,
                        );
                    }
                }
                // `localVar.method()` or `io.read('path')`
                ast::Expr::Ident(obj_ident) => {
                    let obj_name = obj_ident.sym.as_str();
                    if obj_name == "io"
                        && matches!(
                            method_name.as_str(),
                            "read" | "read_lines" | "read_chunk" | "stat"
                        )
                    {
                        if let Some(first) = call.args.first() {
                            match &*first.expr {
                                ast::Expr::Lit(ast::Lit::Str(s)) => {
                                    if let Some(clean) =
                                        clean_anchor_ref(&s.value.to_string_lossy())
                                    {
                                        self.anchors.insert(clean);
                                    }
                                }
                                ast::Expr::Object(obj) => {
                                    for prop in &obj.props {
                                        if let ast::PropOrSpread::Prop(p) = prop
                                            && let ast::Prop::KeyValue(kv) = &**p
                                            && prop_name_str(&kv.key).as_deref() == Some("path")
                                            && let ast::Expr::Lit(ast::Lit::Str(s)) = &*kv.value
                                            && let Some(clean) =
                                                clean_anchor_ref(&s.value.to_string_lossy())
                                        {
                                            self.anchors.insert(clean);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    } else if let Some(cls) = self.local_vars.get(obj_name) {
                        self.record_call(
                            ParsedJsCall {
                                via_prop: Some(obj_name.to_owned()),
                                target_class: Some(cls.clone()),
                                target_method: method_name,
                                order: 0,
                                comment: String::new(),
                            },
                            call_span,
                        );
                    }
                }
                _ => {}
            }
        }
        call.visit_children_with(self);
    }
}

fn qualify_symbol(
    raw: &str,
    current_ns: &str,
    imports: &BTreeMap<String, String>,
    local_classes: &BTreeSet<String>,
) -> String {
    if raw.contains('.') {
        if let Some((head, rest)) = raw.split_once('.')
            && let Some(namespace) = imports.get(head)
        {
            return format!("{namespace}.{rest}");
        }
        return raw.to_owned();
    }
    if let Some(full) = imports.get(raw) {
        return full.clone();
    }
    if local_classes.contains(raw) {
        return format!("{current_ns}.{raw}");
    }
    raw.to_owned()
}

/// Validate JS syntax with SWC and extract all classes, imports, properties, methods, and calls.
pub(super) fn parse_js_module(namespace: &str, code: &str) -> Result<ParsedJsModule> {
    let (dot_ns, rel_file) = normalize_namespace(namespace)?;
    ensure!(
        code.len() <= MAX_MODULE_BYTES,
        "blueprint JS module exceeds {} KiB limit",
        MAX_MODULE_BYTES / 1024
    );

    let map: Lrc<SourceMap> = Default::default();
    let comments = SingleThreadedComments::default();
    let file = map.new_source_file(FileName::Custom(rel_file.clone()).into(), code.to_owned());
    let syntax = Syntax::Es(EsSyntax::default());
    let lexer = Lexer::new(
        syntax,
        Default::default(),
        StringInput::from(&*file),
        Some(&comments),
    );
    let mut parser = Parser::new_from(lexer);
    let module = parser.parse_module().map_err(|err| {
        let loc = map.lookup_char_pos(err.span().lo);
        anyhow::anyhow!(
            "JS syntax error in `{rel_file}` at line {}, col {}: {}",
            loc.line,
            loc.col_display + 1,
            err.kind().msg()
        )
    })?;
    if let Some(err) = parser.take_errors().into_iter().next() {
        let loc = map.lookup_char_pos(err.span().lo);
        bail!(
            "JS syntax error in `{rel_file}` at line {}, col {}: {}",
            loc.line,
            loc.col_display + 1,
            err.kind().msg()
        );
    }

    let mut imports = Vec::new();
    let mut import_map = BTreeMap::<String, String>::new();
    let mut local_classes = BTreeSet::<String>::new();
    let mut exported_names = Vec::<String>::new();
    let mut export_aliases = Vec::<(String, String)>::new();
    let mut default_export: Option<String> = None;

    let push_export = |list: &mut Vec<String>, name: String| {
        if !list.contains(&name) {
            list.push(name);
        }
    };

    // First pass: collect imports (named, default, namespace) and exported symbols.
    for item in &module.body {
        match item {
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::Import(import)) => {
                let spec = import.src.value.to_string_lossy();
                if let Some(src_ns) = resolve_import_namespace(&dot_ns, &spec) {
                    for specifier in &import.specifiers {
                        match specifier {
                            ast::ImportSpecifier::Named(named) => {
                                let local = named.local.sym.to_string();
                                let imported = named
                                    .imported
                                    .as_ref()
                                    .map(|n| match n {
                                        ast::ModuleExportName::Ident(id) => id.sym.to_string(),
                                        ast::ModuleExportName::Str(s) => {
                                            s.value.to_string_lossy().into_owned()
                                        }
                                    })
                                    .unwrap_or_else(|| local.clone());
                                import_map.insert(local.clone(), format!("{src_ns}.{imported}"));
                                imports.push(JsImportBinding {
                                    local,
                                    imported,
                                    source_namespace: src_ns.clone(),
                                });
                            }
                            ast::ImportSpecifier::Default(def) => {
                                let local = def.local.sym.to_string();
                                import_map.insert(local.clone(), format!("{src_ns}.default"));
                                imports.push(JsImportBinding {
                                    local,
                                    imported: "default".into(),
                                    source_namespace: src_ns.clone(),
                                });
                            }
                            ast::ImportSpecifier::Namespace(ns_spec) => {
                                let local = ns_spec.local.sym.to_string();
                                import_map.insert(local.clone(), src_ns.clone());
                                imports.push(JsImportBinding {
                                    local,
                                    imported: "*".into(),
                                    source_namespace: src_ns.clone(),
                                });
                            }
                        }
                    }
                }
            }
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDecl(export)) => {
                match &export.decl {
                    ast::Decl::Class(cls) => {
                        let name = cls.ident.sym.to_string();
                        local_classes.insert(name.clone());
                        push_export(&mut exported_names, name);
                    }
                    ast::Decl::Fn(f) => push_export(&mut exported_names, f.ident.sym.to_string()),
                    ast::Decl::Var(v) => {
                        for decl in &v.decls {
                            if let ast::Pat::Ident(id) = &decl.name {
                                push_export(&mut exported_names, id.id.sym.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDefaultDecl(export)) => {
                match &export.decl {
                    ast::DefaultDecl::Class(cls_expr) => {
                        if let Some(ident) = &cls_expr.ident {
                            let name = ident.sym.to_string();
                            local_classes.insert(name.clone());
                            push_export(&mut exported_names, name.clone());
                            default_export = Some(name);
                        } else {
                            default_export = Some("__bp_default".into());
                        }
                    }
                    ast::DefaultDecl::Fn(fn_expr) => {
                        if let Some(ident) = &fn_expr.ident {
                            let name = ident.sym.to_string();
                            push_export(&mut exported_names, name.clone());
                            default_export = Some(name);
                        } else {
                            default_export = Some("__bp_default".into());
                        }
                    }
                    _ => {
                        default_export = Some("__bp_default".into());
                    }
                }
            }
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDefaultExpr(_)) => {
                default_export = Some("__bp_default".into());
            }
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportNamed(named)) => {
                if named.src.is_none() {
                    for spec in &named.specifiers {
                        if let ast::ExportSpecifier::Named(n) = spec {
                            let orig = match &n.orig {
                                ast::ModuleExportName::Ident(id) => id.sym.to_string(),
                                ast::ModuleExportName::Str(s) => s.value.to_string_lossy().into_owned(),
                            };
                            let exported = n
                                .exported
                                .as_ref()
                                .map(|e| match e {
                                    ast::ModuleExportName::Ident(id) => id.sym.to_string(),
                                    ast::ModuleExportName::Str(s) => s.value.to_string_lossy().into_owned(),
                                })
                                .unwrap_or_else(|| orig.clone());
                            if exported == "default" {
                                default_export = Some(orig);
                            } else if exported == orig {
                                push_export(&mut exported_names, orig);
                            } else {
                                export_aliases.push((orig, exported));
                            }
                        }
                    }
                }
            }
            ast::ModuleItem::Stmt(ast::Stmt::Decl(ast::Decl::Class(cls))) => {
                let name = cls.ident.sym.to_string();
                local_classes.insert(name.clone());
                push_export(&mut exported_names, name);
            }
            _ => {}
        }
    }

    let source_lines: Vec<&str> = code.lines().collect();

    // Second pass: inspect every top-level class declaration (including `export default class Foo`).
    let mut classes = Vec::new();
    for item in &module.body {
        let (decl_span, name, cls_ref): (swc_common::Span, String, &ast::Class) = match item {
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDecl(exp)) => match &exp.decl {
                ast::Decl::Class(cls) => (exp.span, cls.ident.sym.to_string(), &cls.class),
                _ => continue,
            },
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDefaultDecl(exp)) => {
                match &exp.decl {
                    ast::DefaultDecl::Class(cls_expr) => {
                        let name = cls_expr
                            .ident
                            .as_ref()
                            .map(|id| id.sym.to_string())
                            .unwrap_or_else(|| "DefaultExport".to_owned());
                        (exp.span, name, &cls_expr.class)
                    }
                    _ => continue,
                }
            }
            ast::ModuleItem::Stmt(ast::Stmt::Decl(ast::Decl::Class(cls))) => {
                (cls.span(), cls.ident.sym.to_string(), &cls.class)
            }
            _ => continue,
        };
        let line_start = map.lookup_char_pos(decl_span.lo).line;
        let line_end = map.lookup_char_pos(decl_span.hi).line;
        let summary = cls_ref.body.iter().rev().find_map(|member| {
            let ast::ClassMember::ClassProp(prop) = member else { return None };
            if !prop.is_static || prop_name_str(&prop.key).as_deref() != Some("summary") {
                return None;
            }
            prop.value.as_deref().and_then(super::ast_patch::literal_string)
        }).unwrap_or_else(|| leading_comment(&comments, decl_span.lo));
        let extends = cls_ref
            .super_class
            .as_deref()
            .and_then(expr_class_ref)
            .map(|raw| qualify_symbol(&raw, &dot_ns, &import_map, &local_classes));

        let mut anchors = BTreeSet::<String>::new();
        let mut rules = Vec::<String>::new();
        let mut provenance = Vec::new();
        let mut entity_kind = None;
        let mut tags = Vec::new();
        let mut domain = dot_ns.split('.').next().unwrap_or("code").to_owned();
        for member in &cls_ref.body {
            if let ast::ClassMember::ClassProp(prop) = member
                && prop.is_static
                && let Some(key) = prop_name_str(&prop.key)
                && let Some(value) = prop.value.as_deref()
            {
                match key.as_str() {
                    "kind" => entity_kind = expr_to_static_str(value),
                    "tags" => tags = expr_to_string_list(value),
                    "domain" => domain = expr_to_static_str(value).unwrap_or(domain),
                    _ => {}
                }
            }
        }
        let mut properties = Vec::<ParsedJsProperty>::new();
        let mut prop_classes = BTreeMap::<String, String>::new();

        // Collect properties first so method body visitors can resolve `this.<prop>.<method>()`.
        for member in &cls_ref.body {
            if let ast::ClassMember::ClassProp(prop) = member
                && let Some(prop_name) = prop_name_str(&prop.key)
            {
                let value_expr = prop.value.as_deref();
                if prop.is_static && matches!(prop_name.as_str(), "anchors" | "anchor_files") {
                    if let Some(expr) = value_expr {
                        for (raw_path, sym) in expr_to_anchor_entries(expr) {
                            if let Some(clean) = clean_anchor_ref(&raw_path) {
                                anchors.insert(clean.clone());
                                let (kind, value) = match sym {
                                    Some(symbol) => (PropertyKind::Symbol, format!("{clean}#{symbol}")),
                                    None => (PropertyKind::File, clean),
                                };
                                properties.push(ParsedJsProperty {
                                    name: prop_name.clone(),
                                    kind,
                                    value,
                                    target_class: None,
                                    is_static: true,
                                });
                            }
                        }
                    }
                    continue;
                }
                if prop.is_static && prop_name == "provenance" {
                    if let Some(expr) = value_expr { provenance = provenance_from_expr(expr); }
                    continue;
                }
                if prop.is_static && matches!(prop_name.as_str(), "rules" | "invariants") {
                    if let Some(expr) = value_expr {
                        for rule in expr_to_string_list(expr) {
                            if !rules.contains(&rule) {
                                rules.push(rule.clone());
                            }
                            properties.push(ParsedJsProperty {
                                name: prop_name.clone(),
                                kind: PropertyKind::Rule,
                                value: rule,
                                target_class: None,
                                is_static: true,
                            });
                        }
                    }
                    continue;
                }

                // Check for composition `ev = new XiaomiSU7()`
                if let Some(ast::Expr::New(new_expr)) = value_expr
                    && let Some(raw_cls) = expr_class_ref(&new_expr.callee)
                {
                    let qualified = qualify_symbol(&raw_cls, &dot_ns, &import_map, &local_classes);
                    prop_classes.insert(prop_name.clone(), qualified.clone());
                    properties.push(ParsedJsProperty {
                        name: prop_name,
                        kind: PropertyKind::ClassRef,
                        value: qualified.clone(),
                        target_class: Some(qualified),
                        is_static: prop.is_static,
                    });
                    continue;
                }

                // Literal config/env/file property
                if let Some(expr) = value_expr
                    && let Some(lit) = expr_to_literal_summary(expr)
                {
                    let lower = prop_name.to_ascii_lowercase();
                    let kind = if lower.contains("file") || lower.contains("path") || lower.contains("asset") {
                        if let Some(clean) = clean_anchor_ref(&lit) {
                            anchors.insert(clean);
                        }
                        PropertyKind::File
                    } else if lower.contains("env") || lower.contains("host") || lower.contains("port") || lower.contains("url") {
                        PropertyKind::Env
                    } else {
                        PropertyKind::Config
                    };
                    properties.push(ParsedJsProperty {
                        name: prop_name,
                        kind,
                        value: lit,
                        target_class: None,
                        is_static: prop.is_static,
                    });
                }
            }
        }

        // Also scan constructor `this.ev = new XiaomiSU7()` assignments for composition!
        for member in &cls_ref.body {
            if let ast::ClassMember::Constructor(ctor) = member
                && let Some(body) = &ctor.body
            {
                for stmt in &body.stmts {
                    if let ast::Stmt::Expr(expr_stmt) = stmt
                        && let ast::Expr::Assign(assign) = &*expr_stmt.expr
                        && let ast::AssignTarget::Simple(ast::SimpleAssignTarget::Member(mem)) =
                            &assign.left
                        && matches!(&*mem.obj, ast::Expr::This(_))
                        && let ast::MemberProp::Ident(prop_id) = &mem.prop
                        && let ast::Expr::New(new_expr) = &*assign.right
                        && let Some(raw_cls) = expr_class_ref(&new_expr.callee)
                    {
                        let prop_name = prop_id.sym.to_string();
                        if !prop_classes.contains_key(&prop_name) {
                            let qualified =
                                qualify_symbol(&raw_cls, &dot_ns, &import_map, &local_classes);
                            prop_classes.insert(prop_name.clone(), qualified.clone());
                            properties.push(ParsedJsProperty {
                                name: prop_name,
                                kind: PropertyKind::ClassRef,
                                value: qualified.clone(),
                                target_class: Some(qualified),
                                is_static: false,
                            });
                        }
                    }
                }
            }
        }

        // Extract class methods and analyze their call chains & file anchors.
        let mut methods = Vec::new();
        for member in &cls_ref.body {
            if let ast::ClassMember::Method(method) = member
                && let Some(m_name) = prop_name_str(&method.key)
            {
                let m_span = method.span();
                let m_start = map.lookup_char_pos(m_span.lo).line;
                let m_end = map.lookup_char_pos(m_span.hi).line;
                let m_summary = leading_comment(&comments, m_span.lo);
                let params = method
                    .function
                    .params
                    .iter()
                    .map(|p| match &p.pat {
                        ast::Pat::Ident(id) => id.id.sym.to_string(),
                        ast::Pat::Assign(a) => match &*a.left {
                            ast::Pat::Ident(id) => format!("{}?", id.id.sym),
                            _ => "arg".into(),
                        },
                        ast::Pat::Rest(r) => match &*r.arg {
                            ast::Pat::Ident(id) => format!("...{}", id.id.sym),
                            _ => "...args".into(),
                        },
                        _ => "arg".into(),
                    })
                    .collect();

                let mut visitor = MethodBodyVisitor {
                    prop_classes: &prop_classes,
                    local_vars: BTreeMap::new(),
                    calls: Vec::new(),
                    anchors: BTreeSet::new(),
                    lines: &source_lines,
                    map: &map,
                    comments: &comments,
                };
                if let Some(body) = &method.function.body {
                    body.visit_with(&mut visitor);
                }
                let mut resolved_calls = Vec::new();
                for mut c in visitor.calls {
                    if let Some(raw_cls) = c.target_class.take() {
                        c.target_class =
                            Some(qualify_symbol(&raw_cls, &dot_ns, &import_map, &local_classes));
                    } else if c.via_prop.is_none() {
                        // `this.otherMethod()` stays in the current class
                        c.target_class = Some(format!("{dot_ns}.{name}"));
                    }
                    resolved_calls.push(c);
                }
                for a in &visitor.anchors {
                    anchors.insert(a.clone());
                }
                methods.push(ParsedJsMethod {
                    name: m_name,
                    params,
                    is_async: method.function.is_async,
                    is_static: method.is_static,
                    summary: m_summary,
                    line_start: m_start,
                    line_end: m_end,
                    calls: resolved_calls,
                    anchor_files: visitor.anchors.into_iter().collect(),
                });
            }
        }

        classes.push(ParsedJsClass {
            id: format!("js:{dot_ns}.{name}"),
            namespace: dot_ns.clone(),
            name,
            extends,
            summary,
            line_start,
            line_end,
            anchors: anchors.into_iter().collect(),
            rules,
            provenance,
            entity_kind,
            tags,
            domain,
            properties,
            methods,
        });
    }

    Ok(ParsedJsModule {
        namespace: dot_ns,
        rel_file,
        code: code.to_owned(),
        imports,
        classes,
        exported_names,
        export_aliases,
        default_export,
    })
}

/// Lower ES module syntax for execution inside an IIFE and collect all static imports,
/// including side-effect imports (which do not appear in `ParsedJsModule::imports`).
fn lower_module(module: &ParsedJsModule) -> Result<(String, BTreeSet<String>)> {
    let source = &module.code;
    let map: Lrc<SourceMap> = Default::default();
    let file = map.new_source_file(
        FileName::Custom("blueprint-bundle.js".into()).into(),
        source.clone(),
    );
    let lexer = Lexer::new(
        Syntax::Es(EsSyntax::default()),
        Default::default(),
        StringInput::from(&*file),
        None,
    );
    let mut parser = Parser::new_from(lexer);
    let ast = parser
        .parse_module()
        .map_err(|e| anyhow::anyhow!("module parse failed: {}", e.kind().msg()))?;
    if let Some(err) = parser.take_errors().into_iter().next() {
        bail!("module parse failed: {}", err.kind().msg());
    }

    let offset = |pos: BytePos| (pos - file.start_pos).0 as usize;
    let mut edits: Vec<(usize, usize, &'static str)> = Vec::new();
    let mut dependencies = BTreeSet::new();
    for item in &ast.body {
        let ast::ModuleItem::ModuleDecl(decl) = item else {
            continue;
        };
        match decl {
            ast::ModuleDecl::Import(imp) => {
                let spec = imp.src.value.to_string_lossy();
                let dep = resolve_import_namespace(&module.namespace, &spec)
                    .ok_or_else(|| anyhow::anyhow!("unsupported import specifier {spec:?}"))?;
                dependencies.insert(dep);
                edits.push((offset(imp.span.lo), offset(imp.span.hi), ""));
            }
            ast::ModuleDecl::ExportDecl(exp) => {
                edits.push((offset(exp.span.lo), offset(exp.decl.span().lo), ""));
            }
            ast::ModuleDecl::ExportDefaultDecl(exp) => {
                let is_named = match &exp.decl {
                    ast::DefaultDecl::Class(c) => c.ident.is_some(),
                    ast::DefaultDecl::Fn(f) => f.ident.is_some(),
                    _ => false,
                };
                let prefix = if is_named { "" } else { "const __bp_default = " };
                edits.push((offset(exp.span.lo), offset(exp.decl.span().lo), prefix));
                if !is_named {
                    let end = offset(exp.span.hi);
                    edits.push((end, end, ";"));
                }
            }
            ast::ModuleDecl::ExportDefaultExpr(exp) => {
                edits.push((offset(exp.span.lo), offset(exp.expr.span().lo), "const __bp_default = "));
            }
            ast::ModuleDecl::ExportNamed(exp) if exp.src.is_none() => {
                edits.push((offset(exp.span.lo), offset(exp.span.hi), ""));
            }
            _ => bail!("unsupported module declaration (including re-exports)"),
        }
    }

    edits.sort_by_key(|&(start, end, _)| std::cmp::Reverse((start, end)));
    let mut out = source.clone();
    for (start, end, prefix) in edits {
        let old = out.get(start..end).context("invalid module rewrite span")?;
        let replacement = if prefix.is_empty() {
            old.chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect()
        } else {
            let newlines: String = old.chars().filter(|&c| c == '\n').collect();
            format!("{newlines}{prefix}")
        };
        out.replace_range(start..end, &replacement);
    }
    Ok((out, dependencies))
}

fn has_named_export(module: &ParsedJsModule, name: &str) -> bool {
    module.exported_names.iter().any(|export| export == name)
        || module.export_aliases.iter().any(|(_, export)| export == name)
}

fn json_string(value: &str) -> String {
    // String serialization cannot fail when the output is an in-memory string.
    serde_json::to_string(value).expect("serialize JS string")
}

fn module_script(
    module: &ParsedJsModule,
    stripped: &str,
    by_ns: &BTreeMap<&str, &ParsedJsModule>,
) -> String {
    let mut js = format!(
        "\n// --- blueprint module: {} ---\n(() => {{\nObject.assign(__qa_blueprint_namespace({}), ((",
        module.namespace,
        json_string(&module.namespace),
    );
    let mut args = Vec::new();
    for imp in &module.imports {
        if !args.is_empty() {
            js.push_str(", ");
        }
        js.push_str(&imp.local);
        let ns = format!("__qa_blueprint_namespace({})", json_string(&imp.source_namespace));
        let provider = by_ns[imp.source_namespace.as_str()];
        args.push(match imp.imported.as_str() {
            "*" => ns,
            // Preserve Blueprint's legacy default-as-local-name fallback when there is
            // no declared default. A declared default may legitimately be undefined.
            "default" if provider.default_export.is_none() => {
                format!("{ns}[{}]", json_string(&imp.local))
            }
            name => format!("{ns}[{}]", json_string(name)),
        });
    }
    js.push_str(") => {\n");
    js.push_str(stripped);
    js.push_str("\n;\nreturn {\n");
    for (local, exported) in module.exported_names.iter().map(|name| (name, name))
        .chain(module.export_aliases.iter().map(|(local, exported)| (local, exported)))
    {
        js.push_str(&format!("  [{}]: {local},\n", json_string(exported)));
    }
    if let Some(local) = &module.default_export {
        js.push_str(&format!("  [\"default\"]: {local},\n"));
    }
    js.push_str(&format!("}};\n}})({}));\n}})();\n", args.join(", ")));
    js
}

/// Build an executable string, with segment boundaries and dependencies for isolated VM preload.
#[cfg(test)]
pub(super) fn bundle_modules_for_vm(modules: &[ParsedJsModule]) -> Result<Option<String>> {
    bundle_modules_for_vm_with_diagnostics(modules, Vec::new())
}

pub(super) fn bundle_modules_for_vm_with_diagnostics(
    modules: &[ParsedJsModule],
    mut diagnostics: Vec<String>,
) -> Result<Option<String>> {
    use crate::runtime::agent_program::runtime::blueprint::{ModuleSegment, encode_bundle};

    if modules.is_empty() && diagnostics.is_empty() {
        return Ok(None);
    }
    diagnostics.sort();
    let by_ns: BTreeMap<&str, &ParsedJsModule> = modules
        .iter()
        .map(|m| (m.namespace.as_str(), m))
        .collect();
    let mut lowered = BTreeMap::new();
    for (&ns, module) in &by_ns {
        let result = (|| -> Result<_> {
            let (source, mut dependencies) = lower_module(module)?;
            for class in &module.classes {
                if let Some((dep, _)) = class.extends.as_deref().and_then(|ext| ext.rsplit_once('.'))
                    && dep != ns && by_ns.contains_key(dep)
                {
                    dependencies.insert(dep.to_owned());
                }
            }
            for dep in &dependencies {
                ensure!(by_ns.contains_key(dep.as_str()), "dependency `{dep}` is missing or could not be parsed");
            }
            for import in &module.imports {
                let provider = by_ns[import.source_namespace.as_str()];
                let found = match import.imported.as_str() {
                    "*" => true,
                    "default" => provider.default_export.is_some() || has_named_export(provider, &import.local),
                    name => has_named_export(provider, name),
                };
                ensure!(found, "dependency `{}` has no export `{}`", import.source_namespace, import.imported);
            }
            Ok((source, dependencies))
        })();
        match result {
            Ok(entry) => {
                lowered.insert(ns, entry);
            }
            Err(error) => diagnostics.push(format!("{ns}: {error}")),
        }
    }

    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut indegree: BTreeMap<&str, usize> = BTreeMap::new();
    for (&ns, (_, dependencies)) in &lowered {
        let mut count = 0;
        for dep in dependencies {
            if lowered.contains_key(dep.as_str()) {
                dependents.entry(dep.as_str()).or_default().push(ns);
                count += 1;
            }
        }
        indegree.insert(ns, count);
    }
    let mut ready: VecDeque<_> = indegree
        .iter()
        .filter_map(|(&ns, &n)| (n == 0).then_some(ns))
        .collect();
    let mut emitted = BTreeSet::new();
    let mut segments = Vec::new();
    while let Some(ns) = ready.pop_front() {
        let (source, dependencies) = &lowered[ns];
        // Exclude consumers of statically rejected modules from the legacy full script as well.
        if let Some(dep) = dependencies.iter().find(|dep| !emitted.contains(dep.as_str())) {
            diagnostics.push(format!("{ns}: dependency `{dep}` did not load"));
        } else {
            emitted.insert(ns);
            segments.push(ModuleSegment {
                namespace: ns.to_owned(),
                dependencies: dependencies.iter().cloned().collect(),
                source: module_script(by_ns[ns], source, &by_ns),
            });
        }
        for &child in dependents.get(ns).into_iter().flatten() {
            let count = indegree.get_mut(child).expect("known dependent");
            *count -= 1;
            if *count == 0 {
                ready.push_back(child);
            }
        }
    }
    // The SDK binds imports as values, not ES module live bindings. Do not try to
    // initialize a cycle (or its consumers) in arbitrary order.
    for (ns, n) in indegree {
        if n > 0 {
            diagnostics.push(format!("{ns}: cyclic dependency or depends on a cycle"));
        }
    }
    Ok(Some(encode_bundle(segments, diagnostics)?))
}

#[cfg(test)]
mod vm_preload_tests {
    use super::*;
    use crate::runtime::agent_program::{
        Runtime, State, libraries::builtin, runtime::blueprint::preload,
    };
    use serde_json::json;

    fn modules(fixtures: &[(&str, &str)]) -> Vec<ParsedJsModule> {
        fixtures.iter().map(|(ns, src)| parse_js_module(ns, src).unwrap()).collect()
    }

    #[test]
    fn blueprint_vm_preload_isolates_compilation_throw_wait_and_host_action() {
        let modules = modules(&[
            ("a", "export const marker = { value: 7 };"),
            ("bad.compilation", "export const url = import.meta.url;"),
            ("bad.throw", "BP.a.marker.value = 0; throw new Error('module threw');"),
            ("bad.action", "BP.a.marker.value = 1; io.read({path: 'not-dispatched'});"),
            ("bad.async", "io.promises.read({path: 'not-dispatched'});"),
            ("bad.waiting", "setTimeout(() => {}, 60000);"),
            ("consumer", "import './bad/action.js'; throw new Error('consumer ran');"),
            ("z", r#"
import { marker } from './a.js';
export class Healthy {
    check() { return `${marker.value}:café`; }
    readLater() { return io.read({path: 'only-on-invocation'}); }
}
"#),
        ]);
        let bundle = bundle_modules_for_vm(&modules).unwrap().unwrap();
        let libs = builtin();
        let mut repl = Runtime::new_repl(libs.clone()).unwrap();
        let report = preload(&mut repl, &libs, &bundle);
        assert_eq!(report.loaded, 2, "{:?}", report.diagnostics);
        for (module, text) in [
            ("bad.compilation", "could not compile"),
            ("bad.throw", "module threw"),
            ("bad.action", "host actions"),
            ("bad.async", "host actions"),
            ("bad.waiting", "waiting is not allowed"),
            ("consumer", "dependency `bad.action` did not load"),
        ] {
            assert!(report.diagnostics.iter().any(|d| d.starts_with(module) && d.contains(text)),
                    "missing {module}/{text}: {:?}", report.diagnostics);
        }
        assert!(repl.pending.is_none());
        let value = repl.append_segment(
            "return [new BP.z.Healthy().check(), typeof BP.bad, typeof BP.consumer, globalThis.BP === BP];",
            libs.clone(), false,
        ).unwrap();
        assert!(matches!(value, State::Returned(v) if v == json!(["7:café", "undefined", "undefined", true])));
        let action = repl.append_segment("new BP.z.Healthy().readLater();", libs, false).unwrap();
        assert!(matches!(action, State::Action(_)));
    }

    #[test]
    fn blueprint_vm_preload_handles_static_import_failures_and_cycles_deterministically() {
        let mut modules = modules(&[
            ("good", "export default class Good { value() { return 42; } }"),
            ("also", "import Good from './good.js'; export class Also extends Good {}"),
            ("missing", "import './absent.js'; export const marker = 0;"),
            ("missing_export", "import { nope } from './good.js'; export const marker = 0;"),
            ("cycle_a", "import './cycle_b.js';"),
            ("cycle_b", "import './cycle_a.js';"),
            ("self_cycle", "import './self_cycle.js';"),
            ("blocked", "import './cycle_a.js';"),
            ("blocked_missing", "import './missing.js';"),
        ]);
        let build = |modules: &[ParsedJsModule]| {
            bundle_modules_for_vm_with_diagnostics(modules, vec!["invalid.js: parser error */".into()])
                .unwrap().unwrap()
        };
        let bundle = build(&modules);
        modules.reverse();
        assert_eq!(bundle, build(&modules));
        let libs = builtin();
        let mut repl = Runtime::new_repl(libs.clone()).unwrap();
        let report = preload(&mut repl, &libs, &bundle);
        assert_eq!(report.loaded, 2, "{:?}", report.diagnostics);
        assert_eq!(report.diagnostics.len(), 8, "{:?}", report.diagnostics);
        assert!(report.diagnostics.iter().any(|d| d == "invalid.js: parser error */"));
        assert!(report.diagnostics.iter().any(|d| d.starts_with("missing_export:") && d.contains("no export")));
        assert!(report.diagnostics.iter().any(|d| d.starts_with("blocked:") && d.contains("cycle")));

        // The original full-string API remains executable for compatible modules.
        let mut full_script = Runtime::new_repl(libs.clone()).unwrap();
        assert!(matches!(full_script.append_segment(&bundle, libs.clone(), false).unwrap(), State::Returned(_)));
        let state = full_script.append_segment("return new BP.also.Also().value();", libs, false).unwrap();
        assert!(matches!(state, State::Returned(v) if v == json!(42)));
    }
}
