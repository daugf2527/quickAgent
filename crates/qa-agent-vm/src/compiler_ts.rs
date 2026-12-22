//! TypeScript syntax support for the resumable JS/TS VM.
//!
//! Parses standard ES2023+ first (preserving 100% JS conformance) and falls back
//! transparently to SWC's `TsSyntax` when TypeScript syntax is present, then runs
//! a single AST-to-AST pass that:
//! - erases type-only declarations (`interface`, `type`, `declare`, `import type`,
//!   `export type`, overloads, `this: T` parameters, type annotations, generics)
//! - unwraps expression/target wrappers (`as`, `satisfies`, `!`, `<T>x`, `as const`, `fn<T>`)
//! - lowers TS parameter properties (`constructor(public x: number, private y = 1)`)
//! - lowers `enum` / `const enum` (numeric auto-increment + reverse mapping & string enums)
//! - lowers simple `namespace` blocks and ESM `export` / `export default` declarations.

use swc_common::{DUMMY_SP, Span, Spanned, comments::SingleThreadedComments, sync::Lrc};
use swc_ecma_ast as ast;
use swc_ecma_parser::{
    EsSyntax, Parser, StringInput, Syntax, TsSyntax, error::SyntaxError, lexer::Lexer,
};
use swc_ecma_visit::{Visit, VisitMut, VisitMutWith, VisitWith};

/// Result of attempting ES-first, TS-fallback parsing.
pub(super) enum ParseOutcome {
    Ok {
        module: ast::Module,
        comments: SingleThreadedComments,
    },
    Err {
        errors: Vec<swc_ecma_parser::error::Error>,
    },
}

fn try_parse_once(
    file: &Lrc<swc_common::SourceFile>,
    syntax: Syntax,
    allow_top_level_return: bool,
) -> (Option<ast::Module>, SingleThreadedComments, Vec<swc_ecma_parser::error::Error>) {
    let comments = SingleThreadedComments::default();
    let lexer = Lexer::new(
        syntax,
        Default::default(),
        StringInput::from(&**file),
        Some(&comments),
    );
    let mut parser = Parser::new_from(lexer);
    match parser.parse_module() {
        Ok(module) => {
            let mut errs = parser.take_errors();
            if allow_top_level_return {
                errs.retain(|e| !matches!(e.kind(), SyntaxError::ReturnNotAllowed));
            }
            (Some(module), comments, errs)
        }
        Err(err) => {
            let mut errs = vec![err];
            errs.extend(parser.take_errors());
            (None, comments, errs)
        }
    }
}

/// Parse a module as ES first; when ES parsing fails (and not in strict test262
/// conformance mode), transparently retry with `Syntax::Typescript`.
pub(super) fn parse_module_es_or_ts(
    file: &Lrc<swc_common::SourceFile>,
    allow_top_level_return: bool,
    strict_es_only: bool,
) -> ParseOutcome {
    let es_syntax = Syntax::Es(EsSyntax {
        allow_return_outside_function: allow_top_level_return,
        ..Default::default()
    });
    let (es_mod, es_comments, es_errs) = try_parse_once(file, es_syntax, allow_top_level_return);
    if let Some(module) = es_mod
        && es_errs.is_empty()
    {
        return ParseOutcome::Ok {
            module,
            comments: es_comments,
        };
    }
    if strict_es_only {
        return ParseOutcome::Err { errors: es_errs };
    }
    let ts_syntax = Syntax::Typescript(TsSyntax {
        tsx: false,
        decorators: false,
        dts: false,
        no_early_errors: false,
        disallow_ambiguous_jsx_like: false,
    });
    let (ts_mod, ts_comments, ts_errs) = try_parse_once(file, ts_syntax, allow_top_level_return);
    if let Some(module) = ts_mod
        && ts_errs.is_empty()
    {
        return ParseOutcome::Ok {
            module,
            comments: ts_comments,
        };
    }
    // Prefer whichever error reached further into the source (more specific diagnostic).
    let es_pos = es_errs.first().map(|e| e.span().lo.0).unwrap_or(0);
    let ts_pos = ts_errs.first().map(|e| e.span().lo.0).unwrap_or(0);
    if ts_pos > es_pos && !ts_errs.is_empty() {
        ParseOutcome::Err { errors: ts_errs }
    } else {
        ParseOutcome::Err { errors: es_errs }
    }
}

/// Collect names explicitly exported via ESM `export` before stripping, so
/// `uncalled_functions` treats exported helpers as intentionally reachable.
pub(super) fn collect_exported_names(module: &ast::Module) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for item in &module.body {
        match item {
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDecl(exp)) => match &exp.decl {
                ast::Decl::Fn(f) => {
                    out.insert(f.ident.sym.to_string());
                }
                ast::Decl::Class(c) => {
                    out.insert(c.ident.sym.to_string());
                }
                ast::Decl::Var(v) => {
                    for d in &v.decls {
                        collect_pat_ident_names(&d.name, &mut out);
                    }
                }
                ast::Decl::TsEnum(e) => {
                    out.insert(e.id.sym.to_string());
                }
                _ => {}
            },
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDefaultDecl(exp)) => {
                match &exp.decl {
                    ast::DefaultDecl::Fn(f) => {
                        if let Some(id) = &f.ident {
                            out.insert(id.sym.to_string());
                        }
                    }
                    ast::DefaultDecl::Class(c) => {
                        if let Some(id) = &c.ident {
                            out.insert(id.sym.to_string());
                        }
                    }
                    _ => {}
                }
            }
            ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportNamed(named))
                if !named.type_only =>
            {
                for spec in &named.specifiers {
                    if let ast::ExportSpecifier::Named(n) = spec
                        && !n.is_type_only
                        && let ast::ModuleExportName::Ident(id) = &n.orig
                    {
                        out.insert(id.sym.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Erase TypeScript-only syntax and lower TS runtime sugar (`enum`, parameter
/// properties, `namespace`) plus ESM `export` declarations into plain JS AST.
pub(super) fn strip_typescript(module: &mut ast::Module, allow_exports_assign: bool) {
    // Check if the user declared their own `exports` variable so we never clobber it.
    let user_declares_exports = {
        struct FindsExports(bool);
        impl Visit for FindsExports {
            fn visit_var_declarator(&mut self, n: &ast::VarDeclarator) {
                let mut names = std::collections::BTreeSet::new();
                collect_pat_ident_names(&n.name, &mut names);
                if names.contains("exports") || names.contains("module") {
                    self.0 = true;
                }
            }
            fn visit_fn_decl(&mut self, n: &ast::FnDecl) {
                if matches!(n.ident.sym.as_ref(), "exports" | "module") {
                    self.0 = true;
                }
            }
        }
        let mut finder = FindsExports(false);
        module.visit_with(&mut finder);
        finder.0
    };
    let emit_exports = allow_exports_assign && !user_declares_exports;

    // 1. Transform top-level ModuleItems (imports, exports, ambient decls).
    let old_body = std::mem::take(&mut module.body);
    let mut new_body = Vec::with_capacity(old_body.len());
    for item in old_body {
        lower_module_item(item, emit_exports, &mut new_body);
    }
    module.body = new_body;

    // 2. Recursively strip types and lower TS sugar across the entire AST.
    let mut stripper = TsStripper;
    module.visit_mut_with(&mut stripper);
}

fn lower_module_item(
    item: ast::ModuleItem,
    emit_exports: bool,
    out: &mut Vec<ast::ModuleItem>,
) {
    match item {
        ast::ModuleItem::ModuleDecl(ast::ModuleDecl::Import(mut import)) => {
            if import.type_only {
                return;
            }
            import.specifiers.retain(|spec| match spec {
                ast::ImportSpecifier::Named(n) => !n.is_type_only,
                _ => true,
            });
            if import.specifiers.is_empty() {
                return;
            }
            out.push(ast::ModuleItem::ModuleDecl(ast::ModuleDecl::Import(import)));
        }
        ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDecl(exp)) => {
            let span = exp.span;
            match exp.decl {
                ast::Decl::TsInterface(_) | ast::Decl::TsTypeAlias(_) => {}
                ast::Decl::Fn(f) if f.declare || f.function.body.is_none() => {}
                ast::Decl::Var(v) if v.declare => {}
                ast::Decl::Class(c) if c.declare => {}
                ast::Decl::TsEnum(e) if e.declare => {}
                ast::Decl::TsModule(m) if m.declare => {}
                ast::Decl::Fn(f) => {
                    let name = f.ident.sym.to_string();
                    out.push(ast::ModuleItem::Stmt(ast::Stmt::Decl(ast::Decl::Fn(f))));
                    if emit_exports {
                        out.push(ast::ModuleItem::Stmt(make_export_assign(
                            &name,
                            make_ident_expr(&name, span),
                            span,
                        )));
                    }
                }
                ast::Decl::Class(c) => {
                    let name = c.ident.sym.to_string();
                    out.push(ast::ModuleItem::Stmt(ast::Stmt::Decl(ast::Decl::Class(c))));
                    if emit_exports {
                        out.push(ast::ModuleItem::Stmt(make_export_assign(
                            &name,
                            make_ident_expr(&name, span),
                            span,
                        )));
                    }
                }
                ast::Decl::Var(v) => {
                    let mut exported = Vec::new();
                    for d in &v.decls {
                        let mut names = std::collections::BTreeSet::new();
                        collect_pat_ident_names(&d.name, &mut names);
                        exported.extend(names);
                    }
                    out.push(ast::ModuleItem::Stmt(ast::Stmt::Decl(ast::Decl::Var(v))));
                    if emit_exports {
                        for name in exported {
                            out.push(ast::ModuleItem::Stmt(make_export_assign(
                                &name,
                                make_ident_expr(&name, span),
                                span,
                            )));
                        }
                    }
                }
                ast::Decl::TsEnum(e) => {
                    let name = e.id.sym.to_string();
                    out.push(ast::ModuleItem::Stmt(lower_enum_decl(*e)));
                    if emit_exports {
                        out.push(ast::ModuleItem::Stmt(make_export_assign(
                            &name,
                            make_ident_expr(&name, span),
                            span,
                        )));
                    }
                }
                ast::Decl::TsModule(m) => {
                    if let Some((name, stmt)) = lower_namespace_decl(*m) {
                        out.push(ast::ModuleItem::Stmt(stmt));
                        if emit_exports {
                            out.push(ast::ModuleItem::Stmt(make_export_assign(
                                &name,
                                make_ident_expr(&name, span),
                                span,
                            )));
                        }
                    }
                }
                other => {
                    out.push(ast::ModuleItem::Stmt(ast::Stmt::Decl(other)));
                }
            }
        }
        ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDefaultDecl(exp)) => {
            let span = exp.span;
            match exp.decl {
                ast::DefaultDecl::TsInterfaceDecl(_) => {}
                ast::DefaultDecl::Fn(f) => {
                    if f.function.body.is_none() {
                        return;
                    }
                    if let Some(ident) = f.ident {
                        let name = ident.sym.to_string();
                        out.push(ast::ModuleItem::Stmt(ast::Stmt::Decl(ast::Decl::Fn(
                            ast::FnDecl {
                                ident,
                                declare: false,
                                function: f.function,
                            },
                        ))));
                        if emit_exports {
                            out.push(ast::ModuleItem::Stmt(make_export_assign(
                                "default",
                                make_ident_expr(&name, span),
                                span,
                            )));
                        }
                    } else if emit_exports {
                        out.push(ast::ModuleItem::Stmt(make_export_assign(
                            "default",
                            ast::Expr::Fn(f),
                            span,
                        )));
                    }
                }
                ast::DefaultDecl::Class(c) => {
                    if let Some(ident) = c.ident {
                        let name = ident.sym.to_string();
                        out.push(ast::ModuleItem::Stmt(ast::Stmt::Decl(ast::Decl::Class(
                            ast::ClassDecl {
                                ident,
                                declare: false,
                                class: c.class,
                            },
                        ))));
                        if emit_exports {
                            out.push(ast::ModuleItem::Stmt(make_export_assign(
                                "default",
                                make_ident_expr(&name, span),
                                span,
                            )));
                        }
                    } else if emit_exports {
                        out.push(ast::ModuleItem::Stmt(make_export_assign(
                            "default",
                            ast::Expr::Class(c),
                            span,
                        )));
                    }
                }
            }
        }
        ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportDefaultExpr(exp)) => {
            if emit_exports {
                out.push(ast::ModuleItem::Stmt(make_export_assign(
                    "default",
                    *exp.expr,
                    exp.span,
                )));
            } else {
                out.push(ast::ModuleItem::Stmt(ast::Stmt::Expr(ast::ExprStmt {
                    span: exp.span,
                    expr: exp.expr,
                })));
            }
        }
        ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportNamed(named)) => {
            if named.type_only || named.src.is_some() {
                if named.type_only {
                    return;
                }
                // Re-exports from external files are not supported (keep error downstream).
                out.push(ast::ModuleItem::ModuleDecl(ast::ModuleDecl::ExportNamed(
                    named,
                )));
                return;
            }
            for spec in named.specifiers {
                if let ast::ExportSpecifier::Named(n) = spec {
                    if n.is_type_only {
                        continue;
                    }
                    if emit_exports
                        && let ast::ModuleExportName::Ident(orig) = n.orig
                    {
                        let exported_name = match n.exported {
                            Some(ast::ModuleExportName::Ident(e)) => e.sym.to_string(),
                            Some(ast::ModuleExportName::Str(s)) => {
                                s.value.to_string_lossy().into_owned()
                            }
                            None => orig.sym.to_string(),
                        };
                        out.push(ast::ModuleItem::Stmt(make_export_assign(
                            &exported_name,
                            ast::Expr::Ident(orig),
                            n.span,
                        )));
                    }
                }
            }
        }
        ast::ModuleItem::ModuleDecl(ast::ModuleDecl::TsExportAssignment(exp)) => {
            if emit_exports {
                out.push(ast::ModuleItem::Stmt(ast::Stmt::Expr(ast::ExprStmt {
                    span: exp.span,
                    expr: Box::new(ast::Expr::Assign(ast::AssignExpr {
                        span: exp.span,
                        op: ast::AssignOp::Assign,
                        left: ast::AssignTarget::Simple(ast::SimpleAssignTarget::Member(
                            ast::MemberExpr {
                                span: exp.span,
                                obj: Box::new(make_ident_expr("module", exp.span)),
                                prop: ast::MemberProp::Ident(ast::IdentName::new(
                                    "exports".into(),
                                    exp.span,
                                )),
                            },
                        )),
                        right: exp.expr,
                    })),
                })));
            }
        }
        ast::ModuleItem::Stmt(stmt) => {
            if let Some(lowered) = lower_stmt_decl(stmt) {
                out.push(ast::ModuleItem::Stmt(lowered));
            }
        }
        other => out.push(other),
    }
}

fn lower_stmt_decl(stmt: ast::Stmt) -> Option<ast::Stmt> {
    match stmt {
        ast::Stmt::Decl(ast::Decl::TsInterface(_) | ast::Decl::TsTypeAlias(_)) => None,
        ast::Stmt::Decl(ast::Decl::Fn(f)) if f.declare || f.function.body.is_none() => None,
        ast::Stmt::Decl(ast::Decl::Var(v)) if v.declare => None,
        ast::Stmt::Decl(ast::Decl::Class(c)) if c.declare => None,
        ast::Stmt::Decl(ast::Decl::TsEnum(e)) => {
            if e.declare {
                None
            } else {
                Some(lower_enum_decl(*e))
            }
        }
        ast::Stmt::Decl(ast::Decl::TsModule(m)) => {
            if m.declare {
                None
            } else {
                lower_namespace_decl(*m).map(|(_, s)| s)
            }
        }
        other => Some(other),
    }
}

/// Lower `enum Foo { A, B = 5, C, D = "x" }` to an immediately-invoked closure
/// initializing an object with auto-incrementing numeric members (with reverse
/// mapping, matching TypeScript) and string members.
fn lower_enum_decl(decl: ast::TsEnumDecl) -> ast::Stmt {
    let span = decl.span;
    let obj_name = "__ts_enum";
    let mut stmts: Vec<ast::Stmt> = Vec::with_capacity(decl.members.len() + 2);
    // const __ts_enum = {};
    stmts.push(make_const_decl(
        obj_name,
        ast::Expr::Object(ast::ObjectLit {
            span,
            props: Vec::new(),
        }),
        span,
    ));

    let mut next_num: Option<f64> = Some(0.0);
    for member in decl.members {
        let mspan = member.span;
        let key_str = match member.id {
            ast::TsEnumMemberId::Ident(i) => i.sym.to_string(),
            ast::TsEnumMemberId::Str(s) => s.value.to_string_lossy().into_owned(),
        };
        let (val_expr, is_numeric) = match member.init {
            Some(init) => {
                if let Some(n) = eval_const_number(&init) {
                    next_num = Some(n + 1.0);
                    (*init, true)
                } else if matches!(&*init, ast::Expr::Lit(ast::Lit::Str(_)) | ast::Expr::Tpl(_)) {
                    next_num = None;
                    (*init, false)
                } else {
                    next_num = None;
                    (*init, false)
                }
            }
            None => {
                let n = next_num.unwrap_or(0.0);
                next_num = Some(n + 1.0);
                (make_number_expr(n, mspan), true)
            }
        };

        let key_lit = make_str_expr(&key_str, mspan);
        let forward_assign = ast::Expr::Assign(ast::AssignExpr {
            span: mspan,
            op: ast::AssignOp::Assign,
            left: ast::AssignTarget::Simple(ast::SimpleAssignTarget::Member(ast::MemberExpr {
                span: mspan,
                obj: Box::new(make_ident_expr(obj_name, mspan)),
                prop: ast::MemberProp::Computed(ast::ComputedPropName {
                    span: mspan,
                    expr: Box::new(key_lit.clone()),
                }),
            })),
            right: Box::new(val_expr),
        });

        let expr = if is_numeric {
            // __ts_enum[__ts_enum["Key"] = val] = "Key";
            ast::Expr::Assign(ast::AssignExpr {
                span: mspan,
                op: ast::AssignOp::Assign,
                left: ast::AssignTarget::Simple(ast::SimpleAssignTarget::Member(ast::MemberExpr {
                    span: mspan,
                    obj: Box::new(make_ident_expr(obj_name, mspan)),
                    prop: ast::MemberProp::Computed(ast::ComputedPropName {
                        span: mspan,
                        expr: Box::new(forward_assign),
                    }),
                })),
                right: Box::new(key_lit),
            })
        } else {
            forward_assign
        };
        stmts.push(ast::Stmt::Expr(ast::ExprStmt {
            span: mspan,
            expr: Box::new(expr),
        }));
    }

    stmts.push(ast::Stmt::Return(ast::ReturnStmt {
        span,
        arg: Some(Box::new(make_ident_expr(obj_name, span))),
    }));

    let iife = make_iife(stmts, span);
    make_const_decl(&decl.id.sym, iife, span)
}

/// Lower simple `namespace Foo { export const x = 1; export function f() {} }`
/// into `const Foo = (() => { const exports = {}; ... return exports; })();`.
fn lower_namespace_decl(decl: ast::TsModuleDecl) -> Option<(String, ast::Stmt)> {
    if decl.declare || decl.global {
        return None;
    }
    let ast::TsModuleName::Ident(id) = decl.id else {
        return None;
    };
    let Some(body) = decl.body else {
        return None;
    };
    let span = decl.span;
    let name = id.sym.to_string();
    let mut stmts = vec![make_const_decl(
        "exports",
        ast::Expr::Object(ast::ObjectLit {
            span,
            props: Vec::new(),
        }),
        span,
    )];
    match body {
        ast::TsNamespaceBody::TsModuleBlock(block) => {
            let mut lowered = Vec::new();
            for item in block.body {
                lower_module_item(item, true, &mut lowered);
            }
            for item in lowered {
                if let ast::ModuleItem::Stmt(s) = item {
                    stmts.push(s);
                }
            }
        }
        ast::TsNamespaceBody::TsNamespaceDecl(nested) => {
            let inner = ast::TsModuleDecl {
                span: nested.span,
                declare: nested.declare,
                global: nested.global,
                namespace: true,
                id: ast::TsModuleName::Ident(nested.id),
                body: Some(*nested.body),
            };
            if let Some((inner_name, inner_stmt)) = lower_namespace_decl(inner) {
                stmts.push(inner_stmt);
                stmts.push(make_export_assign(
                    &inner_name,
                    make_ident_expr(&inner_name, nested.span),
                    nested.span,
                ));
            }
        }
    }
    stmts.push(ast::Stmt::Return(ast::ReturnStmt {
        span,
        arg: Some(Box::new(make_ident_expr("exports", span))),
    }));
    let iife = make_iife(stmts, span);
    Some((name.clone(), make_const_decl(&name, iife, span)))
}

struct TsStripper;

impl VisitMut for TsStripper {
    fn visit_mut_stmts(&mut self, stmts: &mut Vec<ast::Stmt>) {
        let old = std::mem::take(stmts);
        for s in old {
            if let Some(mut kept) = lower_stmt_decl(s) {
                kept.visit_mut_with(self);
                stmts.push(kept);
            }
        }
    }

    fn visit_mut_class(&mut self, class: &mut ast::Class) {
        class.type_params = None;
        class.super_type_params = None;
        class.implements.clear();
        class.is_abstract = false;

        let is_derived = class.super_class.is_some();
        let old_members = std::mem::take(&mut class.body);
        let mut new_members = Vec::with_capacity(old_members.len());
        for member in old_members {
            match member {
                ast::ClassMember::TsIndexSignature(_) => continue,
                ast::ClassMember::Method(mut m) => {
                    if m.is_abstract || m.function.body.is_none() {
                        continue;
                    }
                    m.accessibility = None;
                    m.is_abstract = false;
                    m.is_optional = false;
                    m.is_override = false;
                    m.visit_mut_with(self);
                    new_members.push(ast::ClassMember::Method(m));
                }
                ast::ClassMember::PrivateMethod(mut m) => {
                    if m.is_abstract || m.function.body.is_none() {
                        continue;
                    }
                    m.accessibility = None;
                    m.is_abstract = false;
                    m.is_optional = false;
                    m.is_override = false;
                    m.visit_mut_with(self);
                    new_members.push(ast::ClassMember::PrivateMethod(m));
                }
                ast::ClassMember::ClassProp(mut p) => {
                    if p.declare || p.is_abstract {
                        continue;
                    }
                    p.type_ann = None;
                    p.accessibility = None;
                    p.is_abstract = false;
                    p.is_optional = false;
                    p.is_override = false;
                    p.readonly = false;
                    p.definite = false;
                    p.visit_mut_with(self);
                    new_members.push(ast::ClassMember::ClassProp(p));
                }
                ast::ClassMember::PrivateProp(mut p) => {
                    p.type_ann = None;
                    p.accessibility = None;
                    p.is_optional = false;
                    p.is_override = false;
                    p.readonly = false;
                    p.definite = false;
                    p.visit_mut_with(self);
                    new_members.push(ast::ClassMember::PrivateProp(p));
                }
                ast::ClassMember::Constructor(mut c) => {
                    if c.body.is_none() {
                        continue;
                    }
                    c.accessibility = None;
                    c.is_optional = false;
                    let mut param_props: Vec<(String, Span)> = Vec::new();
                    let old_params = std::mem::take(&mut c.params);
                    let mut new_params = Vec::with_capacity(old_params.len());
                    for param in old_params {
                        match param {
                            ast::ParamOrTsParamProp::Param(p) => {
                                new_params.push(ast::ParamOrTsParamProp::Param(p));
                            }
                            ast::ParamOrTsParamProp::TsParamProp(prop) => {
                                let pspan = prop.span;
                                let pat = match prop.param {
                                    ast::TsParamPropParam::Ident(binding) => {
                                        param_props.push((binding.id.sym.to_string(), pspan));
                                        ast::Pat::Ident(binding)
                                    }
                                    ast::TsParamPropParam::Assign(assign) => {
                                        if let ast::Pat::Ident(ref b) = *assign.left {
                                            param_props.push((b.id.sym.to_string(), pspan));
                                        }
                                        ast::Pat::Assign(assign)
                                    }
                                };
                                new_params.push(ast::ParamOrTsParamProp::Param(ast::Param {
                                    span: pspan,
                                    decorators: Vec::new(),
                                    pat,
                                }));
                            }
                        }
                    }
                    c.params = new_params;
                    if !param_props.is_empty()
                        && let Some(body) = c.body.as_mut()
                    {
                        let assigns: Vec<ast::Stmt> = param_props
                            .into_iter()
                            .map(|(name, pspan)| make_this_prop_assign(&name, pspan))
                            .collect();
                        let insert_at = if is_derived {
                            find_super_call_stmt_index(&body.stmts)
                                .map(|i| i + 1)
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        body.stmts.splice(insert_at..insert_at, assigns);
                    }
                    c.visit_mut_with(self);
                    new_members.push(ast::ClassMember::Constructor(c));
                }
                mut other => {
                    other.visit_mut_with(self);
                    new_members.push(other);
                }
            }
        }
        class.body = new_members;
        if let Some(super_class) = class.super_class.as_mut() {
            super_class.visit_mut_with(self);
        }
    }

    fn visit_mut_function(&mut self, f: &mut ast::Function) {
        f.type_params = None;
        f.return_type = None;
        // Drop TypeScript's fake `this: SomeType` first parameter.
        if let Some(first) = f.params.first()
            && let ast::Pat::Ident(id) = &first.pat
            && id.id.sym.as_ref() == "this"
        {
            f.params.remove(0);
        }
        f.visit_mut_children_with(self);
    }

    fn visit_mut_arrow_expr(&mut self, arrow: &mut ast::ArrowExpr) {
        arrow.type_params = None;
        arrow.return_type = None;
        arrow.visit_mut_children_with(self);
    }

    fn visit_mut_pat(&mut self, pat: &mut ast::Pat) {
        match pat {
            ast::Pat::Ident(id) => {
                id.type_ann = None;
                id.id.optional = false;
            }
            ast::Pat::Array(a) => {
                a.type_ann = None;
                a.optional = false;
            }
            ast::Pat::Object(o) => {
                o.type_ann = None;
                o.optional = false;
            }
            ast::Pat::Rest(r) => {
                r.type_ann = None;
            }
            _ => {}
        }
        pat.visit_mut_children_with(self);
    }

    fn visit_mut_call_expr(&mut self, call: &mut ast::CallExpr) {
        call.type_args = None;
        call.visit_mut_children_with(self);
    }

    fn visit_mut_new_expr(&mut self, new_expr: &mut ast::NewExpr) {
        new_expr.type_args = None;
        new_expr.visit_mut_children_with(self);
    }

    fn visit_mut_tagged_tpl(&mut self, tpl: &mut ast::TaggedTpl) {
        tpl.type_params = None;
        tpl.visit_mut_children_with(self);
    }

    fn visit_mut_expr(&mut self, expr: &mut ast::Expr) {
        expr.visit_mut_children_with(self);
        loop {
            let unwrapped = match std::mem::replace(
                expr,
                ast::Expr::Invalid(ast::Invalid { span: DUMMY_SP }),
            ) {
                ast::Expr::TsAs(n) => Ok(*n.expr),
                ast::Expr::TsSatisfies(n) => Ok(*n.expr),
                ast::Expr::TsNonNull(n) => Ok(*n.expr),
                ast::Expr::TsTypeAssertion(n) => Ok(*n.expr),
                ast::Expr::TsConstAssertion(n) => Ok(*n.expr),
                ast::Expr::TsInstantiation(n) => Ok(*n.expr),
                other => Err(other),
            };
            match unwrapped {
                Ok(inner) => *expr = inner,
                Err(original) => {
                    *expr = original;
                    break;
                }
            }
        }
    }

    fn visit_mut_simple_assign_target(&mut self, target: &mut ast::SimpleAssignTarget) {
        target.visit_mut_children_with(self);
        loop {
            let unwrapped_expr = match target {
                ast::SimpleAssignTarget::Paren(p) => Some(*p.expr.clone()),
                ast::SimpleAssignTarget::TsAs(n) => Some(*n.expr.clone()),
                ast::SimpleAssignTarget::TsSatisfies(n) => Some(*n.expr.clone()),
                ast::SimpleAssignTarget::TsNonNull(n) => Some(*n.expr.clone()),
                ast::SimpleAssignTarget::TsTypeAssertion(n) => Some(*n.expr.clone()),
                ast::SimpleAssignTarget::TsInstantiation(n) => Some(*n.expr.clone()),
                _ => None,
            };
            let Some(mut inner) = unwrapped_expr else {
                break;
            };
            self.visit_mut_expr(&mut inner);
            if let Some(simple) = expr_to_simple_assign_target(inner) {
                *target = simple;
            } else {
                break;
            }
        }
    }
}

fn expr_to_simple_assign_target(expr: ast::Expr) -> Option<ast::SimpleAssignTarget> {
    match expr {
        ast::Expr::Ident(i) => Some(ast::SimpleAssignTarget::Ident(ast::BindingIdent {
            id: i,
            type_ann: None,
        })),
        ast::Expr::Member(m) => Some(ast::SimpleAssignTarget::Member(m)),
        ast::Expr::SuperProp(s) => Some(ast::SimpleAssignTarget::SuperProp(s)),
        ast::Expr::Paren(p) => expr_to_simple_assign_target(*p.expr),
        ast::Expr::OptChain(o) => Some(ast::SimpleAssignTarget::OptChain(o)),
        _ => None,
    }
}

fn find_super_call_stmt_index(stmts: &[ast::Stmt]) -> Option<usize> {
    struct HasSuper(bool);
    impl Visit for HasSuper {
        fn visit_call_expr(&mut self, n: &ast::CallExpr) {
            if matches!(n.callee, ast::Callee::Super(_)) {
                self.0 = true;
            }
            n.visit_children_with(self);
        }
        fn visit_function(&mut self, _: &ast::Function) {}
        fn visit_arrow_expr(&mut self, _: &ast::ArrowExpr) {}
        fn visit_class(&mut self, _: &ast::Class) {}
    }
    stmts.iter().position(|s| {
        let mut v = HasSuper(false);
        s.visit_with(&mut v);
        v.0
    })
}

fn eval_const_number(expr: &ast::Expr) -> Option<f64> {
    match expr {
        ast::Expr::Lit(ast::Lit::Num(n)) => Some(n.value),
        ast::Expr::Paren(p) => eval_const_number(&p.expr),
        ast::Expr::Unary(u) if u.op == ast::UnaryOp::Minus => eval_const_number(&u.arg).map(|n| -n),
        ast::Expr::Unary(u) if u.op == ast::UnaryOp::Plus => eval_const_number(&u.arg),
        _ => None,
    }
}

fn collect_pat_ident_names(pat: &ast::Pat, out: &mut std::collections::BTreeSet<String>) {
    match pat {
        ast::Pat::Ident(i) => {
            out.insert(i.id.sym.to_string());
        }
        ast::Pat::Array(a) => {
            for e in a.elems.iter().flatten() {
                collect_pat_ident_names(e, out);
            }
        }
        ast::Pat::Object(o) => {
            for p in &o.props {
                match p {
                    ast::ObjectPatProp::KeyValue(kv) => collect_pat_ident_names(&kv.value, out),
                    ast::ObjectPatProp::Assign(a) => {
                        out.insert(a.key.id.sym.to_string());
                    }
                    ast::ObjectPatProp::Rest(r) => collect_pat_ident_names(&r.arg, out),
                }
            }
        }
        ast::Pat::Assign(a) => collect_pat_ident_names(&a.left, out),
        ast::Pat::Rest(r) => collect_pat_ident_names(&r.arg, out),
        _ => {}
    }
}

fn make_ident_expr(name: &str, span: Span) -> ast::Expr {
    ast::Expr::Ident(ast::Ident::new_no_ctxt(name.into(), span))
}

fn make_str_expr(value: &str, span: Span) -> ast::Expr {
    ast::Expr::Lit(ast::Lit::Str(ast::Str {
        span,
        value: value.into(),
        raw: None,
    }))
}

fn make_number_expr(value: f64, span: Span) -> ast::Expr {
    if value < 0.0 {
        ast::Expr::Unary(ast::UnaryExpr {
            span,
            op: ast::UnaryOp::Minus,
            arg: Box::new(ast::Expr::Lit(ast::Lit::Num(ast::Number {
                span,
                value: -value,
                raw: None,
            }))),
        })
    } else {
        ast::Expr::Lit(ast::Lit::Num(ast::Number {
            span,
            value,
            raw: None,
        }))
    }
}

fn make_const_decl(name: &str, init: ast::Expr, span: Span) -> ast::Stmt {
    ast::Stmt::Decl(ast::Decl::Var(Box::new(ast::VarDecl {
        span,
        ctxt: Default::default(),
        kind: ast::VarDeclKind::Const,
        declare: false,
        decls: vec![ast::VarDeclarator {
            span,
            name: ast::Pat::Ident(ast::BindingIdent {
                id: ast::Ident::new_no_ctxt(name.into(), span),
                type_ann: None,
            }),
            init: Some(Box::new(init)),
            definite: false,
        }],
    })))
}

fn make_export_assign(prop: &str, value: ast::Expr, span: Span) -> ast::Stmt {
    ast::Stmt::Expr(ast::ExprStmt {
        span,
        expr: Box::new(ast::Expr::Assign(ast::AssignExpr {
            span,
            op: ast::AssignOp::Assign,
            left: ast::AssignTarget::Simple(ast::SimpleAssignTarget::Member(ast::MemberExpr {
                span,
                obj: Box::new(make_ident_expr("exports", span)),
                prop: ast::MemberProp::Computed(ast::ComputedPropName {
                    span,
                    expr: Box::new(make_str_expr(prop, span)),
                }),
            })),
            right: Box::new(value),
        })),
    })
}

fn make_this_prop_assign(name: &str, span: Span) -> ast::Stmt {
    ast::Stmt::Expr(ast::ExprStmt {
        span,
        expr: Box::new(ast::Expr::Assign(ast::AssignExpr {
            span,
            op: ast::AssignOp::Assign,
            left: ast::AssignTarget::Simple(ast::SimpleAssignTarget::Member(ast::MemberExpr {
                span,
                obj: Box::new(ast::Expr::This(ast::ThisExpr { span })),
                prop: ast::MemberProp::Ident(ast::IdentName::new(name.into(), span)),
            })),
            right: Box::new(make_ident_expr(name, span)),
        })),
    })
}

fn make_iife(stmts: Vec<ast::Stmt>, span: Span) -> ast::Expr {
    let arrow = ast::Expr::Arrow(ast::ArrowExpr {
        span,
        ctxt: Default::default(),
        params: Vec::new(),
        body: Box::new(ast::BlockStmtOrExpr::BlockStmt(ast::BlockStmt {
            span,
            ctxt: Default::default(),
            stmts,
        })),
        is_async: false,
        is_generator: false,
        type_params: None,
        return_type: None,
    });
    ast::Expr::Call(ast::CallExpr {
        span,
        ctxt: Default::default(),
        callee: ast::Callee::Expr(Box::new(ast::Expr::Paren(ast::ParenExpr {
            span,
            expr: Box::new(arrow),
        }))),
        args: Vec::new(),
        type_args: None,
    })
}
