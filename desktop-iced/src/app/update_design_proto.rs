//! Elm update handlers for Lanhu UI Prototyping, Redline Inspect Mode,
//! Dev Handoff (CSS/Tailwind/Iced copy & 1x/2x/3x slice export), and Click-Through Preview.

use crate::QuickAgentApp;
use crate::kernel::{strip_verbatim_prefix, unique_destination_path, workspace_basename};
use crate::state::{
    DesignInspectorTab, DesignMessage, DesignWorkspaceMode, HandoffCodeLang, Message,
};
use iced::Task;
use rust_design::{
    DropShadow, PrdAnnotation, PrototypeLink, UiScreen, apply_theme_variant,
    export_interactive_html_prototype, export_layer_slice_png, export_layer_slice_svg,
    extract_design_tokens, generate_css_snippet_with_unit, generate_css_tokens, generate_design_md,
    generate_iced_snippet, generate_semantic_screen_code, generate_tailwind_snippet_with_unit,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn proto_uid(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}_{:x}", nanos & 0xFFFF_FFFF)
}

fn sanitize_slice_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || ('\u{4e00}'..='\u{9fff}').contains(&c)
            {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "slice".to_string()
    } else {
        trimmed.to_string()
    }
}

impl QuickAgentApp {
    pub(super) fn handle_design_proto_message(&mut self, msg: DesignMessage) -> Task<Message> {
        use DesignMessage::*;
        match msg {
            SetWorkspaceMode(mode) => {
                let st = &mut self.state.design_studio;
                st.workspace_mode = mode;
                st.hovered_inspect_id = None;
                match mode {
                    DesignWorkspaceMode::Design => {
                        st.notice = Some("已切回「设计模式」".into());
                    }
                    DesignWorkspaceMode::Inspect => {
                        st.show_inspector = true;
                        st.inspector_tab = DesignInspectorTab::Handoff;
                        st.notice = Some(
                            "进入「蓝湖标注模式」：点击元素查参数/代码/切图，悬停其他图层显示红线间距"
                                .into(),
                        );
                    }
                    DesignWorkspaceMode::Preview => {
                        st.preview_history.clear();
                        let screens = st.doc.effective_screens();
                        let target = st
                            .active_screen_id
                            .clone()
                            .filter(|id| screens.iter().any(|s| s.id == *id))
                            .or_else(|| screens.first().map(|s| s.id.clone()));
                        if let Some(id) = target {
                            st.active_screen_id = Some(id.clone());
                            if let Some(scr) = screens.iter().find(|s| s.id == id) {
                                st.focus_doc_center = Some(scr.center());
                                st.pan = [0.0, 0.0];
                                st.zoom = 0.92;
                            }
                        }
                        st.show_inspector = true;
                        st.inspector_tab = DesignInspectorTab::Handoff;
                        st.notice =
                            Some("进入「交互演示模式」：直接点击蓝框热点即可跳转页面".into());
                    }
                }
                st.canvas_revision = st.canvas_revision.wrapping_add(1);
                Task::none()
            }
            SetHandoffCodeLang(lang) => {
                self.state.design_studio.handoff_lang = lang;
                Task::none()
            }
            CopyHandoffCode => {
                let st = &mut self.state.design_studio;
                let Some(node) = st.selected_node() else {
                    st.notice = Some("请先选中一个元素再复制样式代码".into());
                    return Task::none();
                };
                let scr = st.doc.screen_for_node(node);
                let code = match st.handoff_lang {
                    HandoffCodeLang::Css => generate_css_snippet_with_unit(
                        node,
                        [scr.x, scr.y],
                        st.handoff_unit,
                        scr.width,
                    ),
                    HandoffCodeLang::Tailwind => generate_tailwind_snippet_with_unit(
                        node,
                        [scr.x, scr.y],
                        st.handoff_unit,
                        scr.width,
                    ),
                    HandoffCodeLang::Iced => generate_iced_snippet(node, [scr.x, scr.y]),
                };
                let lang_name = st.handoff_lang.label();
                let unit_name = st.handoff_unit.label();
                st.notice = Some(format!("已复制「{}」的 {lang_name} ({unit_name}) 代码", node.name));
                iced::clipboard::write(code)
            }
            ExportSelectedSlicePng(scale) => {
                let Some(node) = self.state.design_studio.selected_node().cloned() else {
                    self.state.design_studio.notice = Some("请先选中一个图层再导出切图".into());
                    return Task::none();
                };
                let doc = self.state.design_studio.doc.clone();
                let base = sanitize_slice_name(&node.name);
                let suffix = if scale >= 2.9 {
                    "@3x.png"
                } else if scale >= 1.9 {
                    "@2x.png"
                } else {
                    ".png"
                };
                let filename = format!("{base}{suffix}");
                let target_dir = self.state.effective_download_dir();
                let res = export_layer_slice_png(&doc, &node.id, scale).and_then(|bytes| {
                    std::fs::create_dir_all(&target_dir)?;
                    let dst = unique_destination_path(&target_dir, &filename);
                    std::fs::write(&dst, &bytes)?;
                    Ok(dst)
                });
                match res {
                    Ok(saved) => {
                        let clean = strip_verbatim_prefix(&saved.to_string_lossy());
                        let name = workspace_basename(&clean);
                        let dir_label = workspace_basename(&target_dir.to_string_lossy());
                        self.state.design_studio.notice =
                            Some(format!("切图已导出：{dir_label}/{name}"));
                        self.notify_toast_with_dir(
                            format!("切图已导出至 {dir_label}/{name}"),
                            target_dir,
                        )
                    }
                    Err(e) => {
                        self.state.design_studio.error = Some(format!("导出切图失败：{e:#}"));
                        Task::none()
                    }
                }
            }
            ExportSelectedSliceSvg => {
                let Some(node) = self.state.design_studio.selected_node().cloned() else {
                    self.state.design_studio.notice = Some("请先选中一个图层再导出 SVG 切图".into());
                    return Task::none();
                };
                let doc = self.state.design_studio.doc.clone();
                let filename = format!("{}.svg", sanitize_slice_name(&node.name));
                let target_dir = self.state.effective_download_dir();
                let res = export_layer_slice_svg(&doc, &node.id).and_then(|svg| {
                    std::fs::create_dir_all(&target_dir)?;
                    let dst = unique_destination_path(&target_dir, &filename);
                    std::fs::write(&dst, svg.as_bytes())?;
                    Ok(dst)
                });
                match res {
                    Ok(saved) => {
                        let clean = strip_verbatim_prefix(&saved.to_string_lossy());
                        let name = workspace_basename(&clean);
                        let dir_label = workspace_basename(&target_dir.to_string_lossy());
                        self.state.design_studio.notice =
                            Some(format!("SVG 切图已导出：{dir_label}/{name}"));
                        self.notify_toast_with_dir(
                            format!("SVG 切图已导出至 {dir_label}/{name}"),
                            target_dir,
                        )
                    }
                    Err(e) => {
                        self.state.design_studio.error = Some(format!("导出 SVG 切图失败：{e:#}"));
                        Task::none()
                    }
                }
            }
            ExportPrototypeHtml => {
                let doc = self.state.design_studio.doc.clone();
                let base_name = self
                    .state
                    .design_studio
                    .display_title()
                    .trim_end_matches(".svg")
                    .trim_end_matches(".qdesign")
                    .to_owned();
                let filename = format!("{}_prototype.html", sanitize_slice_name(&base_name));
                let target_dir = self.state.effective_download_dir();
                let html = export_interactive_html_prototype(&doc);
                let res = std::fs::create_dir_all(&target_dir).and_then(|_| {
                    let dst = unique_destination_path(&target_dir, &filename);
                    std::fs::write(&dst, html.as_bytes())?;
                    Ok(dst)
                });
                match res {
                    Ok(saved) => {
                        let clean = strip_verbatim_prefix(&saved.to_string_lossy());
                        let name = workspace_basename(&clean);
                        let dir_label = workspace_basename(&target_dir.to_string_lossy());
                        self.state.design_studio.notice =
                            Some(format!("交互原型 HTML 已导出：{dir_label}/{name}"));
                        self.notify_toast_with_dir(
                            format!("已导出离线交互原型 {dir_label}/{name}"),
                            target_dir,
                        )
                    }
                    Err(e) => {
                        self.state.design_studio.error = Some(format!("导出交互 HTML 失败：{e}"));
                        Task::none()
                    }
                }
            }
            ProtoAddScreen => {
                let st = &mut self.state.design_studio;
                st.push_undo();
                if st.doc.screens.is_empty() {
                    st.doc.screens.push(UiScreen {
                        id: "screen_1".into(),
                        name: if st.doc.artboard.name.trim().is_empty() {
                            "01 主页面".into()
                        } else {
                            st.doc.artboard.name.clone()
                        },
                        x: 0.0,
                        y: 0.0,
                        width: st.doc.artboard.width,
                        height: st.doc.artboard.height,
                        background: st.doc.artboard.background,
                        description: String::new(),
                    });
                }
                let idx = st.doc.screens.len() + 1;
                let max_x = st
                    .doc
                    .screens
                    .iter()
                    .map(|s| s.x + s.width)
                    .fold(0.0f32, f32::max);
                let width = st.doc.artboard.width.max(390.0);
                let height = st.doc.artboard.height.max(844.0);
                let new_screen = UiScreen {
                    id: format!("screen_{idx}"),
                    name: format!("{idx:02} 新页面"),
                    x: max_x + 80.0,
                    y: 0.0,
                    width,
                    height,
                    background: st.doc.artboard.background,
                    description: String::new(),
                };
                let center = new_screen.center();
                let id = new_screen.id.clone();
                let name = new_screen.name.clone();
                st.doc.screens.push(new_screen);
                st.active_screen_id = Some(id);
                st.focus_doc_center = Some(center);
                st.pan = [0.0, 0.0];
                st.mark_changed(false);
                st.notice = Some(format!("已新建页面「{name}」"));
                Task::none()
            }
            ProtoFocusScreen(screen_id) => {
                let st = &mut self.state.design_studio;
                let screens = st.doc.effective_screens();
                if let Some(scr) = screens.iter().find(|s| s.id == screen_id) {
                    st.active_screen_id = Some(scr.id.clone());
                    st.focus_doc_center = Some(scr.center());
                    st.pan = [0.0, 0.0];
                    st.canvas_revision = st.canvas_revision.wrapping_add(1);
                    st.notice = Some(format!("已定位至页面「{}」", scr.name));
                }
                Task::none()
            }
            ProtoNavigateTo(target_screen_id) => {
                let st = &mut self.state.design_studio;
                let screens = st.doc.effective_screens();
                if let Some(dst) = screens.iter().find(|s| s.id == target_screen_id) {
                    if let Some(cur) = st.active_screen_id.clone()
                        && cur != target_screen_id
                    {
                        st.preview_history.push(cur);
                    }
                    st.active_screen_id = Some(dst.id.clone());
                    st.focus_doc_center = Some(dst.center());
                    st.pan = [0.0, 0.0];
                    st.hovered_inspect_id = None;
                    st.canvas_revision = st.canvas_revision.wrapping_add(1);
                    st.notice = Some(format!("已跳转 → {}", dst.name));
                }
                Task::none()
            }
            ProtoPreviewBack => {
                let st = &mut self.state.design_studio;
                if let Some(prev_id) = st.preview_history.pop() {
                    let screens = st.doc.effective_screens();
                    if let Some(scr) = screens.iter().find(|s| s.id == prev_id) {
                        st.active_screen_id = Some(scr.id.clone());
                        st.focus_doc_center = Some(scr.center());
                        st.pan = [0.0, 0.0];
                        st.hovered_inspect_id = None;
                        st.canvas_revision = st.canvas_revision.wrapping_add(1);
                        st.notice = Some(format!("已返回 ← {}", scr.name));
                    }
                }
                Task::none()
            }
            ProtoToggleLinks => {
                let st = &mut self.state.design_studio;
                st.show_proto_links = !st.show_proto_links;
                st.canvas_revision = st.canvas_revision.wrapping_add(1);
                Task::none()
            }
            ProtoTogglePrdPins => {
                let st = &mut self.state.design_studio;
                st.show_prd_pins = !st.show_prd_pins;
                st.canvas_revision = st.canvas_revision.wrapping_add(1);
                Task::none()
            }
            ProtoToggleHotspots => {
                let st = &mut self.state.design_studio;
                st.show_preview_hotspots = !st.show_preview_hotspots;
                st.canvas_revision = st.canvas_revision.wrapping_add(1);
                Task::none()
            }
            ProtoBindLink {
                source_layer_id,
                target_screen_id,
                label,
            } => {
                let st = &mut self.state.design_studio;
                st.push_undo();
                st.doc.links.retain(|l| l.source_layer_id != source_layer_id);
                st.doc.links.push(PrototypeLink {
                    id: proto_uid("link"),
                    source_layer_id,
                    target_screen_id: target_screen_id.clone(),
                    label,
                    transition: "push".into(),
                });
                st.show_proto_links = true;
                st.mark_changed(false);
                st.notice = Some(format!("已绑定页面跳转 → {target_screen_id}"));
                Task::none()
            }
            ProtoRemoveLink(link_id) => {
                let st = &mut self.state.design_studio;
                st.push_undo();
                st.doc.links.retain(|l| l.id != link_id);
                st.mark_changed(false);
                st.notice = Some("已解除交互跳转连线".into());
                Task::none()
            }
            ProtoPrdTitleChanged(val) => {
                self.state.design_studio.new_prd_title = val;
                Task::none()
            }
            ProtoPrdBodyChanged(val) => {
                self.state.design_studio.new_prd_body = val;
                Task::none()
            }
            ProtoAddAnnotation => {
                let st = &mut self.state.design_studio;
                let title = st.new_prd_title.trim().to_string();
                if title.is_empty() {
                    st.notice = Some("请先输入 PRD 批注标题".into());
                    return Task::none();
                }
                let body = st.new_prd_body.trim().to_string();
                let (x, y, target_layer_id, screen_id) = if let Some(node) = st.selected_node() {
                    let [bx, by, bw, _] = node.bounds();
                    let sid = st.doc.screen_for_node(node).id;
                    (bx + bw - 6.0, by + 6.0, Some(node.id.clone()), Some(sid))
                } else {
                    let scr = st
                        .doc
                        .effective_screens()
                        .into_iter()
                        .next()
                        .unwrap();
                    (scr.x + 36.0, scr.y + 36.0, None, Some(scr.id))
                };
                st.push_undo();
                let number = st
                    .doc
                    .annotations
                    .iter()
                    .map(|a| a.number)
                    .max()
                    .unwrap_or(0)
                    + 1;
                st.doc.annotations.push(PrdAnnotation {
                    id: proto_uid("prd"),
                    number,
                    x,
                    y,
                    title,
                    body,
                    target_layer_id,
                    screen_id,
                });
                st.new_prd_title.clear();
                st.new_prd_body.clear();
                st.show_prd_pins = true;
                st.mark_changed(false);
                st.notice = Some(format!("已添加 PRD 批注 #{number}"));
                Task::none()
            }
            ProtoDeleteAnnotation(ann_id) => {
                let st = &mut self.state.design_studio;
                st.push_undo();
                st.doc.annotations.retain(|a| a.id != ann_id);
                st.mark_changed(false);
                st.notice = Some("已删除 PRD 批注".into());
                Task::none()
            }
            InspectHoverNode(id) => {
                let st = &mut self.state.design_studio;
                if st.hovered_inspect_id != id {
                    st.hovered_inspect_id = id;
                    st.canvas_revision = st.canvas_revision.wrapping_add(1);
                }
                Task::none()
            }
            SetHandoffUnit(unit) => {
                let st = &mut self.state.design_studio;
                st.handoff_unit = unit;
                st.canvas_revision = st.canvas_revision.wrapping_add(1);
                st.notice = Some(format!("已切换标注单位为 {}", unit.label()));
                Task::none()
            }
            ExportDesignMd => {
                let md = generate_design_md(&self.state.design_studio.doc);
                let target_dir = self.state.effective_download_dir();
                let res = std::fs::create_dir_all(&target_dir).and_then(|_| {
                    let dst = unique_destination_path(&target_dir, "DESIGN.md");
                    std::fs::write(&dst, md.as_bytes())?;
                    Ok(dst)
                });
                match res {
                    Ok(saved) => {
                        let clean = strip_verbatim_prefix(&saved.to_string_lossy());
                        let name = workspace_basename(&clean);
                        let dir_label = workspace_basename(&target_dir.to_string_lossy());
                        self.state.design_studio.notice =
                            Some(format!("已导出 Stitch 规范：{dir_label}/{name}"));
                        self.notify_toast_with_dir(
                            format!("已导出设计系统规范 {dir_label}/{name}"),
                            target_dir,
                        )
                    }
                    Err(e) => {
                        self.state.design_studio.error = Some(format!("导出 DESIGN.md 失败：{e}"));
                        Task::none()
                    }
                }
            }
            ExportDesignTokensCss => {
                let doc = &self.state.design_studio.doc;
                let unit = self.state.design_studio.handoff_unit;
                let sw = doc
                    .effective_screens()
                    .first()
                    .map(|s| s.width)
                    .unwrap_or(doc.artboard.width);
                let css = generate_css_tokens(&extract_design_tokens(doc), unit, sw);
                let target_dir = self.state.effective_download_dir();
                let res = std::fs::create_dir_all(&target_dir).and_then(|_| {
                    let dst = unique_destination_path(&target_dir, "design-tokens.css");
                    std::fs::write(&dst, css.as_bytes())?;
                    Ok(dst)
                });
                match res {
                    Ok(saved) => {
                        let clean = strip_verbatim_prefix(&saved.to_string_lossy());
                        let name = workspace_basename(&clean);
                        let dir_label = workspace_basename(&target_dir.to_string_lossy());
                        self.state.design_studio.notice =
                            Some(format!("已导出全局 Tokens：{dir_label}/{name}"));
                        self.notify_toast_with_dir(
                            format!("已导出全局 CSS 变量 {dir_label}/{name}"),
                            target_dir,
                        )
                    }
                    Err(e) => {
                        self.state.design_studio.error = Some(format!("导出 Tokens 失败：{e}"));
                        Task::none()
                    }
                }
            }
            ExportBatchSlices => {
                let doc = self.state.design_studio.doc.clone();
                let base = sanitize_slice_name(
                    self.state
                        .design_studio
                        .display_title()
                        .trim_end_matches(".svg")
                        .trim_end_matches(".qdesign"),
                );
                let out_dir = self
                    .state
                    .effective_download_dir()
                    .join(format!("{base}_slices"));
                if let Err(e) = std::fs::create_dir_all(&out_dir) {
                    self.state.design_studio.error = Some(format!("创建切图目录失败：{e}"));
                    return Task::none();
                }
                let mut count = 0usize;
                for (i, node) in doc.layers.iter().enumerate() {
                    if !node.visible || matches!(node.kind, rust_design::NodeKind::Text { .. }) {
                        continue;
                    }
                    if let Ok(bytes) = export_layer_slice_png(&doc, &node.id, 2.0) {
                        let fname = format!("{:02}_{}@2x.png", i + 1, sanitize_slice_name(&node.name));
                        if std::fs::write(out_dir.join(fname), &bytes).is_ok() {
                            count += 1;
                        }
                    }
                }
                let dir_label = workspace_basename(&out_dir.to_string_lossy());
                self.state.design_studio.notice =
                    Some(format!("已批量导出 {count} 张 @2x 透明切图 → {dir_label}/"));
                self.notify_toast_with_dir(
                    format!("批量导出 {count} 张 @2x 切图至 {dir_label}/"),
                    out_dir,
                )
            }
            ExportSemanticScreenCode(target) => {
                let st = &self.state.design_studio;
                let screens = st.doc.effective_screens();
                let screen = st
                    .active_screen_id
                    .as_deref()
                    .and_then(|id| screens.iter().find(|s| s.id == id))
                    .cloned()
                    .or_else(|| screens.into_iter().next())
                    .unwrap();
                let code = generate_semantic_screen_code(&st.doc, &screen, target);
                let filename = format!("{}.{}", sanitize_slice_name(&screen.id), target.ext());
                let target_dir = self.state.effective_download_dir();
                let res = std::fs::create_dir_all(&target_dir).and_then(|_| {
                    let dst = unique_destination_path(&target_dir, &filename);
                    std::fs::write(&dst, code.as_bytes())?;
                    Ok(dst)
                });
                match res {
                    Ok(saved) => {
                        let clean = strip_verbatim_prefix(&saved.to_string_lossy());
                        let name = workspace_basename(&clean);
                        let dir_label = workspace_basename(&target_dir.to_string_lossy());
                        self.state.design_studio.notice =
                            Some(format!("已导出全页语义代码：{dir_label}/{name}"));
                        self.notify_toast_with_dir(
                            format!("全页语义代码已导出至 {dir_label}/{name}"),
                            target_dir,
                        )
                    }
                    Err(e) => {
                        self.state.design_studio.error = Some(format!("导出全页代码失败：{e}"));
                        Task::none()
                    }
                }
            }
            ToggleProtoThemeVariant => {
                let st = &mut self.state.design_studio;
                st.push_undo();
                st.proto_dark_variant = !st.proto_dark_variant;
                let dark = st.proto_dark_variant;
                apply_theme_variant(&mut st.doc, dark);
                st.mark_changed(false);
                st.notice = Some(if dark {
                    "已一键切换为「暗黑主题变体」（Ctrl+Z 可还原）".into()
                } else {
                    "已一键切换为「浅色主题变体」（Ctrl+Z 可还原）".into()
                });
                Task::none()
            }
            ToggleSelectedShadow => {
                let st = &mut self.state.design_studio;
                let Some(sel_id) = st.selected_id.clone() else {
                    return Task::none();
                };
                st.push_undo();
                if let Some(node) = st.doc.find_node_mut(&sel_id) {
                    if node.shadow.is_some() {
                        node.shadow = None;
                        st.notice = Some("已移除图层投影".into());
                    } else {
                        node.shadow = Some(DropShadow::soft(8.0, 20.0, 42));
                        st.notice = Some("已添加柔和卡片投影".into());
                    }
                }
                st.mark_changed(false);
                Task::none()
            }
            ProtoMoveScreen {
                screen_id,
                dx,
                dy,
                commit_undo,
            } => {
                let st = &mut self.state.design_studio;
                if commit_undo {
                    st.push_undo();
                }
                if let Some(scr_idx) = st.doc.screens.iter().position(|s| s.id == screen_id) {
                    let old_screen = st.doc.screens[scr_idx].clone();
                    // Move every layer whose center falls inside this screen along with the screen!
                    for node in &mut st.doc.layers {
                        let [bx, by, bw, bh] = node.bounds();
                        if old_screen.contains_point(bx + bw * 0.5, by + bh * 0.5) {
                            node.translate(dx, dy);
                        }
                    }
                    // Move PRD annotations belonging to this screen too!
                    for ann in &mut st.doc.annotations {
                        let belongs = ann.screen_id.as_deref() == Some(screen_id.as_str())
                            || (ann.screen_id.is_none() && old_screen.contains_point(ann.x, ann.y));
                        if belongs {
                            ann.x += dx;
                            ann.y += dy;
                        }
                    }
                    st.doc.screens[scr_idx].x += dx;
                    st.doc.screens[scr_idx].y += dy;
                    st.active_screen_id = Some(screen_id);
                    st.mark_changed(false);
                }
                Task::none()
            }
            SetCodeSubTab(show_script) => {
                self.state.design_studio.show_source_script_tab = show_script;
                self.state.design_studio.source_editor_dirty = true;
                self.state.design_studio.ensure_source_editor_synced();
                Task::none()
            }
            CopySourceScript => {
                let st = &mut self.state.design_studio;
                let Some(code) = st.doc.source_script.as_ref().map(|s| s.code.clone()) else {
                    st.notice = Some("当前画稿尚未绑定过程脚本".into());
                    return Task::none();
                };
                st.notice = Some("已复制画作过程脚本到剪贴板".into());
                iced::clipboard::write(code)
            }
            ExportSourceScript => {
                let Some(script) = self.state.design_studio.doc.source_script.clone() else {
                    self.state.design_studio.notice = Some("当前画稿尚未绑定过程脚本".into());
                    return Task::none();
                };
                let base = sanitize_slice_name(&self.state.design_studio.doc.artboard.name);
                let filename = format!("{base}_script.{}", script.file_extension());
                let target_dir = self.state.effective_download_dir();
                let res = std::fs::create_dir_all(&target_dir).and_then(|()| {
                    let dst = unique_destination_path(&target_dir, &filename);
                    std::fs::write(&dst, script.code.as_bytes())?;
                    Ok(dst)
                });
                match res {
                    Ok(saved) => {
                        let clean = strip_verbatim_prefix(&saved.to_string_lossy());
                        let name = workspace_basename(&clean);
                        let dir_label = workspace_basename(&target_dir.to_string_lossy());
                        self.state.design_studio.notice =
                            Some(format!("过程脚本已导出：{dir_label}/{name}"));
                        self.notify_toast_with_dir(
                            format!("过程脚本已导出至 {dir_label}/{name}"),
                            target_dir,
                        )
                    }
                    Err(e) => {
                        self.state.design_studio.error = Some(format!("导出过程脚本失败：{e}"));
                        Task::none()
                    }
                }
            }
            PickSourceScriptFile => Task::perform(
                async {
                    tokio::task::spawn_blocking(|| {
                        crate::kernel::pick_local_file_dialog_with_filter(
                            "绑定画作过程脚本（Design-as-Code）",
                            "过程脚本",
                            &["mjs", "js", "ts", "py", "rs", "svg", "sh"],
                        )
                    })
                    .await
                    .ok()
                    .flatten()
                },
                |picked| Message::Design(DesignMessage::SourceScriptPicked(picked)),
            ),
            SourceScriptPicked(Some(picked)) => {
                let clean = strip_verbatim_prefix(&picked.to_string_lossy()).replace('\\', "/");
                match std::fs::read_to_string(&picked) {
                    Ok(code) => {
                        let ws_root = strip_verbatim_prefix(&self.state.active_workspace()).replace('\\', "/");
                        let rel = clean
                            .strip_prefix(&format!("{}/", ws_root.trim_end_matches('/')))
                            .map(str::to_string)
                            .unwrap_or_else(|| clean.clone());
                        let lang = rust_design::SourceScript::infer_language(&rel);
                        let run_cmd = rust_design::SourceScript::infer_run_command(&rel, &lang);
                        let lines = code.lines().count();
                        let st = &mut self.state.design_studio;
                        st.push_undo();
                        st.doc.source_script = Some(rust_design::SourceScript {
                            language: lang.clone(),
                            path: Some(rel.clone()),
                            run_command: run_cmd,
                            code,
                            note: "已内嵌进 .qdesign（支持跨会话精准局部修改）".into(),
                        });
                        st.show_source_script_tab = true;
                        st.mark_changed(false);
                        st.notice = Some(format!("已绑定过程脚本：{rel}（{lines} 行，保存后永久随画稿携带）"));
                    }
                    Err(e) => {
                        self.state.design_studio.error = Some(format!("读取过程脚本失败：{e}"));
                    }
                }
                Task::none()
            }
            SourceScriptPicked(None) => Task::none(),
            ToggleTemplateBar => {
                self.state.design_studio.show_template_bar =
                    !self.state.design_studio.show_template_bar;
                Task::none()
            }
            _ => Task::none(),
        }
    }
}
