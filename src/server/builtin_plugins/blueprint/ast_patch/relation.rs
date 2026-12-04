//! Source edits for Blueprint inheritance and composition relations.

use super::{
    Edit, PatchResult, Source, Store, ast, class_decl, js_modules, literal_string, parse_source,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::HashSet;
use swc_common::Spanned;
use swc_ecma_visit::{Visit, VisitWith};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server::builtin_plugins::blueprint) struct RelationPatch {
    namespace: String,
    class_name: String,
    expected_code_hash: String,
    kind: RelationKind,
    target_namespace: Option<String>,
    target_class: Option<String>,
    property_name: Option<String>,
    #[serde(default)]
    is_static: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RelationKind {
    Extends,
    Composition,
}

impl Store {
    pub(in crate::server::builtin_plugins::blueprint) fn set_class_relation(
        &self,
        patch: RelationPatch,
    ) -> Result<PatchResult> {
        self.edit_class_source(
            &patch.namespace,
            &patch.class_name,
            &patch.expected_code_hash,
            |source, module, ident, class, namespace| {
                let prop = match patch.kind {
                    RelationKind::Extends => None,
                    RelationKind::Composition => {
                        let name = patch
                            .property_name
                            .as_deref()
                            .context("composition requires property_name")?;
                        validate_prop_name(name)?;
                        composition_site(class, name)?
                    }
                };
                let site = match patch.kind {
                    RelationKind::Extends => class
                        .super_class
                        .as_deref()
                        .map(|expr| match expr {
                            ast::Expr::Ident(id) => Ok(id),
                            _ => bail!("cannot edit a non-simple extends expression"),
                        })
                        .transpose()?,
                    RelationKind::Composition => prop.map(composition_callee).transpose()?,
                };
                let mut edits = Vec::new();
                let Some(target_class) = patch
                    .target_class
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    match (patch.kind, site, prop) {
                        (RelationKind::Extends, Some(old), _) => {
                            remove_extends(source, ident, old, &mut edits)?
                        }
                        (RelationKind::Composition, _, Some(prop)) => {
                            edits.push(remove_property(source, prop)?)
                        }
                        _ => {}
                    }
                    return Ok(edits);
                };
                let (target_namespace, target_file) = js_modules::normalize_namespace(
                    patch.target_namespace.as_deref().unwrap_or(namespace),
                )?;
                let reference = if namespace == target_namespace {
                    let target = target_ident(module, target_class)?;
                    if matches!(patch.kind, RelationKind::Extends) {
                        ensure!(
                            target.span.lo < ident.span.lo,
                            "the local superclass must be declared before the edited class"
                        );
                    }
                    target.sym.to_string()
                } else {
                    let file = self
                        .read_js_module_unlocked(&target_namespace)?
                        .with_context(|| {
                            format!("relation target module `{target_namespace}` not found")
                        })?;
                    let (_, provider) = parse_source(&file.code).with_context(|| {
                        format!("invalid relation target module `{target_namespace}`")
                    })?;
                    let target = target_ident(&provider, target_class)?;
                    let exports = class_exports(&provider, target);
                    let (reference, import_edits) = external_reference(
                        source,
                        module,
                        namespace,
                        &target_namespace,
                        &target_file,
                        target.sym.as_ref(),
                        &exports,
                        site,
                    )?;
                    edits.extend(import_edits);
                    reference
                };
                if let Some(old) = site {
                    if old.sym.as_ref() != reference {
                        edits.push((source.bounds(old.span)?, reference));
                    }
                    if let Some(prop) = prop {
                        edit_property_static(source, prop, patch.is_static, &mut edits)?;
                    }
                } else {
                    match patch.kind {
                        RelationKind::Extends => {
                            let at = source.bounds(ident.span)?.end;
                            edits.push((at..at, format!(" extends {reference}")));
                        }
                        RelationKind::Composition => {
                            let name = patch.property_name.as_deref().unwrap();
                            let modifier = if patch.is_static { "static " } else { "" };
                            edits.push(source.insert_members(
                                class,
                                &[format!("{modifier}{name} = new {reference}();")],
                            )?);
                        }
                    }
                }
                Ok(edits)
            },
        )
    }
}

fn remove_extends(
    source: &Source<'_>,
    class: &ast::Ident,
    old: &ast::Ident,
    edits: &mut Vec<Edit>,
) -> Result<()> {
    let after_name = source.bounds(class.span)?.end;
    let target = source.bounds(old.span)?;
    let keyword = skip_trivia(source.code, after_name, target.start)?;
    let end = keyword + "extends".len();
    ensure!(
        source.code.get(keyword..end) == Some("extends"),
        "could not locate extends keyword"
    );
    if source.code[after_name..keyword]
        .trim_matches([' ', '\t'])
        .is_empty()
        && source.code[end..target.start]
            .trim_matches([' ', '\t'])
            .is_empty()
    {
        edits.push((after_name..target.end, String::new()));
    } else {
        edits.push((keyword..end, String::new()));
        edits.push((target, String::new()));
    }
    Ok(())
}

fn remove_property(source: &Source<'_>, prop: &ast::ClassProp) -> Result<Edit> {
    let mut span = source.bounds(prop.span)?;
    let (leading, trailing) = source.comments.borrow_all();
    let mut comments = leading
        .values()
        .chain(trailing.values())
        .flatten()
        .map(|comment| source.bounds(comment.span))
        .collect::<Result<Vec<_>>>()?;
    comments.retain(|comment| comment.start >= span.start && comment.end <= span.end);
    if !comments.is_empty() {
        comments.sort_by_key(|comment| comment.start);
        comments.dedup();
        // Keep comments as standalone trivia when their owning field is removed.
        let indent = source.line_indent(span.start);
        let separator = format!("{}{indent}", source.eol());
        let mut replacement = comments
            .iter()
            .map(|comment| &source.code[comment.clone()])
            .collect::<Vec<_>>()
            .join(&separator);
        if source.code[comments.last().unwrap().clone()].starts_with("//") {
            replacement.push_str(&separator);
        }
        return Ok((span, replacement));
    }
    let tail = &source.code[span.end..];
    let trimmed = tail.trim_start_matches([' ', '\t']);
    if trimmed.starts_with(';') {
        span.end += tail.len() - trimmed.len() + 1;
    }
    let line = source.line_start(span.start);
    let remaining = &source.code[span.end..];
    let trimmed = remaining.trim_start_matches([' ', '\t']);
    if source.code[line..span.start]
        .trim_matches([' ', '\t'])
        .is_empty()
        && let Some(ch) = trimmed.chars().next().filter(|ch| LINE_ENDS.contains(ch))
    {
        let eol_len = if trimmed.starts_with("\r\n") {
            2
        } else {
            ch.len_utf8()
        };
        return Ok((
            line..span.end + remaining.len() - trimmed.len() + eol_len,
            String::new(),
        ));
    }
    Ok((span, String::new()))
}

fn edit_property_static(
    source: &Source<'_>,
    prop: &ast::ClassProp,
    is_static: bool,
    edits: &mut Vec<Edit>,
) -> Result<()> {
    if prop.is_static == is_static {
        return Ok(());
    }
    let key = source.bounds(prop.key.span())?.start;
    if is_static {
        edits.push((key..key, "static ".to_owned()));
    } else {
        let start = source.bounds(prop.span)?.start;
        let rest = source.code[start..key]
            .strip_prefix("static")
            .context("could not locate static modifier")?;
        let end = key - rest.trim_start_matches([' ', '\t']).len();
        edits.push((start..end, String::new()));
    }
    Ok(())
}

fn target_ident<'a>(module: &'a ast::Module, name: &str) -> Result<&'a ast::Ident> {
    let mut matches = module
        .body
        .iter()
        .filter_map(class_decl)
        .filter(|(id, _)| id.sym.as_ref() == name);
    let (ident, _) = matches
        .next()
        .with_context(|| format!("top-level relation target class `{name}` not found"))?;
    ensure!(
        matches.next().is_none(),
        "ambiguous relation target class `{name}`"
    );
    Ok(ident)
}

fn validate_prop_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name != "constructor"
            && name.chars().all(|ch| {
                !ch.is_ascii() || ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$')
            }),
        "invalid composition property name `{name}`"
    );
    // Let the JS parser check the IdentifierName grammar (including Unicode and keywords).
    let probe = format!("class Probe {{ {name} = 0; }}");
    let (_, module) = parse_source(&probe).context("invalid composition property name")?;
    ensure!(
        matches!(module.body.as_slice(), [item]
        if class_decl(item).is_some_and(|(_, class)| matches!(class.body.as_slice(),
            [ast::ClassMember::ClassProp(prop)] if !prop.is_static
                && matches!(&prop.key, ast::PropName::Ident(key) if key.sym.as_ref() == name)))),
        "invalid composition property name `{name}`"
    );
    Ok(())
}

fn unparen(mut expr: &ast::Expr) -> &ast::Expr {
    while let ast::Expr::Paren(paren) = expr {
        expr = &paren.expr;
    }
    expr
}

fn simple_ident(expr: &ast::Expr) -> Option<&ast::Ident> {
    match unparen(expr) {
        ast::Expr::Ident(ident) => Some(ident),
        _ => None,
    }
}

fn computed_name(expr: &ast::Expr) -> Option<String> {
    let expr = unparen(expr);
    match expr {
        ast::Expr::Lit(ast::Lit::Num(num)) => Some(num.value.to_string()),
        _ => literal_string(expr),
    }
}

fn composition_site<'a>(class: &'a ast::Class, name: &str) -> Result<Option<&'a ast::ClassProp>> {
    let mut field = None;
    for member in &class.body {
        let (key, prop) = match member {
            ast::ClassMember::ClassProp(prop) => (&prop.key, Some(prop)),
            ast::ClassMember::Method(method) => (&method.key, None),
            ast::ClassMember::AutoAccessor(accessor) => match &accessor.key {
                ast::Key::Public(key) => (key, None),
                _ => continue,
            },
            ast::ClassMember::Constructor(ctor) => {
                if let Some(body) = &ctor.body {
                    let mut writes = ConstructorWrites {
                        name,
                        conflict: false,
                    };
                    body.visit_with(&mut writes);
                    ensure!(
                        !writes.conflict,
                        "constructor writes to `{name}` or an unknown computed property"
                    );
                }
                continue;
            }
            _ => continue,
        };
        if let ast::PropName::Computed(key) = key {
            let key = computed_name(&key.expr).context(
                "cannot establish composition alongside an unknown computed class member",
            )?;
            ensure!(
                key != name,
                "computed class member conflicts with composition `{name}`"
            );
            continue;
        }
        if js_modules::prop_name_str(key).as_deref() != Some(name) {
            continue;
        }
        ensure!(field.is_none(), "ambiguous composition member `{name}`");
        field = Some(prop.with_context(|| {
            format!("composition `{name}` conflicts with a method, accessor, or unsupported member")
        })?);
    }
    Ok(field)
}

fn composition_callee(field: &ast::ClassProp) -> Result<&ast::Ident> {
    field
        .value
        .as_deref()
        .and_then(|expr| match unparen(expr) {
            ast::Expr::New(new) if new.args.as_ref().is_none_or(Vec::is_empty) => {
                simple_ident(&new.callee)
            }
            _ => None,
        })
        .context("composition must already be a simple, zero-argument `new` initializer")
}

struct ConstructorWrites<'a> {
    name: &'a str,
    conflict: bool,
}

impl Visit for ConstructorWrites<'_> {
    fn visit_assign_expr(&mut self, assign: &ast::AssignExpr) {
        if let ast::AssignTarget::Simple(ast::SimpleAssignTarget::Member(member)) = &assign.left
            && matches!(unparen(&member.obj), ast::Expr::This(_))
        {
            self.conflict |= match &member.prop {
                ast::MemberProp::Ident(key) => key.sym.as_ref() == self.name,
                ast::MemberProp::Computed(key) => computed_name(&key.expr)
                    .as_deref()
                    .is_none_or(|key| key == self.name),
                ast::MemberProp::PrivateName(_) => false,
            };
        }
        assign.visit_children_with(self);
    }

    // Ordinary functions and nested class bodies have a different `this`.
    fn visit_function(&mut self, _: &ast::Function) {}
    fn visit_class(&mut self, _: &ast::Class) {}
}

fn export_name(name: &ast::ModuleExportName) -> Option<&str> {
    match name {
        ast::ModuleExportName::Ident(ident) => Some(ident.sym.as_ref()),
        ast::ModuleExportName::Str(string) => string.value.as_str(),
    }
}

/// Do not use ParsedJsModule::exported_names here: it includes implicit Blueprint
/// exports (including unexported class declarations) as well as non-class values.
fn class_exports<'a>(module: &'a ast::Module, target: &ast::Ident) -> HashSet<&'a str> {
    let mut names = HashSet::new();
    for item in &module.body {
        let ast::ModuleItem::ModuleDecl(decl) = item else {
            continue;
        };
        match decl {
            ast::ModuleDecl::ExportDecl(ast::ExportDecl {
                decl: ast::Decl::Class(class),
                ..
            }) if class.ident.span == target.span => {
                names.insert(class.ident.sym.as_ref());
            }
            ast::ModuleDecl::ExportDefaultDecl(decl)
                if matches!(&decl.decl, ast::DefaultDecl::Class(class)
                    if class.ident.as_ref().is_some_and(|id| id.span == target.span)) =>
            {
                names.insert("default");
            }
            ast::ModuleDecl::ExportDefaultExpr(decl)
                if simple_ident(&decl.expr).is_some_and(|id| id.sym == target.sym) =>
            {
                names.insert("default");
            }
            ast::ModuleDecl::ExportNamed(decl) if decl.src.is_none() => {
                for specifier in &decl.specifiers {
                    if let ast::ExportSpecifier::Named(named) = specifier
                        && matches!(&named.orig, ast::ModuleExportName::Ident(id) if id.sym == target.sym)
                        && let Some(export) =
                            export_name(named.exported.as_ref().unwrap_or(&named.orig))
                    {
                        names.insert(export);
                    }
                }
            }
            _ => {}
        }
    }
    names
}

fn plain_import(item: &ast::ModuleItem) -> Option<&ast::ImportDecl> {
    if let ast::ModuleItem::ModuleDecl(ast::ModuleDecl::Import(import)) = item
        && !import.type_only
        && import.with.is_none()
        && import.phase == ast::ImportPhase::Evaluation
    {
        return Some(import);
    }
    None
}

struct UsedNames<'a> {
    names: HashSet<String>,
    replaced: Option<&'a ast::Ident>,
}

impl Visit for UsedNames<'_> {
    fn visit_ident(&mut self, ident: &ast::Ident) {
        if !self.replaced.is_some_and(|old| old.span == ident.span) {
            self.names.insert(ident.sym.to_string());
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn external_reference(
    source: &Source<'_>,
    module: &ast::Module,
    namespace: &str,
    target_namespace: &str,
    target_file: &str,
    target: &str,
    exports: &HashSet<&str>,
    old: Option<&ast::Ident>,
) -> Result<(String, Vec<Edit>)> {
    let matching_imports: Vec<_> = module
        .body
        .iter()
        .filter_map(plain_import)
        .filter(|import| {
            import
                .src
                .value
                .as_str()
                .and_then(|spec| js_modules::resolve_import_namespace(namespace, spec))
                .as_deref()
                == Some(target_namespace)
        })
        .collect();
    let mut first = None;
    for import in &matching_imports {
        for spec in &import.specifiers {
            let (export, local) = match spec {
                ast::ImportSpecifier::Named(named) if !named.is_type_only => {
                    let export = match &named.imported {
                        Some(name) => export_name(name),
                        None => Some(named.local.sym.as_ref()),
                    };
                    (export, &named.local)
                }
                ast::ImportSpecifier::Default(default) => (Some("default"), &default.local),
                _ => continue,
            };
            if export.is_some_and(|name| exports.contains(name)) {
                if old.is_some_and(|old| old.sym == local.sym) {
                    return Ok((local.sym.to_string(), Vec::new()));
                }
                first.get_or_insert(local);
            }
        }
    }
    if let Some(local) = first {
        return Ok((local.sym.to_string(), Vec::new()));
    }
    let exported = if exports.contains(target) {
        target
    } else {
        exports.iter().copied().filter(|name| *name != "default").min()
            .with_context(|| format!("relation target `{target_namespace}.{target}` needs a named export or an existing import of that class"))?
    };

    // Count references as well as bindings: a new import must not capture an
    // unrelated free identifier. Only the single relation token will be replaced.
    let mut used = UsedNames {
        names: HashSet::new(),
        replaced: old,
    };
    module.visit_with(&mut used);
    let mut local = target.to_owned();
    for suffix in 2.. {
        if !used.names.contains(&local) {
            break;
        }
        local = format!("{target}_{suffix}");
    }
    let specifier = if local == exported {
        local.clone()
    } else if is_ascii_export_identifier(exported) {
        format!("{exported} as {local}")
    } else {
        format!("{} as {local}", serde_json::to_string(exported)?)
    };
    for import in matching_imports {
        if let Some(edits) = merge_named_import(source, import, &specifier)? {
            return Ok((local, edits));
        }
    }
    let path = serde_json::to_string(&relative_import(namespace, target_file))?;
    let edit = add_import(
        source,
        module,
        &format!("import {{ {specifier} }} from {path};"),
    )?;
    Ok((local, vec![edit]))
}

// String export names cannot be emitted as bare identifiers after `import {`.
fn is_ascii_export_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    let start = |ch: u8| ch.is_ascii_alphabetic() || matches!(ch, b'_' | b'$');
    bytes.next().is_some_and(start) && bytes.all(|ch| start(ch) || ch.is_ascii_digit())
}

fn relative_import(namespace: &str, target_file: &str) -> String {
    let mut dirs: Vec<_> = namespace.split('.').collect();
    dirs.pop();
    let target: Vec<_> = target_file.split('/').collect();
    let shared = dirs
        .iter()
        .zip(&target[..target.len() - 1])
        .take_while(|(from, to)| from == to)
        .count();
    let above = dirs.len() - shared;
    let prefix = if above == 0 {
        "./".to_owned()
    } else {
        "../".repeat(above)
    };
    format!("{prefix}{}", target[shared..].join("/"))
}

const LINE_ENDS: [char; 4] = ['\r', '\n', '\u{2028}', '\u{2029}'];

fn after_comment(text: &str) -> Result<Option<usize>> {
    if let Some(rest) = text.strip_prefix("//") {
        return Ok(Some(2 + rest.find(LINE_ENDS).unwrap_or(rest.len())));
    }
    if let Some(rest) = text.strip_prefix("/*") {
        return Ok(Some(
            4 + rest
                .find("*/")
                .context("unclosed comment in import trivia")?,
        ));
    }
    Ok(None)
}

fn skip_trivia(code: &str, mut at: usize, limit: usize) -> Result<usize> {
    loop {
        let rest = code.get(at..limit).context("invalid import trivia span")?;
        let Some(ch) = rest.chars().next() else { break };
        if let Some(len) = after_comment(rest)? {
            at += len;
        } else if ch.is_whitespace() || ch == '\u{feff}' {
            at += ch.len_utf8();
        } else {
            break;
        }
    }
    Ok(at)
}

fn merge_named_import(
    source: &Source<'_>,
    import: &ast::ImportDecl,
    specifier: &str,
) -> Result<Option<Vec<Edit>>> {
    let code = source.code;
    let limit = source.bounds(import.src.span)?.start;
    let last = match import.specifiers.last() {
        Some(ast::ImportSpecifier::Namespace(_)) => return Ok(None),
        Some(ast::ImportSpecifier::Named(named)) => Some(source.bounds(named.span)?),
        _ => None,
    };
    let (after_spec, trailing, close) = if let Some(last) = &last {
        let next = skip_trivia(code, last.end, limit)?;
        let trailing = code.as_bytes().get(next) == Some(&b',');
        let close = if trailing {
            skip_trivia(code, next + 1, limit)?
        } else {
            next
        };
        (last.end, trailing, close)
    } else {
        let start = source.bounds(import.span)?.start;
        let base = if let Some(ast::ImportSpecifier::Default(default)) = import.specifiers.first() {
            let comma = skip_trivia(code, source.bounds(default.span)?.end, limit)?;
            if code.as_bytes().get(comma) != Some(&b',') {
                return Ok(None);
            }
            comma + 1
        } else {
            start + "import".len()
        };
        let open = skip_trivia(code, base, limit)?;
        if code.as_bytes().get(open) != Some(&b'{') {
            return Ok(None); // a bare or default-only import
        }
        (open + 1, false, skip_trivia(code, open + 1, limit)?)
    };
    ensure!(
        code.as_bytes().get(close) == Some(&b'}'),
        "could not locate the named import's closing brace"
    );
    let needs_comma = last.is_some() && !trailing;
    let mut edits = Vec::new();
    let close_line = source.line_start(close);
    let horizontal = |s: &str| s.bytes().all(|ch| matches!(ch, b' ' | b'\t'));
    if close_line > after_spec && horizontal(&code[close_line..close]) {
        let close_indent = &code[close_line..close];
        let existing_indent = last.as_ref().and_then(|last| {
            let start = source.line_start(last.start);
            let indent = &code[start..last.start];
            (start != close_line && horizontal(indent)).then_some(indent)
        });
        let fallback = format!(
            "{close_indent}{}",
            if close_indent.contains('\t') {
                "\t"
            } else {
                "  "
            }
        );
        let indent = existing_indent.unwrap_or(&fallback);
        let comma = if trailing { "," } else { "" };
        edits.push((
            close_line..close_line,
            format!("{indent}{specifier}{comma}{}", source.eol()),
        ));
    } else {
        let before = if close == after_spec && needs_comma {
            ", "
        } else if code[..close].ends_with(char::is_whitespace) {
            ""
        } else {
            " "
        };
        let after = if trailing { ", " } else { " " };
        edits.push((close..close, format!("{before}{specifier}{after}")));
    }
    if needs_comma && close != after_spec {
        edits.push((after_spec..after_spec, ",".to_owned()));
    }
    Ok(Some(edits))
}

fn add_import(source: &Source<'_>, module: &ast::Module, statement: &str) -> Result<Edit> {
    let code = source.code;
    let start = if code.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let mut anchor = module
        .shebang
        .as_ref()
        .map(|_| start + code[start..].find(LINE_ENDS).unwrap_or(code[start..].len()));
    let mut directives = true;
    for item in &module.body {
        match item {
            ast::ModuleItem::Stmt(ast::Stmt::Expr(stmt))
                if directives && matches!(stmt.expr.as_ref(), ast::Expr::Lit(ast::Lit::Str(_))) => {
            }
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::Import(_)) => directives = false,
            _ => {
                directives = false;
                continue;
            }
        }
        anchor = Some(source.bounds(item.span())?.end);
    }
    let eol = source.eol();
    let (at, prefix) = if let Some(anchor) = anchor {
        // Keep the prologue line's trailing comment with its original statement.
        match line_after_trivia(code, anchor)? {
            Some(at) => (at, ""),
            None => (anchor, eol),
        }
    } else {
        (start, "")
    };
    Ok((at..at, format!("{prefix}{statement}{eol}")))
}

fn line_after_trivia(code: &str, mut at: usize) -> Result<Option<usize>> {
    while let Some(ch) = code[at..].chars().next() {
        if LINE_ENDS.contains(&ch) {
            let len = if code[at..].starts_with("\r\n") {
                2
            } else {
                ch.len_utf8()
            };
            return Ok(Some(at + len));
        }
        if let Some(len) = after_comment(&code[at..])? {
            at += len;
        } else if ch.is_whitespace() || ch == '\u{feff}' {
            at += ch.len_utf8();
        } else {
            break;
        }
    }
    Ok(None)
}
