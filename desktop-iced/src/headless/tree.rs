//! Widget tree collector and RGBA crop/zoom helpers for headless offscreen rendering.

use iced::advanced::widget::operation::{Focusable, Operation, Scrollable, TextInput};
use iced::{Rectangle, Vector};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct TreeNode {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub cx: f32,
    pub cy: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_y: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_height: Option<f32>,
}

pub(super) struct TreeCollector {
    pub(super) nodes: Vec<TreeNode>,
}

impl TreeCollector {
    pub(super) fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    fn push_node(
        &mut self,
        kind: &'static str,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        text: Option<String>,
    ) {
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let round1 = |v: f32| (v * 10.0).round() / 10.0;
        self.nodes.push(TreeNode {
            kind,
            id: id.map(|v| format!("{v:?}")),
            text,
            x: round1(bounds.x),
            y: round1(bounds.y),
            width: round1(bounds.width),
            height: round1(bounds.height),
            cx: round1(bounds.x + bounds.width * 0.5),
            cy: round1(bounds.y + bounds.height * 0.5),
            scroll_y: None,
            content_height: None,
        });
    }
}

impl Operation<()> for TreeCollector {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&iced::widget::Id>, bounds: Rectangle) {
        if id.is_some() {
            self.push_node("container", id, bounds, None);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        let before = self.nodes.len();
        self.push_node("scrollable", id, bounds, None);
        if let Some(node) = self.nodes.get_mut(before) {
            node.scroll_y = Some(translation.y);
            node.content_height = Some(content_bounds.height);
        }
    }

    fn focusable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        _state: &mut dyn Focusable,
    ) {
        self.push_node("focusable", id, bounds, None);
    }

    fn text_input(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        _state: &mut dyn TextInput,
    ) {
        self.push_node("text_input", id, bounds, None);
    }

    fn text(&mut self, id: Option<&iced::widget::Id>, bounds: Rectangle, text: &str) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            self.push_node("text", id, bounds, Some(trimmed.to_owned()));
        }
    }
}


pub(super) fn crop_rgba(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> (u32, u32, Vec<u8>) {
    if src_w == 0 || src_h == 0 || src.len() < (src_w as usize * src_h as usize * 4) {
        return (1, 1, vec![0, 0, 0, 0]);
    }
    let x0 = x.min(src_w.saturating_sub(1));
    let y0 = y.min(src_h.saturating_sub(1));
    let cw = w.min(src_w - x0).max(1);
    let ch = h.min(src_h - y0).max(1);
    let mut dst = vec![0u8; cw as usize * ch as usize * 4];
    for row in 0..ch as usize {
        let src_start = ((y0 as usize + row) * src_w as usize + x0 as usize) * 4;
        let dst_start = row * cw as usize * 4;
        dst[dst_start..dst_start + cw as usize * 4]
            .copy_from_slice(&src[src_start..src_start + cw as usize * 4]);
    }
    (cw, ch, dst)
}

pub(super) fn zoom_rgba_nearest(src: &[u8], src_w: u32, src_h: u32, factor: u32) -> (u32, u32, Vec<u8>) {
    let f = factor.max(1) as usize;
    let dst_w = src_w as usize * f;
    let dst_h = src_h as usize * f;
    let mut dst = vec![0u8; dst_w * dst_h * 4];
    for sy in 0..src_h as usize {
        for sx in 0..src_w as usize {
            let s_idx = (sy * src_w as usize + sx) * 4;
            let px = &src[s_idx..s_idx + 4];
            for dy in 0..f {
                let row_off = (sy * f + dy) * dst_w;
                for dx in 0..f {
                    let d_idx = (row_off + sx * f + dx) * 4;
                    dst[d_idx..d_idx + 4].copy_from_slice(px);
                }
            }
        }
    }
    (dst_w as u32, dst_h as u32, dst)
}

