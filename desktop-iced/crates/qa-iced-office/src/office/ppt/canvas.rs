//! Interactive 16:9 slide canvas (and thumbnail renderer) for in-window PPT Studio.

use crate::state::{
    Message, PptAlign, PptContextMenu, PptMessage, PptShape, PptSlide, PptVAlign, PptVisual,
};
use crate::views::{bold_font, ui_font};
use iced::advanced::mouse::{Click, click};
use iced::font::{Font, Style};
use iced::widget::{canvas, image};
use iced::{Color, Event, Pixels, Point, Rectangle, Renderer, Size, Theme, alignment, mouse};

pub(super) fn rgb(c: u32) -> Color {
    Color::from_rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub(super) fn shape_rect(s: &PptShape, sz: Size) -> Rectangle {
    Rectangle {
        x: s.xywh[0] * sz.width,
        y: s.xywh[1] * sz.height,
        width: s.xywh[2] * sz.width,
        height: s.xywh[3] * sz.height,
    }
}

pub(super) fn font_px(shape: &PptShape, width: f32, base_width: f32) -> f32 {
    (shape.size * 12_700. / base_width.max(1.0) * width).clamp(1.0, 320.0)
}

fn ellipse_path(r: Rectangle) -> canvas::Path {
    canvas::Path::new(|p| {
        let center = Point::new(r.center_x(), r.center_y());
        for i in 0..48 {
            let angle = i as f32 * std::f32::consts::TAU / 48.;
            let point = Point::new(
                center.x + angle.cos() * r.width / 2.,
                center.y + angle.sin() * r.height / 2.,
            );
            if i == 0 {
                p.move_to(point);
            } else {
                p.line_to(point);
            }
        }
        p.close();
    })
}

fn rounded_rect_path(r: Rectangle, radius: f32) -> canvas::Path {
    let rad = radius.min(r.width * 0.45).min(r.height * 0.45).max(0.0);
    canvas::Path::new(|p| {
        if rad <= 0.5 {
            p.rectangle(r.position(), r.size());
            return;
        }
        let x0 = r.x;
        let y0 = r.y;
        let x1 = r.x + r.width;
        let y1 = r.y + r.height;
        p.move_to(Point::new(x0 + rad, y0));
        p.line_to(Point::new(x1 - rad, y0));
        p.quadratic_curve_to(Point::new(x1, y0), Point::new(x1, y0 + rad));
        p.line_to(Point::new(x1, y1 - rad));
        p.quadratic_curve_to(Point::new(x1, y1), Point::new(x1 - rad, y1));
        p.line_to(Point::new(x0 + rad, y1));
        p.quadratic_curve_to(Point::new(x0, y1), Point::new(x0, y1 - rad));
        p.line_to(Point::new(x0, y0 + rad));
        p.quadratic_curve_to(Point::new(x0, y0), Point::new(x0 + rad, y0));
        p.close();
    })
}

fn arrow_path(r: Rectangle) -> canvas::Path {
    canvas::Path::new(|p| {
        let x0 = r.x;
        let y0 = r.y;
        let w = r.width;
        let h = r.height;
        let shaft_x = x0 + w * 0.68;
        let shaft_top = y0 + h * 0.22;
        let shaft_bot = y0 + h * 0.78;
        p.move_to(Point::new(x0, shaft_top));
        p.line_to(Point::new(shaft_x, shaft_top));
        p.line_to(Point::new(shaft_x, y0));
        p.line_to(Point::new(x0 + w, y0 + h * 0.5));
        p.line_to(Point::new(shaft_x, y0 + h));
        p.line_to(Point::new(shaft_x, shaft_bot));
        p.line_to(Point::new(x0, shaft_bot));
        p.close();
    })
}

pub(super) struct SlideCanvas<'a> {
    pub slide: &'a PptSlide,
    pub selected: Option<usize>,
    pub editing: Option<usize>,
    pub base_width: f32,
    pub interactive: bool,
    pub show_guides: bool,
}

impl SlideCanvas<'_> {
    fn resize_handle(&self, size: Size) -> Option<(usize, Rectangle)> {
        if !self.interactive {
            return None;
        }
        let index = self.selected.filter(|&i| self.editing != Some(i))?;
        let shape = self.slide.shapes.get(index)?;
        let clip = shape_rect(shape, size).intersection(&Rectangle::with_size(size))?;
        Some((
            index,
            Rectangle::new(
                Point::new(
                    (clip.x + clip.width - 10.).max(0.0),
                    (clip.y + clip.height - 10.).max(0.0),
                ),
                Size::new(10., 10.),
            ),
        ))
    }
}

#[derive(Default)]
pub(super) struct PointerState {
    click: Option<Click>,
    drag: Option<DragOp>,
    snap_x: Option<f32>,
    snap_y: Option<f32>,
}

struct DragOp {
    index: usize,
    start: Point,
    original: [f32; 4],
    resize: bool,
    changed: bool,
}

impl canvas::Program<Message> for SlideCanvas<'_> {
    type State = PointerState;

    fn update(
        &self,
        state: &mut PointerState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if !self.interactive {
            return None;
        }
        let local = cursor.position_from(bounds.position());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let p = cursor.position_in(bounds)?;
                state.drag = None;
                state.snap_x = None;
                state.snap_y = None;
                let shape_index = self
                    .slide
                    .shapes
                    .iter()
                    .rposition(|s| shape_rect(s, bounds.size()).contains(p));
                return Some(
                    canvas::Action::publish(Message::Ppt(PptMessage::OpenContextMenu(
                        PptContextMenu {
                            shape_index,
                            x: p.x,
                            y: p.y,
                            stage_w: bounds.width,
                            stage_h: bounds.height,
                        },
                    )))
                    .and_capture(),
                );
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                state.drag = None;
                state.snap_x = None;
                state.snap_y = None;
                let corner = self
                    .resize_handle(bounds.size())
                    .filter(|(_, h)| h.contains(p));
                let index = corner.map(|(i, _)| i).or_else(|| {
                    self.slide
                        .shapes
                        .iter()
                        .rposition(|s| shape_rect(s, bounds.size()).contains(p))
                });
                let Some(index) = index else {
                    state.click = None;
                    return Some(
                        canvas::Action::publish(Message::Ppt(PptMessage::CanvasSelection(None)))
                            .and_capture(),
                    );
                };
                let shape = &self.slide.shapes[index];
                let click = Click::new(p, mouse::Button::Left, state.click);
                if corner.is_none()
                    && self.selected == Some(index)
                    && shape.text_box
                    && click.kind() == click::Kind::Double
                {
                    state.click = None;
                    return Some(
                        canvas::Action::publish(Message::Ppt(PptMessage::StartEditText(Some(
                            index,
                        ))))
                        .and_capture(),
                    );
                }
                state.click = Some(click);
                if self.editing != Some(index) {
                    state.drag = Some(DragOp {
                        index,
                        start: p,
                        original: shape.xywh,
                        resize: corner.is_some(),
                        changed: false,
                    });
                }
                Some(
                    canvas::Action::publish(Message::Ppt(PptMessage::CanvasSelection(Some(index))))
                        .and_capture(),
                )
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let drag = state.drag.as_mut()?;
                let p = local?;
                if !drag.changed && p.distance(drag.start) < 4. {
                    return None;
                }
                state.click = None;
                let begin = !drag.changed;
                drag.changed = true;
                let dx = (p.x - drag.start.x) / bounds.width.max(1.0);
                let dy = (p.y - drag.start.y) / bounds.height.max(1.0);
                let mut xywh = drag.original;
                state.snap_x = None;
                state.snap_y = None;
                if drag.resize {
                    xywh[2] = (xywh[2] + dx).clamp(0.04, (1. - xywh[0]).max(0.04));
                    xywh[3] = (xywh[3] + dy).clamp(0.02, (1. - xywh[1]).max(0.02));
                } else {
                    xywh[0] = (xywh[0] + dx).clamp((0.04 - xywh[2]).min(0.), 0.96);
                    xywh[1] = (xywh[1] + dy).clamp((0.04 - xywh[3]).min(0.), 0.96);
                    // Magnetic center alignment snap guides (within 1.2% of canvas center)
                    let cx = xywh[0] + xywh[2] * 0.5;
                    let cy = xywh[1] + xywh[3] * 0.5;
                    if (cx - 0.5).abs() < 0.012 {
                        xywh[0] = (0.5 - xywh[2] * 0.5).clamp(0.0, 0.96);
                        state.snap_x = Some(0.5);
                    }
                    if (cy - 0.5).abs() < 0.012 {
                        xywh[1] = (0.5 - xywh[3] * 0.5).clamp(0.0, 0.96);
                        state.snap_y = Some(0.5);
                    }
                }
                Some(
                    canvas::Action::publish(Message::Ppt(PptMessage::TransformShape {
                        index: drag.index,
                        xywh,
                        begin,
                    }))
                    .and_capture(),
                )
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.drag.take();
                state.snap_x = None;
                state.snap_y = None;
                None
            }
            Event::Window(iced::window::Event::Unfocused) => {
                *state = PointerState::default();
                None
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        state: &PointerState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if !self.interactive {
            return mouse::Interaction::None;
        }
        if let Some(drag) = &state.drag {
            return if drag.resize {
                mouse::Interaction::ResizingDiagonallyDown
            } else {
                mouse::Interaction::Grabbing
            };
        }
        let Some(p) = cursor.position_in(bounds) else {
            return mouse::Interaction::None;
        };
        if self
            .resize_handle(bounds.size())
            .is_some_and(|(_, handle)| handle.contains(p))
        {
            return mouse::Interaction::ResizingDiagonallyDown;
        }
        if self
            .slide
            .shapes
            .iter()
            .rev()
            .any(|s| shape_rect(s, bounds.size()).contains(p))
        {
            return mouse::Interaction::Grab;
        }
        mouse::Interaction::None
    }

    fn draw(
        &self,
        state: &PointerState,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let sz = bounds.size();
        let mut f = canvas::Frame::new(renderer, sz);
        f.fill_rectangle(Point::ORIGIN, sz, rgb(self.slide.background));

        if self.show_guides && self.interactive {
            let guide_stroke = canvas::Stroke::default()
                .with_color(Color::from_rgba8(16, 185, 129, 0.34))
                .with_width(1.0);
            for frac in [0.25_f32, 0.50, 0.75] {
                let x = sz.width * frac;
                let y = sz.height * frac;
                f.stroke(
                    &canvas::Path::line(Point::new(x, 0.0), Point::new(x, sz.height)),
                    guide_stroke,
                );
                f.stroke(
                    &canvas::Path::line(Point::new(0.0, y), Point::new(sz.width, y)),
                    guide_stroke,
                );
            }
        }

        for (i, s) in self.slide.shapes.iter().enumerate() {
            let r = shape_rect(s, sz);
            let Some(clip) = r.intersection(&Rectangle::with_size(sz)) else {
                continue;
            };
            if clip.width < 1. || clip.height < 1. {
                continue;
            }
            let pos = Point::new(r.x, r.y);
            let stroke_w = (s.stroke_width_pt * (sz.width / 960.0)).clamp(0.8, 6.0);
            match &s.visual {
                PptVisual::Rect => {
                    if let Some(c) = s.fill {
                        f.fill_rectangle(pos, r.size(), rgb(c));
                    }
                    if let Some(sc) = s.stroke {
                        f.stroke_rectangle(
                            pos,
                            r.size(),
                            canvas::Stroke::default().with_width(stroke_w).with_color(rgb(sc)),
                        );
                    }
                }
                PptVisual::RoundRect => {
                    let path = rounded_rect_path(r, (sz.width * 0.014).clamp(4.0, 14.0));
                    if let Some(c) = s.fill {
                        f.fill(&path, rgb(c));
                    }
                    if let Some(sc) = s.stroke {
                        f.stroke(
                            &path,
                            canvas::Stroke::default().with_width(stroke_w).with_color(rgb(sc)),
                        );
                    }
                }
                PptVisual::Oval => {
                    let path = ellipse_path(r);
                    if let Some(c) = s.fill {
                        f.fill(&path, rgb(c));
                    }
                    if let Some(sc) = s.stroke {
                        f.stroke(
                            &path,
                            canvas::Stroke::default().with_width(stroke_w).with_color(rgb(sc)),
                        );
                    }
                }
                PptVisual::Arrow => {
                    let path = arrow_path(r);
                    if let Some(c) = s.fill {
                        f.fill(&path, rgb(c));
                    }
                    if let Some(sc) = s.stroke {
                        f.stroke(
                            &path,
                            canvas::Stroke::default().with_width(stroke_w).with_color(rgb(sc)),
                        );
                    }
                }
                PptVisual::Line => {
                    let line_c = s.stroke.or(s.fill).unwrap_or(0x087164);
                    let mid_y = r.y + r.height * 0.5;
                    let path = canvas::Path::line(Point::new(r.x, mid_y), Point::new(r.x + r.width, mid_y));
                    f.stroke(
                        &path,
                        canvas::Stroke::default()
                            .with_width((s.stroke_width_pt.max(1.5) * (sz.width / 960.0)).clamp(1.0, 6.0))
                            .with_color(rgb(line_c)),
                    );
                }
                PptVisual::Image { bytes, .. } => {
                    let handle = image::Handle::from_bytes(bytes.to_vec());
                    f.draw_image(r, &handle);
                    if let Some(sc) = s.stroke {
                        f.stroke_rectangle(
                            pos,
                            r.size(),
                            canvas::Stroke::default().with_width(stroke_w).with_color(rgb(sc)),
                        );
                    }
                }
                PptVisual::Table { rows, header_fill } => {
                    draw_table(&mut f, r, rows, *header_fill, s, sz.width, self.base_width);
                }
                PptVisual::Unsupported => {
                    f.fill_rectangle(clip.position(), clip.size(), rgb(0xe5e9ed));
                    f.stroke_rectangle(
                        clip.position(),
                        clip.size(),
                        canvas::Stroke::default().with_color(rgb(0x6f8396)),
                    );
                    if clip.width > 80. && clip.height > 18. {
                        f.fill_text(canvas::Text {
                            content: "保留原始元素".into(),
                            position: Point::new(clip.x + 6., clip.y + 4.),
                            size: Pixels(11.),
                            color: rgb(0x2a4359),
                            shaping: iced::widget::text::Shaping::Advanced,
                            ..Default::default()
                        });
                    }
                }
            }

            if !s.text.is_empty() && s.text_box && self.editing != Some(i) {
                let px = font_px(s, sz.width, self.base_width);
                let pad_x = if s.fill.is_some() { (sz.width * 0.012).min(12.0) } else { 0.0 };
                let pad_y = if s.fill.is_some() { (sz.height * 0.015).min(10.0) } else { 0.0 };
                let (ax, x_off) = match s.align {
                    PptAlign::Left => (iced::widget::text::Alignment::Left, pad_x),
                    PptAlign::Center => (iced::widget::text::Alignment::Center, r.width / 2.),
                    PptAlign::Right => (iced::widget::text::Alignment::Right, (r.width - pad_x).max(0.0)),
                };
                let (ay, y_off) = match s.valign {
                    PptVAlign::Top => (alignment::Vertical::Top, pad_y),
                    PptVAlign::Middle => (alignment::Vertical::Center, r.height / 2.),
                    PptVAlign::Bottom => (alignment::Vertical::Bottom, (r.height - pad_y).max(0.0)),
                };
                let content = if s.bullets {
                    s.text
                        .lines()
                        .map(|l| format!("•  {l}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    s.text.clone()
                };
                let mut font = if s.bold { bold_font() } else { ui_font() };
                if s.italic {
                    font = Font {
                        style: Style::Italic,
                        ..font
                    };
                }
                f.with_clip(clip, |f| {
                    f.fill_text(canvas::Text {
                        content,
                        position: Point::new(r.x + x_off, r.y + y_off),
                        max_width: (r.width - pad_x * 2.0).max(8.0),
                        size: Pixels(px),
                        color: rgb(s.fg),
                        align_x: ax,
                        align_y: ay,
                        font,
                        shaping: iced::widget::text::Shaping::Advanced,
                        ..Default::default()
                    });
                    if s.underline && px >= 8.0 {
                        let line_y = match s.valign {
                            PptVAlign::Top => r.y + pad_y + px * 1.12,
                            PptVAlign::Middle => r.y + r.height * 0.5 + px * 0.56,
                            PptVAlign::Bottom => r.y + r.height - pad_y,
                        };
                        let ul_path = canvas::Path::line(
                            Point::new(r.x + pad_x, line_y),
                            Point::new((r.x + r.width - pad_x).max(r.x + pad_x), line_y),
                        );
                        f.stroke(
                            &ul_path,
                            canvas::Stroke::default()
                                .with_width((px * 0.06).clamp(1.0, 2.5))
                                .with_color(rgb(s.fg).scale_alpha(0.75)),
                        );
                    }
                });
            }

            if self.interactive && self.selected == Some(i) {
                f.stroke_rectangle(
                    clip.position(),
                    clip.size(),
                    canvas::Stroke::default()
                        .with_width(1.6)
                        .with_color(rgb(0x0d7a66)),
                );
            }
        }

        // Magnetic alignment guides when dragging near slide center
        if self.interactive {
            let guide_stroke = canvas::Stroke::default()
                .with_width(1.0)
                .with_color(Color::from_rgba8(13, 122, 102, 0.55));
            if let Some(sx) = state.snap_x {
                let x = sx * sz.width;
                f.stroke(&canvas::Path::line(Point::new(x, 0.0), Point::new(x, sz.height)), guide_stroke);
            }
            if let Some(sy) = state.snap_y {
                let y = sy * sz.height;
                f.stroke(&canvas::Path::line(Point::new(0.0, y), Point::new(sz.width, y)), guide_stroke);
            }
        }

        if let Some((_, handle)) = self.resize_handle(sz) {
            f.fill_rectangle(handle.position(), handle.size(), rgb(0x0d7a66));
        }
        vec![f.into_geometry()]
    }
}

fn draw_table(
    f: &mut canvas::Frame<Renderer>,
    r: Rectangle,
    rows: &[Vec<String>],
    header_fill: u32,
    shape: &PptShape,
    canvas_w: f32,
    base_width: f32,
) {
    let r_cnt = rows.len().max(1);
    let c_cnt = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let cell_w = r.width / c_cnt as f32;
    let cell_h = r.height / r_cnt as f32;
    let border_c = rgb(shape.stroke.unwrap_or(0xcbd5e1));
    let px = (font_px(shape, canvas_w, base_width)).clamp(2.5, 24.0);
    let pad_x = (cell_w * 0.06).clamp(2.0, 10.0);

    for (ri, row) in rows.iter().enumerate() {
        for ci in 0..c_cnt {
            let cell_rect = Rectangle {
                x: r.x + ci as f32 * cell_w,
                y: r.y + ri as f32 * cell_h,
                width: cell_w,
                height: cell_h,
            };
            let bg = if ri == 0 {
                rgb(header_fill)
            } else if ri % 2 == 1 {
                Color::WHITE
            } else {
                rgb(0xf8fafc)
            };
            f.fill_rectangle(cell_rect.position(), cell_rect.size(), bg);
            f.stroke_rectangle(
                cell_rect.position(),
                cell_rect.size(),
                canvas::Stroke::default().with_width(0.8).with_color(border_c),
            );
            let txt = row.get(ci).map(String::as_str).unwrap_or("");
            if !txt.is_empty() && cell_w > 22.0 && cell_h > 13.0 {
                f.with_clip(cell_rect, |f| {
                    f.fill_text(canvas::Text {
                        content: txt.to_owned(),
                        position: Point::new(cell_rect.x + pad_x, cell_rect.center_y()),
                        max_width: (cell_rect.width - pad_x * 2.0).max(4.0),
                        size: Pixels(px),
                        color: if ri == 0 { Color::WHITE } else { rgb(shape.fg) },
                        align_x: iced::widget::text::Alignment::Left,
                        align_y: alignment::Vertical::Center,
                        font: if ri == 0 { bold_font() } else { ui_font() },
                        shaping: iced::widget::text::Shaping::Advanced,
                        ..Default::default()
                    });
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PptDeck;
    use iced::widget::canvas::Program;

    #[test]
    fn ppt_canvas_selects_moves_and_resizes_shape() {
        let mut deck = PptDeck::empty_single();
        deck.slides[0].shapes.push(PptShape::text_box());
        let paint = SlideCanvas {
            slide: &deck.slides[0],
            selected: Some(0),
            editing: None,
            base_width: deck.width,
            interactive: true,
            show_guides: false,
        };
        let bounds = Rectangle::new(Point::new(60., 80.), Size::new(800., 450.));
        let r = shape_rect(&paint.slide.shapes[0], bounds.size());
        let mut state = PointerState::default();
        let to_cursor =
            |p: Point| mouse::Cursor::Available(Point::new(p.x + bounds.x, p.y + bounds.y));
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));

        for resize in [false, true] {
            let p = if resize {
                paint.resize_handle(bounds.size()).unwrap().1.center()
            } else {
                r.center()
            };
            let (msg, _, _) = paint
                .update(&mut state, &press, bounds, to_cursor(p))
                .unwrap()
                .into_inner();
            assert!(matches!(
                msg,
                Some(Message::Ppt(PptMessage::CanvasSelection(Some(0))))
            ));
            let q = Point::new(p.x + 40., p.y + 45.);
            let c = to_cursor(q);
            let movement = Event::Mouse(mouse::Event::CursorMoved {
                position: c.position().unwrap(),
            });
            let (msg, _, _) = paint
                .update(&mut state, &movement, bounds, c)
                .unwrap()
                .into_inner();
            let Some(Message::Ppt(PptMessage::TransformShape {
                index: 0,
                xywh: edited,
                begin: true,
            })) = msg
            else {
                panic!("expected drag transform message");
            };
            let original = paint.slide.shapes[0].xywh;
            let idx = if resize { 2 } else { 0 };
            assert!((edited[idx] - original[idx] - 0.05).abs() < 0.002);
            assert!((edited[idx + 1] - original[idx + 1] - 0.10).abs() < 0.002);
            assert!(paint.update(&mut state, &release, bounds, c).is_none());
            assert!(state.drag.is_none());
        }
    }
}
