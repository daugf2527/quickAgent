//! Byte-span edits for a single ordinary public Blueprint class method.

use super::{
    Edit, PatchResult, Source, Store, apply_edits, ast, find_class, literal_string, parse_source,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::ops::Range;
use swc_common::{Spanned, comments::CommentKind};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server::builtin_plugins::blueprint) struct MethodPatch {
    namespace: String,
    class_name: String,
    expected_code_hash: String,
    method_name: String,
    body: String,
    #[serde(default)]
    params: Vec<String>,
    #[serde(default)]
    is_static: bool,
    #[serde(default)]
    is_async: bool,
    summary: Option<String>,
}

impl Store {
    pub(in crate::server::builtin_plugins::blueprint) fn upsert_class_method(
        &self,
        patch: MethodPatch,
    ) -> Result<PatchResult> {
        self.edit_class_source(
            &patch.namespace,
            &patch.class_name,
            &patch.expected_code_hash,
            |source, _, _, class, _| method_edits(source, class, &patch),
        )
    }
}

fn property_name(key: &ast::PropName) -> Option<String> {
    match key {
        ast::PropName::Str(value) => value.value.as_str().map(str::to_owned),
        ast::PropName::BigInt(value) => Some(value.value.to_string()),
        ast::PropName::Num(value) => numeric_name(value),
        key => super::js_modules::prop_name_str(key),
    }
}

fn numeric_name(value: &ast::Number) -> Option<String> {
    let n = value.value;
    if n == 0.0 {
        Some("0".to_owned())
    } else if n.is_infinite() || (n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0) {
        Some(value.to_string())
    } else {
        // Rust and JS can stringify other numbers differently. Do not guess a property key.
        None
    }
}

fn computed_name(expr: &ast::Expr) -> Option<String> {
    match expr {
        ast::Expr::Paren(paren) => computed_name(&paren.expr),
        ast::Expr::Lit(ast::Lit::Bool(value)) => Some(value.value.to_string()),
        ast::Expr::Lit(ast::Lit::Null(_)) => Some("null".to_owned()),
        ast::Expr::Lit(ast::Lit::BigInt(value)) => Some(value.value.to_string()),
        ast::Expr::Lit(ast::Lit::Num(value)) => numeric_name(value),
        // Use the cooked value without trimming it: spaces are significant in property keys.
        _ => literal_string(expr),
    }
}

fn existing_method<'a>(
    class: &'a ast::Class,
    patch: &MethodPatch,
) -> Result<Option<&'a ast::ClassMethod>> {
    let name = patch.method_name.as_str();
    let mut found = None;
    for member in &class.body {
        let (key, method) = match member {
            ast::ClassMember::Method(method) => (&method.key, Some(method)),
            ast::ClassMember::ClassProp(prop) => (&prop.key, None),
            ast::ClassMember::AutoAccessor(accessor) => {
                let ast::Key::Public(key) = &accessor.key else {
                    continue;
                };
                (key, None)
            }
            ast::ClassMember::Constructor(_) if !patch.is_static && name == "constructor" => {
                bail!("constructors cannot be patched");
            }
            _ => continue,
        };
        if let ast::PropName::Computed(key) = key {
            let computed = computed_name(&key.expr)
                .context("dynamic computed class member may conflict with the method")?;
            ensure!(
                computed != name,
                "computed class member `{name}` cannot be patched"
            );
            continue;
        }
        let resolved = property_name(key);
        if let ast::PropName::Num(_) = key {
            ensure!(
                resolved.is_some()
                    || !name.starts_with(|ch: char| ch.is_ascii_digit() || ch == '-'),
                "numeric class member may conflict with the method"
            );
        }
        if resolved.as_deref() != Some(name) {
            continue;
        }
        ensure!(found.is_none(), "ambiguous class method `{name}`");
        let method =
            method.context("matching class member is a field or accessor, not a method")?;
        ensure!(
            method.is_static == patch.is_static,
            "method `{name}` conflicts with opposite static/instance kind"
        );
        ensure!(
            method.kind == ast::MethodKind::Method && !method.function.is_generator,
            "accessors and generator methods cannot be patched"
        );
        found = Some(method);
    }
    Ok(found)
}

fn line_break(ch: char) -> bool {
    matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}')
}

fn js_space(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\u{000b}' | '\u{000c}' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    ) || line_break(ch)
}

fn horizontal_space(ch: char) -> bool {
    js_space(ch) && !line_break(ch)
}

fn line_start(source: &Source<'_>, at: usize) -> usize {
    let start = source.line_start(at);
    // Also recognize JS line terminators other than LF and CRLF.
    source.code[start..at]
        .char_indices()
        .rfind(|&(_, ch)| line_break(ch))
        .map_or(start, |(offset, ch)| start + offset + ch.len_utf8())
}

struct CommentSpan {
    range: Range<usize>,
    kind: CommentKind,
}

fn comments_before_body(source: &Source<'_>, body_start: usize) -> Result<Vec<CommentSpan>> {
    let (leading, trailing) = source.comments.borrow_all();
    let mut spans = Vec::new();
    for comment in leading.values().chain(trailing.values()).flatten() {
        let range = source.bounds(comment.span)?;
        if range.end <= body_start {
            spans.push(CommentSpan {
                range,
                kind: comment.kind,
            });
        }
    }
    spans.sort_unstable_by_key(|comment| (comment.range.start, comment.range.end));
    Ok(spans)
}

fn trim_trivia(code: &str, mut range: Range<usize>, comments: &[CommentSpan]) -> Range<usize> {
    let start =
        |range: &Range<usize>| range.end - code[range.clone()].trim_start_matches(js_space).len();
    let end =
        |range: &Range<usize>| range.start + code[range.clone()].trim_end_matches(js_space).len();
    range.start = start(&range);
    for comment in comments {
        if comment.range.start < range.start {
            continue;
        }
        if comment.range.start != range.start || comment.range.end > range.end {
            break;
        }
        range.start = comment.range.end;
        range.start = start(&range);
    }
    let mut limit = range.end;
    range.end = end(&range);
    for comment in comments.iter().rev() {
        if comment.range.end > limit {
            continue;
        }
        // A line comment can itself end in whitespace stripped by the first trim.
        if comment.range.end < range.end || comment.range.start < range.start {
            break;
        }
        range.end = comment.range.start;
        limit = range.end;
        range.end = end(&range);
    }
    range
}

fn preceding_summary<'a>(
    source: &Source<'_>,
    member_line: usize,
    comments: &'a [CommentSpan],
) -> Option<&'a CommentSpan> {
    comments.iter().rev().find(|comment| {
        let range = &comment.range;
        range.end <= member_line
            && comment.kind == CommentKind::Line
            && source.code[range.clone()].starts_with("//")
            && matches!(
                source.code[range.end..member_line].trim_start_matches(horizontal_space),
                "\r\n" | "\n" | "\r" | "\u{2028}" | "\u{2029}"
            )
            && source.code[line_start(source, range.start)..range.start]
                .chars()
                .all(horizontal_space)
    })
}

fn indent_step<'a>(indent: &'a str, class_indent: &str) -> &'a str {
    indent
        .strip_prefix(class_indent)
        .filter(|step| !step.is_empty())
        .unwrap_or(if indent.ends_with('\t') { "\t" } else { "  " })
}

fn render_block(body: &str, indent: &str, step: &str, eol: &str) -> String {
    if body.is_empty() {
        return "{}".to_owned();
    }
    // Only add framing; indenting every line could change template and string literals.
    let mut block = String::from("{");
    if !body.starts_with(line_break) {
        block.push_str(eol);
        block.push_str(indent);
        block.push_str(step);
    }
    let lf = body.replace("\r\n", "\n");
    if eol == "\n" {
        block.push_str(&lf);
    } else {
        block.push_str(&lf.replace('\n', eol));
    }
    if !body.ends_with(line_break) {
        block.push_str(eol);
    }
    block.push_str(indent);
    block.push('}');
    block
}

fn render_params(params: &[String]) -> (String, Vec<Range<usize>>) {
    let mut rendered = String::new();
    let mut spans = Vec::with_capacity(params.len());
    for (i, param) in params.iter().enumerate() {
        if i != 0 {
            rendered.push_str(", ");
        }
        let start = rendered.len();
        rendered.push_str(param.trim_matches(js_space));
        spans.push(start..rendered.len());
    }
    (rendered, spans)
}

struct MethodSignature<'a> {
    name: &'a str,
    key: &'a str,
    is_static: bool,
    is_async: bool,
    require_identifier: bool,
    params: &'a str,
    param_spans: Option<&'a [Range<usize>]>,
}

fn validated_method(signature: MethodSignature<'_>, block: &str) -> Result<String> {
    const WRAPPER: &str = "__BlueprintMethodPatch";
    let mut wrapped = format!("class {WRAPPER} {{\n");
    let member_start = wrapped.len();
    if signature.is_static {
        wrapped.push_str("static ");
    }
    if signature.is_async {
        wrapped.push_str("async ");
    }
    let key_start = wrapped.len();
    wrapped.push_str(signature.key);
    let key_end = wrapped.len();
    wrapped.push('(');
    let params_start = wrapped.len();
    wrapped.push_str(signature.params);
    let params_end = wrapped.len();
    wrapped.push_str(") ");
    let body_start = wrapped.len();
    wrapped.push_str(block);
    let body_end = wrapped.len();
    wrapped.push_str("\n}");

    let (source, module) = parse_source(&wrapped).context("invalid JavaScript method")?;
    let (ident, class) = find_class(&module, WRAPPER)?;
    ensure!(
        module.body.len() == 1
            && source.bounds(module.body[0].span())? == (0..wrapped.len())
            && source.bounds(class.span)? == (0..wrapped.len())
            && source.bounds(ident.span)? == (6..6 + WRAPPER.len()),
        "method changed the surrounding class"
    );
    let method = match class.body.as_slice() {
        [ast::ClassMember::Method(method)] => method,
        [ast::ClassMember::Constructor(_)] => bail!("constructors cannot be patched"),
        _ => bail!("expected exactly one ordinary class method"),
    };
    let body = method
        .function
        .body
        .as_ref()
        .context("method has no body")?;
    ensure!(
        source.bounds(method.span)? == (member_start..body_end)
            && source.bounds(method.key.span())? == (key_start..key_end)
            && source.bounds(body.span)? == (body_start..body_end)
            && method.kind == ast::MethodKind::Method
            && !method.function.is_generator
            && method.is_static == signature.is_static
            && method.function.is_async == signature.is_async
            && (!signature.require_identifier || matches!(&method.key, ast::PropName::Ident(_)))
            && property_name(&method.key).as_deref() == Some(signature.name),
        "expected an ordinary method with the requested name, signature and body"
    );
    let params = &method.function.params;
    if let Some(expected) = signature.param_spans {
        ensure!(
            params.len() == expected.len(),
            "each params entry must be one JavaScript parameter"
        );
        for (param, span) in params.iter().zip(expected) {
            ensure!(
                source.bounds(param.span)? == (params_start + span.start..params_start + span.end),
                "each params entry must be exactly one JavaScript parameter"
            );
        }
    } else {
        for param in params {
            let span = source.bounds(param.span)?;
            ensure!(
                span.start >= params_start && span.end <= params_end,
                "invalid method parameters"
            );
        }
    }
    Ok(wrapped[member_start..body_end].to_owned())
}

fn method_edits(source: &Source<'_>, class: &ast::Class, patch: &MethodPatch) -> Result<Vec<Edit>> {
    let name = &patch.method_name;
    ensure!(
        name != "constructor"
            && !name.is_empty()
            && name.starts_with(ast::Ident::is_valid_start)
            && name.chars().all(ast::Ident::is_valid_continue),
        "invalid or unsupported method name `{name}`"
    );
    let eol = source.eol();
    let summary = patch
        .summary
        .as_deref()
        .map(|summary| {
            ensure!(
                !summary.contains(line_break),
                "method summary must be a single line"
            );
            Ok::<_, anyhow::Error>(summary.trim())
        })
        .transpose()?;
    let method = existing_method(class, patch)?;
    let (param_text, param_spans) = render_params(&patch.params);
    let class_indent = source.line_indent(source.bounds(class.span)?.start);

    let Some(method) = method else {
        let indent = source.member_indent(class)?;
        let step = indent_step(&indent, class_indent);
        let block = render_block(&patch.body, &indent, step, eol);
        let method = validated_method(
            MethodSignature {
                name: &patch.method_name,
                key: &patch.method_name,
                is_static: patch.is_static,
                is_async: patch.is_async,
                require_identifier: true,
                params: &param_text,
                param_spans: Some(&param_spans),
            },
            &block,
        )?;
        // insert_members supplies the first line's indentation.
        let member = match summary.filter(|summary| !summary.is_empty()) {
            Some(summary) => format!("// {summary}{eol}{indent}{method}"),
            None => method,
        };
        return Ok(vec![source.insert_members(class, &[member])?]);
    };

    let member_span = source.bounds(method.span)?;
    let key_span = source.bounds(method.key.span())?;
    let body = method
        .function
        .body
        .as_ref()
        .context("method has no body")?;
    let body_span = source.bounds(body.span)?;
    let member_line = line_start(source, member_span.start);
    let before_member = &source.code[member_line..member_span.start];
    let own_line = before_member.chars().all(horizontal_space);
    let inferred_indent;
    let indent = if own_line {
        before_member
    } else {
        inferred_indent = source.member_indent(class)?;
        &inferred_indent
    };
    let step = indent_step(indent, class_indent);
    let comments = comments_before_body(source, body_span.start)?;
    let parens = trim_trivia(source.code, key_span.end..body_span.start, &comments);
    let old_params = source.code[parens.clone()]
        .strip_prefix('(')
        .and_then(|text| text.strip_suffix(')'))
        .context("could not locate method parameter list")?;
    let old_block = &source.code[body_span.clone()];
    let block = if old_block
        .strip_prefix('{')
        .and_then(|text| text.strip_suffix('}'))
        == Some(patch.body.as_str())
    {
        old_block.to_owned()
    } else {
        render_block(&patch.body, indent, step, eol)
    };
    let is_async = patch.is_async;
    validated_method(
        MethodSignature {
            name: &patch.method_name,
            key: &source.code[key_span.clone()],
            is_static: patch.is_static,
            is_async,
            require_identifier: false,
            params: &param_text,
            param_spans: Some(&param_spans),
        },
        &block,
    )?;

    // Compose the method replacement from narrow edits so unchanged signature trivia survives.
    let mut local_edits = Vec::new();
    let local = |span: Range<usize>| span.start - member_span.start..span.end - member_span.start;
    if param_text != old_params {
        local_edits.push((local(parens.start + 1..parens.end - 1), param_text));
    }
    if is_async != method.function.is_async {
        if is_async {
            local_edits.push((local(key_span.start..key_span.start), "async ".to_owned()));
        } else {
            let tokens = trim_trivia(source.code, member_span.start..key_span.start, &comments);
            let before_async = source.code[tokens.clone()]
                .strip_suffix("async")
                .context("could not locate async modifier")?;
            let start = tokens.start + before_async.len();
            let end = key_span.start
                - source.code[tokens.end..key_span.start]
                    .trim_start_matches(horizontal_space)
                    .len();
            local_edits.push((local(start..end), String::new()));
        }
    }
    if old_block != block {
        local_edits.push((local(body_span), block));
    }
    let old_member = &source.code[member_span.clone()];
    let mut replacement = apply_edits(old_member, local_edits)?;
    let mut edits = Vec::new();
    if let Some(summary) = summary {
        match own_line
            .then(|| preceding_summary(source, member_line, &comments))
            .flatten()
        {
            Some(comment) if summary.is_empty() => {
                edits.push((
                    line_start(source, comment.range.start)..member_line,
                    String::new(),
                ));
            }
            Some(comment) => {
                let text = format!("// {summary}");
                if &source.code[comment.range.clone()] != text.as_str() {
                    edits.push((comment.range.clone(), text));
                }
            }
            None if !summary.is_empty() => {
                let prefix = if own_line {
                    String::new()
                } else {
                    format!("{eol}{indent}")
                };
                replacement = format!("{prefix}// {summary}{eol}{indent}{replacement}");
            }
            None => {}
        }
    }
    if replacement != old_member {
        edits.push((member_span, replacement));
    }
    Ok(edits)
}
