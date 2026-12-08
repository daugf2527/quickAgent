//! Byte-span edits for top-level Blueprint classes.
mod method;
mod relation;

use super::{js_modules, store::Store};
use anyhow::{Context, Result, bail, ensure};
pub(super) use method::MethodPatch;
pub(super) use relation::RelationPatch;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ops::Range;
use swc_common::{
    BytePos, FileName, SourceMap, Span, Spanned, comments::SingleThreadedComments, sync::Lrc,
};
use swc_ecma_ast as ast;
use swc_ecma_parser::{EsSyntax, Parser, StringInput, Syntax, lexer::Lexer};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MetadataPatch {
    namespace: String,
    class_name: String,
    expected_code_hash: String,
    #[serde(default)]
    add_anchors: Vec<String>,
    #[serde(default)]
    remove_anchors: Vec<String>,
    #[serde(default)]
    add_rules: Vec<String>,
    #[serde(default)]
    remove_rules: Vec<String>,
    summary: Option<String>,
    #[serde(default)]
    add_provenance: Option<super::model::TurnProvenance>,
    #[serde(default)]
    add_tags: Vec<String>,
    #[serde(default)]
    remove_tags: Vec<String>,
    #[serde(default)]
    entity_kind: Option<String>,
    #[serde(default)]
    domain: Option<String>,
}

#[derive(Serialize)]
pub(super) struct PatchResult {
    namespace: String,
    class_name: String,
    code_hash: String,
    changed: bool,
}

pub(super) fn code_hash(code: &str) -> String {
    format!("{:x}", Sha256::digest(code.as_bytes()))
}

pub(super) fn module_value(parsed: js_modules::ParsedJsModule) -> Result<serde_json::Value> {
    let hash = code_hash(&parsed.code);
    let mut value = serde_json::to_value(parsed)?;
    value["code_hash"] = hash.into();
    Ok(value)
}

impl Store {
    pub(super) fn patch_class_metadata(&self, patch: MetadataPatch) -> Result<PatchResult> {
        self.edit_class_source(
            &patch.namespace,
            &patch.class_name,
            &patch.expected_code_hash,
            |source, _, _, class, _| metadata_edits(source, class, &patch),
        )
    }

    fn edit_class_source(
        &self,
        namespace: &str,
        class_name: &str,
        expected_hash: &str,
        edit: impl FnOnce(
            &Source<'_>,
            &ast::Module,
            &ast::Ident,
            &ast::Class,
            &str,
        ) -> Result<Vec<Edit>>,
    ) -> Result<PatchResult> {
        let _lock = self.write_lock();
        let file = self
            .read_js_module_unlocked(namespace)?
            .context("blueprint module not found")?;
        let old_hash = code_hash(&file.code);
        ensure!(
            old_hash == expected_hash,
            "blueprint module changed; read it again before patching"
        );
        let (source, module) = parse_source(&file.code)?;
        let (ident, class) = find_class(&module, class_name)?;
        let code = apply_edits(
            &file.code,
            edit(&source, &module, ident, class, &file.namespace)?,
        )?;
        let changed = code != file.code;
        if changed {
            self.replace_existing_js_module_unlocked(&file.namespace, &code, &old_hash)?;
        }
        Ok(PatchResult {
            namespace: file.namespace,
            class_name: class_name.to_owned(),
            code_hash: if changed { code_hash(&code) } else { old_hash },
            changed,
        })
    }
}

struct Source<'a> {
    code: &'a str,
    start: BytePos,
    comments: SingleThreadedComments,
    offset: usize,
}

type Edit = (Range<usize>, String);

impl Source<'_> {
    fn bounds(&self, span: Span) -> Result<Range<usize>> {
        let lo = span
            .lo
            .0
            .checked_sub(self.start.0)
            .context("invalid span start")? as usize;
        let hi = span
            .hi
            .0
            .checked_sub(self.start.0)
            .context("invalid span end")? as usize;
        let (lo, hi) = (lo + self.offset, hi + self.offset);
        self.code.get(lo..hi).context("invalid source span")?;
        Ok(lo..hi)
    }

    fn eol(&self) -> &'static str {
        if self.code.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    fn line_start(&self, at: usize) -> usize {
        self.code[..at]
            .rfind(['\n', '\r', '\u{2028}', '\u{2029}'])
            .map_or(0, |index| {
                index + self.code[index..].chars().next().unwrap().len_utf8()
            })
    }

    fn line_indent(&self, at: usize) -> &str {
        let start = self.line_start(at);
        let text = &self.code[start..at];
        &text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
    }

    fn member_indent(&self, class: &ast::Class) -> Result<String> {
        let outer = self.line_indent(self.bounds(class.span)?.start);
        for member in &class.body {
            let at = self.bounds(member.span())?.start;
            let indent = self.line_indent(at);
            if indent.len() > outer.len() && self.line_start(at) + indent.len() == at {
                return Ok(indent.to_owned());
            }
        }
        let step = if outer.ends_with('\t') { "\t" } else { "  " };
        Ok(format!("{outer}{step}"))
    }

    fn insert_members(&self, class: &ast::Class, members: &[String]) -> Result<Edit> {
        let close = self.bounds(class.span)?.end - 1;
        ensure!(
            self.code.as_bytes().get(close) == Some(&b'}'),
            "invalid class closing span"
        );
        let indent = self.member_indent(class)?;
        let eol = self.eol();
        let close_line = self.line_start(close);
        let (at, prefix, suffix) = if self.code[close_line..close]
            .trim_matches([' ', '\t'])
            .is_empty()
        {
            (close_line, "", "")
        } else {
            (close, eol, self.line_indent(self.bounds(class.span)?.start))
        };
        let members = members.join(&format!("{eol}{indent}"));
        Ok((at..at, format!("{prefix}{indent}{members}{eol}{suffix}")))
    }

    // Between AST elements the only tokens allowed are trivia and a comma.
    fn comma(&self, gap: Range<usize>) -> Result<Option<usize>> {
        let mut rest = self
            .code
            .get(gap.clone())
            .context("invalid array element gap")?;
        let mut comma = None;
        while !rest.is_empty() {
            if let Some(comment) = rest.strip_prefix("/*") {
                rest = comment
                    .split_once("*/")
                    .context("unclosed comment in metadata array")?
                    .1;
            } else if let Some(comment) = rest.strip_prefix("//") {
                let end = comment
                    .find(['\r', '\n', '\u{2028}', '\u{2029}'])
                    .unwrap_or(comment.len());
                rest = &comment[end..];
            } else {
                let ch = rest.chars().next().unwrap();
                if ch == ',' && comma.is_none() {
                    comma = Some(gap.end - rest.len());
                } else {
                    ensure!(
                        ch.is_whitespace() || ch == '\u{feff}',
                        "unsupported array separator"
                    );
                }
                rest = &rest[ch.len_utf8()..];
            }
        }
        Ok(comma)
    }
}

fn class_decl(item: &ast::ModuleItem) -> Option<(&ast::Ident, &ast::Class)> {
    use ast::{Decl, DefaultDecl, ModuleDecl, ModuleItem, Stmt};
    match item {
        ModuleItem::Stmt(Stmt::Decl(Decl::Class(decl)))
        | ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(ast::ExportDecl {
            decl: Decl::Class(decl),
            ..
        })) => Some((&decl.ident, &decl.class)),
        ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultDecl(decl)) => match &decl.decl {
            DefaultDecl::Class(class) => Some((class.ident.as_ref()?, &class.class)),
            _ => None,
        },
        _ => None,
    }
}

fn field<'a>(class: &'a ast::Class, keys: &[&str]) -> Result<Option<&'a ast::ClassProp>> {
    let mut field = None;
    for member in &class.body {
        let (key, prop) = match member {
            ast::ClassMember::ClassProp(prop) if prop.is_static => (&prop.key, Some(prop)),
            ast::ClassMember::Method(method) if method.is_static => (&method.key, None),
            _ => continue,
        };
        let name = match key {
            ast::PropName::Computed(key) => js_modules::expr_to_static_str(&key.expr),
            _ => js_modules::prop_name_str(key),
        };
        if name.as_deref().is_some_and(|name| keys.contains(&name)) {
            ensure!(
                !matches!(key, ast::PropName::Computed(_)),
                "computed metadata fields cannot be patched"
            );
            ensure!(field.is_none(), "ambiguous metadata field `{}`", keys[0]);
            field = Some(prop.context("metadata member is not a field")?);
        }
    }
    Ok(field)
}

pub(super) fn literal_string(expr: &ast::Expr) -> Option<String> {
    match expr {
        ast::Expr::Lit(ast::Lit::Str(value)) => Some(value.value.as_str()?.to_owned()),
        ast::Expr::Tpl(tpl) if tpl.exprs.is_empty() => {
            Some(tpl.quasis.first()?.cooked.as_ref()?.as_str()?.to_owned())
        }
        _ => None,
    }
}

fn array_edits(
    source: &Source<'_>,
    class: &ast::Class,
    keys: &[&str],
    add: &[String],
    remove: &[String],
    edits: &mut Vec<Edit>,
    insert: &mut Vec<String>,
) -> Result<()> {
    if add.is_empty() && remove.is_empty() {
        return Ok(());
    }
    let quoted = |values: &[String]| -> Result<String> {
        values
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<_>, _>>()
            .map(|values| values.join(", "))
            .map_err(Into::into)
    };
    let canonical = |value: &str| {
        if keys[0] == "anchors" {
            super::model::clean_anchor_ref(value)
        } else {
            Some(value.to_owned())
        }
    };
    let mut additions = Vec::new();
    for raw in add {
        let value = canonical(raw).context("invalid workspace-relative anchor path")?;
        ensure!(!value.trim().is_empty(), "empty metadata value");
        if !additions.contains(&value) {
            additions.push(value);
        }
    }
    let Some(prop) = field(class, keys)? else {
        if !additions.is_empty() {
            insert.push(format!("static {} = [{}];", keys[0], quoted(&additions)?));
        }
        return Ok(());
    };
    let Some(ast::Expr::Array(array)) = prop.value.as_deref() else {
        bail!("metadata field `{}` must be a literal array", keys[0]);
    };
    let bounds = source.bounds(array.span)?;
    let mut elements = Vec::new();
    for element in &array.elems {
        let element = element
            .as_ref()
            .filter(|element| element.spread.is_none())
            .context("metadata patch does not support holes or spread elements")?;
        let raw = literal_string(&element.expr)
            .context("metadata array contains a non-string literal")?;
        let key = canonical(&raw);
        let kept = key.as_ref().is_some_and(|key| additions.contains(key))
            || !remove.iter().any(|candidate| {
                candidate == &raw || (key.is_some() && canonical(candidate) == key)
            });
        elements.push((source.bounds(element.expr.span())?, key, kept));
    }
    let last_kept = elements.iter().rposition(|(_, _, kept)| *kept);
    let mut previous_comma = None;
    for (i, (span, key, kept)) in elements.iter().enumerate() {
        let next = elements
            .get(i + 1)
            .map_or(bounds.end - 1, |(span, _, _)| span.start);
        let comma = source.comma(span.end..next)?;
        if !kept {
            let start = previous_comma
                .filter(|at| {
                    source.code[at + 1..span.start]
                        .trim_matches([' ', '\t'])
                        .is_empty()
                })
                .map_or(span.start, |at| at + 1);
            edits.push((start..span.end, String::new()));
        } else if let Some(key) = key {
            additions.retain(|candidate| candidate != key);
        }
        // A removed tail has no following survivor to separate from the last kept element.
        if let Some(at) = comma
            && (!kept || (last_kept == Some(i) && i + 1 < elements.len()))
        {
            edits.push((at..at + 1, String::new()));
        }
        previous_comma = comma;
    }
    if !additions.is_empty() {
        let at = last_kept.map_or(bounds.start + 1, |i| elements[i].0.end);
        let prefix = if last_kept.is_some() { ", " } else { "" };
        edits.push((at..at, format!("{prefix}{}", quoted(&additions)?)));
    }
    Ok(())
}

fn parse_source(code: &str) -> Result<(Source<'_>, ast::Module)> {
    let map: Lrc<SourceMap> = Default::default();
    let file = map.new_source_file(
        FileName::Custom("blueprint-metadata.js".into()).into(),
        code.to_owned(),
    );
    let source = Source {
        code,
        start: file.start_pos,
        comments: SingleThreadedComments::default(),
        offset: if code.starts_with('\u{feff}') && !file.src.starts_with('\u{feff}') {
            3
        } else {
            0
        },
    };
    let lexer = Lexer::new(
        Syntax::Es(EsSyntax::default()),
        Default::default(),
        StringInput::from(&*file),
        Some(&source.comments),
    );
    let mut parser = Parser::new_from(lexer);
    let module = parser
        .parse_module()
        .map_err(|err| anyhow::anyhow!("JS syntax error: {}", err.kind().msg()))?;
    if let Some(err) = parser.take_errors().into_iter().next() {
        bail!("JS syntax error: {}", err.kind().msg());
    }
    Ok((source, module))
}

fn find_class<'a>(module: &'a ast::Module, name: &str) -> Result<(&'a ast::Ident, &'a ast::Class)> {
    let mut matches = module
        .body
        .iter()
        .filter_map(class_decl)
        .filter(|(id, _)| id.sym == name);
    let target = matches
        .next()
        .context("top-level blueprint class not found")?;
    ensure!(matches.next().is_none(), "ambiguous blueprint class");
    Ok(target)
}

fn metadata_edits(
    source: &Source<'_>,
    class: &ast::Class,
    patch: &MetadataPatch,
) -> Result<Vec<Edit>> {
    let mut edits = Vec::new();
    let mut insert = Vec::new();
    array_edits(source, class, &["tags"], &patch.add_tags, &patch.remove_tags, &mut edits, &mut insert)?;
    if let Some(kind) = &patch.entity_kind {
        let encoded = serde_json::to_string(kind)?;
        if let Some(prop) = field(class, &["kind"])? {
            let value = prop.value.as_deref().context("kind field has no value")?;
            if let Some(old) = literal_string(value) {
                if old != *kind { edits.push((source.bounds(value.span())?, encoded)); }
            } else { bail!("kind field must be a string literal"); }
        } else { insert.push(format!("static kind = {encoded};")); }
    }
    if let Some(domain) = &patch.domain {
        let encoded = serde_json::to_string(domain)?;
        if let Some(prop) = field(class, &["domain"])? {
            let value = prop.value.as_deref().context("domain field has no value")?;
            if let Some(old) = literal_string(value) {
                if old != *domain { edits.push((source.bounds(value.span())?, encoded)); }
            } else { bail!("domain field must be a string literal"); }
        } else { insert.push(format!("static domain = {encoded};")); }
    }
    array_edits(
        source,
        class,
        &["anchors", "anchor_files"],
        &patch.add_anchors,
        &patch.remove_anchors,
        &mut edits,
        &mut insert,
    )?;
    array_edits(
        source,
        class,
        &["rules", "invariants"],
        &patch.add_rules,
        &patch.remove_rules,
        &mut edits,
        &mut insert,
    )?;
    if let Some(summary) = &patch.summary {
        let encoded = serde_json::to_string(summary)?;
        if let Some(prop) = field(class, &["summary"])? {
            let value = prop
                .value
                .as_deref()
                .context("summary field has no value")?;
            let old = literal_string(value).context("summary field must be a string literal")?;
            if &old != summary {
                edits.push((source.bounds(value.span())?, encoded));
            }
        } else {
            insert.push(format!("static summary = {encoded};"));
        }
    }
    if let Some(provenance) = &patch.add_provenance {
        let mut entries = field(class, &["provenance"])?
            .and_then(|prop| prop.value.as_deref())
            .map(js_modules::provenance_from_expr)
            .unwrap_or_default();
        super::model::TurnProvenance::merge_recent(&mut entries, provenance.clone());
        let encoded = serde_json::to_string(&entries)?;
        if let Some(prop) = field(class, &["provenance"])? {
            let value = prop.value.as_deref().context("provenance field has no value")?;
            let bounds = source.bounds(value.span())?;
            let current = source.code.get(bounds.clone()).context("invalid provenance span")?;
            if current != encoded { edits.push((bounds, encoded)); }
        } else {
            insert.push(format!("static provenance = {encoded};"));
        }
    }
    if !insert.is_empty() {
        edits.push(source.insert_members(class, &insert)?);
    }
    Ok(edits)
}

fn apply_edits(code: &str, mut edits: Vec<Edit>) -> Result<String> {
    // Apply back-to-front so earlier byte offsets remain valid.
    edits.sort_by_key(|(range, _)| std::cmp::Reverse((range.start, range.end)));
    let mut result = code.to_owned();
    let mut boundary = code.len();
    for (range, replacement) in edits {
        ensure!(
            range.end <= boundary && code.get(range.clone()).is_some(),
            "invalid or overlapping blueprint edits"
        );
        boundary = range.start;
        result.replace_range(range, &replacement);
    }
    Ok(result)
}
