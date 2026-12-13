//! Blueprint-style interactive DB Diagnosis & Dirty-Data Causal Graph view.
//!
//! Renders Code-vs-DB schema drift (zombie columns/tables, missing columns) and
//! multi-table dirty-data causal chains on an interactive pannable/zoomable canvas,
//! paired with an inspector drawer where operators review findings, jump directly to
//! the underlying data table, and opt-in to safe draft patches with Rollback SQL.

use super::{control, selected};
use crate::state::{
    DbColumnAuditStatus, DbDiagnosisEdge, DbDiagnosisNode, DbDiagnosisReport, DbMessage,
    DbNodeHealth, DbStudioState, DbTabKind, Message, db_display_value, value_text,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_checkbox_style, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font};
use iced::mouse;
use iced::widget::canvas::{self, Canvas, Geometry, Path, Stroke};
use iced::widget::{button, checkbox, column, container, row, space, text};
use iced::{Alignment, Border, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

const NODE_W: f32 = 270.0;
const NODE_H: f32 = 124.0;

fn health_accent(health: DbNodeHealth, p: Palette) -> (Color, Color) {
    match health {
        DbNodeHealth::Healthy => (rgba(p.brand), p.brand_soft),
        DbNodeHealth::Drifted => (
            Color::from_rgb(0.84, 0.56, 0.12),
            Color::from_rgba(0.84, 0.56, 0.12, 0.13),
        ),
        DbNodeHealth::Broken => (rgba(p.coral), p.coral_soft),
        DbNodeHealth::Zombie => (rgba(p.ink_3), p.bg_tint_solid),
    }
}

fn col_status_colors(status: DbColumnAuditStatus, p: Palette) -> (Color, Color) {
    match status {
        DbColumnAuditStatus::Active => (rgba(p.brand_deep), p.brand_soft),
        DbColumnAuditStatus::Zombie => (rgba(p.ink_2), p.bg_tint_solid),
        DbColumnAuditStatus::MissingInDb => (rgba(p.coral), p.coral_soft),
        DbColumnAuditStatus::Deprecated => (
            Color::from_rgb(0.75, 0.48, 0.08),
            Color::from_rgba(0.84, 0.56, 0.12, 0.14),
        ),
    }
}

struct DiagnosisCanvas<'a> {
    report: &'a DbDiagnosisReport,
    p: Palette,
}

#[derive(Default)]
struct DiagnosisCanvasState {
    dragging_node: Option<(String, Point, f32, f32)>,
    panning: Option<(Point, f32, f32)>,
}

impl<'a> DiagnosisCanvas<'a> {
    fn node_rect(&self, idx: usize, n: &DbDiagnosisNode) -> (f32, f32, f32, f32) {
        let wx = n.x.unwrap_or(28.0 + (idx % 3) as f32 * 336.0);
        let wy = n.y.unwrap_or(28.0 + (idx / 3) as f32 * 168.0);
        (wx, wy, NODE_W, NODE_H)
    }

    fn hit_test(&self, pos: Point) -> Option<(String, f32, f32)> {
        let z = self.report.zoom.clamp(0.45, 2.0);
        let wx = (pos.x - self.report.pan_x) / z;
        let wy = (pos.y - self.report.pan_y) / z;
        for (i, n) in self.report.nodes.iter().enumerate().rev() {
            let (nx, ny, nw, nh) = self.node_rect(i, n);
            if wx >= nx && wx <= nx + nw && wy >= ny && wy <= ny + nh {
                return Some((n.id.clone(), nx, ny));
            }
        }
        None
    }
}

impl<'a> canvas::Program<Message> for DiagnosisCanvas<'a> {
    type State = DiagnosisCanvasState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let z = self.report.zoom.clamp(0.45, 2.0);
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if let Some((id, ox, oy)) = self.hit_test(pos) {
                    state.dragging_node = Some((id.clone(), pos, ox, oy));
                    state.panning = None;
                    return Some(
                        canvas::Action::publish(Message::Db(DbMessage::SelectDiagnosisNode(Some(
                            id,
                        ))))
                        .and_capture(),
                    );
                }
                state.panning = Some((pos, self.report.pan_x, self.report.pan_y));
                state.dragging_node = None;
                Some(canvas::Action::capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let pos = cursor.position_in(bounds)?;
                if let Some((ref id, start, ox, oy)) = state.dragging_node {
                    let nx = ox + (pos.x - start.x) / z;
                    let ny = oy + (pos.y - start.y) / z;
                    return Some(
                        canvas::Action::publish(Message::Db(DbMessage::MoveDiagnosisNode(
                            id.clone(),
                            nx,
                            ny,
                        )))
                        .and_capture(),
                    );
                }
                if let Some((start, px, py)) = state.panning {
                    return Some(
                        canvas::Action::publish(Message::Db(DbMessage::PanDiagnosis(
                            px + (pos.x - start.x),
                            py + (pos.y - start.y),
                        )))
                        .and_capture(),
                    );
                }
                None
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.dragging_node.is_some() || state.panning.is_some() {
                    state.dragging_node = None;
                    state.panning = None;
                    return Some(canvas::Action::capture());
                }
                None
            }
            canvas::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let _ = cursor.position_in(bounds)?;
                let dy = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y * 0.1,
                    mouse::ScrollDelta::Pixels { y, .. } => *y * 0.002,
                };
                if dy.abs() > 0.001 {
                    let next = (z + dy).clamp(0.5, 1.8);
                    return Some(
                        canvas::Action::publish(Message::Db(DbMessage::ZoomDiagnosis(next)))
                            .and_capture(),
                    );
                }
                None
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let z = self.report.zoom.clamp(0.45, 2.0);
        let px = self.report.pan_x;
        let py = self.report.pan_y;

        frame.fill_rectangle(Point::ORIGIN, bounds.size(), self.p.bg_tint_solid);

        // Pure-Paper subtle dot grid
        let step = (28.0 * z).max(16.0);
        let dot_color = rgba(self.p.ink_4).scale_alpha(0.24);
        let ox = px.rem_euclid(step);
        let oy = py.rem_euclid(step);
        let mut gx = ox;
        while gx < bounds.width {
            let mut gy = oy;
            while gy < bounds.height {
                frame.fill_rectangle(Point::new(gx, gy), Size::new(1.5, 1.5), dot_color);
                gy += step;
            }
            gx += step;
        }

        // Precompute screen rects
        let mut rects: std::collections::HashMap<&str, (f32, f32, f32, f32)> =
            std::collections::HashMap::new();
        for (i, n) in self.report.nodes.iter().enumerate() {
            let (wx, wy, ww, wh) = self.node_rect(i, n);
            rects.insert(n.id.as_str(), (px + wx * z, py + wy * z, ww * z, wh * z));
        }

        // Draw edges (solid normal vs dashed broken)
        for edge in &self.report.edges {
            draw_edge(&mut frame, edge, &rects, z, self.p);
        }

        // Draw node cards
        for n in &self.report.nodes {
            let Some(&(sx, sy, sw, sh)) = rects.get(n.id.as_str()) else {
                continue;
            };
            let is_sel = self.report.selected_node_id.as_deref() == Some(n.id.as_str());
            let (accent, soft) = health_accent(n.health, self.p);
            let card_bg = self.p.bg_paper;

            // Card shadow + body
            frame.fill_rectangle(
                Point::new(sx + 2.0, sy + 3.0),
                Size::new(sw, sh),
                Color::from_rgba(0.0, 0.0, 0.0, 0.045),
            );
            frame.fill_rectangle(Point::new(sx, sy), Size::new(sw, sh), card_bg);
            // Left health accent stripe
            frame.fill_rectangle(Point::new(sx, sy), Size::new(4.5 * z, sh), accent);

            // Border
            let border_color = if is_sel {
                accent
            } else {
                rgba(self.p.ink_4).scale_alpha(0.32)
            };
            let border = Path::rectangle(Point::new(sx, sy), Size::new(sw, sh));
            frame.stroke(
                &border,
                Stroke::default()
                    .with_width(if is_sel { 2.0 } else { 1.0 })
                    .with_color(border_color),
            );

            // Top header tint band
            frame.fill_rectangle(
                Point::new(sx + 4.5 * z, sy),
                Size::new(sw - 4.5 * z, 29.0 * z),
                soft,
            );

            // Table name
            frame.fill_text(canvas::Text {
                content: truncate_display_units(&n.table, 24),
                position: Point::new(sx + 12.0 * z, sy + 7.5 * z),
                color: rgba(self.p.ink_1),
                size: iced::Pixels((12.5 * z).clamp(9.5, 18.0)),
                font: mono_font(),
                ..canvas::Text::default()
            });

            // Health badge top-right
            let badge_txt = if n.record_label.is_empty() {
                n.health.badge().to_owned()
            } else {
                format!("{} · {}", n.health.badge(), n.record_label)
            };
            frame.fill_text(canvas::Text {
                content: truncate_display_units(&badge_txt, 14),
                position: Point::new(sx + sw - 90.0 * z, sy + 8.5 * z),
                color: accent,
                size: iced::Pixels((10.5 * z).clamp(8.5, 15.0)),
                font: semibold_font(),
                ..canvas::Text::default()
            });

            // Up to 3 summary badges / lines inside card body
            let mut line_y = sy + 37.0 * z;
            for badge in n.badges.iter().take(3) {
                frame.fill_text(canvas::Text {
                    content: format!("• {}", truncate_display_units(badge, 32)),
                    position: Point::new(sx + 13.0 * z, line_y),
                    color: rgba(self.p.ink_2),
                    size: iced::Pixels((11.0 * z).clamp(8.5, 15.5)),
                    ..canvas::Text::default()
                });
                line_y += 19.0 * z;
            }

            // Bottom micro footer (findings & proposals count)
            let prop_count = self
                .report
                .proposals
                .iter()
                .filter(|pr| pr.node_id == n.id)
                .count();
            let checked_count = self
                .report
                .proposals
                .iter()
                .filter(|pr| pr.node_id == n.id && pr.checked)
                .count();
            let footer = if prop_count > 0 {
                format!(
                    "发现 {} 项 · 修正草案 {}/{} 已勾选",
                    n.findings.len(),
                    checked_count,
                    prop_count
                )
            } else if !n.findings.is_empty() {
                format!("发现 {} 项异常", n.findings.len())
            } else {
                "规则校验通过".to_owned()
            };
            frame.fill_text(canvas::Text {
                content: footer,
                position: Point::new(sx + 13.0 * z, sy + sh - 21.0 * z),
                color: if prop_count > 0 || !n.findings.is_empty() {
                    accent
                } else {
                    rgba(self.p.ink_3)
                },
                size: iced::Pixels((10.5 * z).clamp(8.0, 14.5)),
                font: semibold_font(),
                ..canvas::Text::default()
            });
        }

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging_node.is_some() || state.panning.is_some() {
            return mouse::Interaction::Grabbing;
        }
        if let Some(pos) = cursor.position_in(bounds)
            && self.hit_test(pos).is_some()
        {
            return mouse::Interaction::Pointer;
        }
        mouse::Interaction::Grab
    }
}

fn draw_edge(
    frame: &mut canvas::Frame,
    edge: &DbDiagnosisEdge,
    rects: &std::collections::HashMap<&str, (f32, f32, f32, f32)>,
    z: f32,
    p: Palette,
) {
    let (Some(&(x1, y1, w1, h1)), Some(&(x2, y2, w2, h2))) =
        (rects.get(edge.from.as_str()), rects.get(edge.to.as_str()))
    else {
        return;
    };
    let (start, end) = if y2 >= y1 + h1 * 0.7 {
        (Point::new(x1 + w1 * 0.5, y1 + h1), Point::new(x2 + w2 * 0.5, y2))
    } else if y1 >= y2 + h2 * 0.7 {
        (Point::new(x1 + w1 * 0.5, y1), Point::new(x2 + w2 * 0.5, y2 + h2))
    } else if x2 >= x1 + w1 * 0.4 {
        (Point::new(x1 + w1, y1 + h1 * 0.5), Point::new(x2, y2 + h2 * 0.5))
    } else {
        (Point::new(x1, y1 + h1 * 0.5), Point::new(x2 + w2, y2 + h2 * 0.5))
    };

    let vertical = (end.y - start.y).abs() >= (end.x - start.x).abs() * 0.6;
    let (c1, c2) = if vertical {
        let dy = ((end.y - start.y).abs() * 0.45).max(26.0 * z);
        (
            Point::new(start.x, start.y + dy.copysign(end.y - start.y)),
            Point::new(end.x, end.y - dy.copysign(end.y - start.y)),
        )
    } else {
        let dx = ((end.x - start.x).abs() * 0.42).max(26.0 * z);
        (
            Point::new(start.x + dx.copysign(end.x - start.x), start.y),
            Point::new(end.x - dx.copysign(end.x - start.x), end.y),
        )
    };

    let color = if edge.broken {
        rgba(p.coral)
    } else {
        rgba(p.ink_3).scale_alpha(0.65)
    };

    let path = Path::new(|b| {
        b.move_to(start);
        b.bezier_curve_to(c1, c2, end);
    });
    let stroke = if edge.broken {
        Stroke {
            style: canvas::Style::Solid(color),
            width: (2.0 * z).max(1.4),
            line_dash: canvas::LineDash {
                segments: &[7.0, 5.0],
                offset: 0,
            },
            ..Stroke::default()
        }
    } else {
        Stroke::default()
            .with_width((1.6 * z).max(1.1))
            .with_color(color)
    };
    frame.stroke(&path, stroke);

    // Arrowhead
    let angle = (end.y - c2.y).atan2(end.x - c2.x);
    let arrow = 7.0 * z;
    let tip1 = Point::new(
        end.x - arrow * (angle - 0.45).cos(),
        end.y - arrow * (angle - 0.45).sin(),
    );
    let tip2 = Point::new(
        end.x - arrow * (angle + 0.45).cos(),
        end.y - arrow * (angle + 0.45).sin(),
    );
    let head = Path::new(|b| {
        b.move_to(tip1);
        b.line_to(end);
        b.line_to(tip2);
    });
    frame.stroke(&head, Stroke::default().with_width(1.8).with_color(color));

    if !edge.label.trim().is_empty() {
        let mid = Point::new((start.x + end.x) * 0.5, (start.y + end.y) * 0.5 - 10.0 * z);
        let label = truncate_display_units(&edge.label, 24);
        let pill_w = (label.chars().count() as f32 * 6.8 + 14.0).clamp(50.0, 190.0) * z;
        frame.fill_rectangle(
            Point::new(mid.x - pill_w * 0.5, mid.y - 3.0 * z),
            Size::new(pill_w, 18.0 * z),
            if edge.broken {
                p.coral_soft
            } else {
                p.bg_paper
            },
        );
        frame.fill_text(canvas::Text {
            content: label,
            position: Point::new(mid.x - pill_w * 0.5 + 6.0 * z, mid.y),
            color: if edge.broken {
                rgba(p.coral)
            } else {
                rgba(p.ink_2)
            },
            size: iced::Pixels((10.0 * z).clamp(8.5, 13.5)),
            font: semibold_font(),
            ..canvas::Text::default()
        });
    }
}

fn stat_pill<'a>(label: String, fg: Color, bg: Color) -> Element<'a, Message> {
    container(
        text(label)
            .size(11.5)
            .font(semibold_font())
            .color(fg)
            .shaping(text::Shaping::Advanced),
    )
    .padding([3, 9])
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

pub(super) fn view<'a>(db: &'a DbStudioState, p: Palette) -> Element<'a, Message> {
    use DbMessage::*;
    let Some(report) = &db.diagnosis else {
        return container(
            column![
                text("暂无数据库诊治图")
                    .size(15)
                    .font(semibold_font())
                    .color(rgba(p.ink_1))
                    .shaping(text::Shaping::Advanced),
                text("在右下角 AI 助手中让 AI 扫描代码仓与数据库（调用 db__present_diagnosis），即可在此查看库-码体检与脏数据因果脉络图。")
                    .size(12.5)
                    .color(rgba(p.ink_3))
                    .shaping(text::Shaping::Advanced),
            ]
            .spacing(8)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    };

    let (healthy, drifted, broken, zombie) = report.counts_by_health();
    let total_checked = report.checked_proposals().len();
    let total_props = report.proposals.len();

    // 1. Top Diagnosis Summary Toolbar
    let top_bar = container(
        column![
            row![
                stat_pill(report.mode.label().to_owned(), rgba(p.brand_deep), p.brand_soft),
                text(&report.title)
                    .size(14.5)
                    .font(bold_font())
                    .color(rgba(p.ink_1))
                    .shaping(text::Shaping::Advanced),
                space::horizontal(),
                stat_pill(format!("正常 {healthy}"), rgba(p.brand_deep), p.brand_soft),
                stat_pill(
                    format!("漂移 {drifted}"),
                    Color::from_rgb(0.75, 0.48, 0.08),
                    Color::from_rgba(0.84, 0.56, 0.12, 0.14),
                ),
                stat_pill(format!("异常 {broken}"), rgba(p.coral), p.coral_soft),
                stat_pill(format!("僵尸 {zombie}"), rgba(p.ink_2), p.bg_tint_solid),
                control("-", Some(ZoomDiagnosis((report.zoom - 0.12).max(0.5))), p).padding([4, 8]),
                text(format!("{}%", (report.zoom * 100.0).round() as i32))
                    .size(11.5)
                    .font(mono_font())
                    .color(rgba(p.ink_2)),
                control("+", Some(ZoomDiagnosis((report.zoom + 0.12).min(1.8))), p).padding([4, 8]),
                control("重置", Some(ResetDiagnosisView), p).padding([4, 8]),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            if report.summary.trim().is_empty() {
                Element::from(space::vertical().height(0))
            } else {
                text(&report.summary)
                    .size(12.0)
                    .color(rgba(p.ink_2))
                    .shaping(text::Shaping::Advanced)
                    .into()
            },
        ]
        .spacing(6),
    )
    .padding([10, 12])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.22),
            width: 1.0,
            radius: 10.0.into(),
        })
    });

    // 2. Left Interactive Canvas (strictly clipped so nodes never bleed over the inspector!)
    let canvas_area = container(
        Canvas::new(DiagnosisCanvas { report, p })
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .clip(true)
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_tint_solid, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.22),
            width: 1.0,
            radius: 10.0.into(),
        })
    });

    // 3. Right Inspector Drawer
    let inspector = build_inspector(report, total_checked, total_props, p);

    column![
        top_bar,
        row![canvas_area, inspector]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .spacing(10)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn build_inspector<'a>(
    report: &'a DbDiagnosisReport,
    total_checked: usize,
    total_props: usize,
    p: Palette,
) -> Element<'a, Message> {
    use DbMessage::*;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let mut body = column![].spacing(10).width(Length::Fill);

    if let Some(node) = report.selected_node() {
        let (accent, soft) = health_accent(node.health, p);
        let title_row = row![
            text(&node.table)
                .size(14.5)
                .font(mono_font())
                .color(ink1)
                .shaping(text::Shaping::Advanced),
            space::horizontal(),
            stat_pill(
                if node.record_label.is_empty() {
                    node.health.badge().to_owned()
                } else {
                    format!("{} · {}", node.health.badge(), node.record_label)
                },
                accent,
                soft,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let jump_row = row![
            selected(
                "定位数据表 ↗",
                JumpDiagnosisTarget {
                    schema: node.schema.clone(),
                    table: node.table.clone(),
                    column: None,
                    find_value: None,
                },
                p,
            ),
            control(
                "表结构",
                Some(Open(node.table.clone(), DbTabKind::Structure)),
                p,
            ),
        ]
        .spacing(6);

        body = body.push(title_row).push(jump_row);

        // Findings
        if !node.findings.is_empty() {
            body = body.push(
                text(format!("问题发现（{}）", node.findings.len()))
                    .size(12.5)
                    .font(semibold_font())
                    .color(ink1)
                    .shaping(text::Shaping::Advanced),
            );
            for f in &node.findings {
                let (fa, fs) = health_accent(f.severity, p);
                let mut fc = column![
                    text(&f.title)
                        .size(12.0)
                        .font(semibold_font())
                        .color(fa)
                        .shaping(text::Shaping::Advanced),
                    text(&f.detail)
                        .size(11.5)
                        .color(ink2)
                        .shaping(text::Shaping::Advanced),
                ]
                .spacing(4);
                let mut meta_row = row![].spacing(6).align_y(Alignment::Center);
                if let Some(code) = &f.code_ref {
                    meta_row = meta_row.push(
                        text(format!("代码依据: {code}"))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink3)
                            .shaping(text::Shaping::Advanced),
                    );
                }
                if f.column.is_some() || f.find_value.is_some() {
                    meta_row = meta_row.push(space::horizontal()).push(
                        control(
                            "定位 →",
                            Some(JumpDiagnosisTarget {
                                schema: node.schema.clone(),
                                table: node.table.clone(),
                                column: f.column.clone(),
                                find_value: f.find_value.clone(),
                            }),
                            p,
                        )
                        .padding([2, 7]),
                    );
                }
                fc = fc.push(meta_row);
                body = body.push(
                    container(fc)
                        .padding([8, 10])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(fs, 8.0.into())),
                );
            }
        }

        // Column Code-vs-DB Audit
        if !node.columns.is_empty() {
            body = body.push(
                text(format!("字段代码血缘（{}）", node.columns.len()))
                    .size(12.5)
                    .font(semibold_font())
                    .color(ink1)
                    .shaping(text::Shaping::Advanced),
            );
            for c in &node.columns {
                let (cf, cb) = col_status_colors(c.status, p);
                let refs_txt = if c.code_refs.is_empty() {
                    c.note.clone()
                } else if c.note.is_empty() {
                    c.code_refs.join(", ")
                } else {
                    format!("{} · {}", c.note, c.code_refs.join(", "))
                };
                let col_card = column![
                    row![
                        text(&c.name).size(11.5).font(mono_font()).color(ink1),
                        space::horizontal(),
                        stat_pill(c.status.label().to_owned(), cf, cb),
                    ]
                    .align_y(Alignment::Center),
                    if refs_txt.is_empty() {
                        Element::from(space::vertical().height(0))
                    } else {
                        text(refs_txt)
                            .size(10.5)
                            .color(ink3)
                            .shaping(text::Shaping::Advanced)
                            .into()
                    },
                ]
                .spacing(3);
                body = body.push(
                    container(col_card)
                        .padding([6, 9])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
                );
            }
        }

        // Proposals for selected node
        let node_props: Vec<_> = report
            .proposals
            .iter()
            .filter(|pr| pr.node_id == node.id)
            .collect();
        if !node_props.is_empty() {
            let all_checked = node_props.iter().all(|pr| pr.checked);
            body = body.push(
                row![
                    text(format!("推荐修正草案（{}）", node_props.len()))
                        .size(12.5)
                        .font(semibold_font())
                        .color(ink1)
                        .shaping(text::Shaping::Advanced),
                    space::horizontal(),
                    control(
                        if all_checked { "取消本表" } else { "全选本表" },
                        Some(ToggleNodeProposals(node.id.clone(), !all_checked)),
                        p,
                    )
                    .padding([3, 8]),
                ]
                .align_y(Alignment::Center),
            );
            for prop in node_props {
                let pid = prop.id.clone();
                let mut pc = column![
                    checkbox(prop.checked)
                        .label(format!("[{}] {}", prop.kind.label(), prop.title))
                        .size(15)
                        .text_size(12.0)
                        .text_shaping(text::Shaping::Advanced)
                        .style(paper_checkbox_style(p))
                        .on_toggle(move |v| Message::Db(ToggleDiagnosisProposal(pid.clone(), v))),
                ]
                .spacing(4);

                if let (Some(prev), Some(next)) = (&prop.previous, &prop.proposed) {
                    pc = pc.push(
                        text(format!(
                            "变更: {}  →  {}",
                            value_text(db_display_value(prev)),
                            value_text(db_display_value(next))
                        ))
                        .size(11.0)
                        .font(mono_font())
                        .color(rgba(p.brand_deep))
                        .shaping(text::Shaping::Advanced),
                    );
                }
                if !prop.forward_sql.trim().is_empty() {
                    pc = pc.push(
                        text(format!("SQL: {}", truncate_display_units(prop.forward_sql.trim(), 72)))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink2)
                            .shaping(text::Shaping::Advanced),
                    );
                }
                if !prop.rollback_sql.trim().is_empty() {
                    pc = pc.push(
                        text(format!(
                            "回滚: {}",
                            truncate_display_units(prop.rollback_sql.trim(), 70)
                        ))
                        .size(10.5)
                        .font(mono_font())
                        .color(ink3)
                        .shaping(text::Shaping::Advanced),
                    );
                }
                body = body.push(
                    container(pc)
                        .padding([8, 10])
                        .width(Length::Fill)
                        .style(move |_| {
                            flat_surface(
                                if prop.checked {
                                    p.brand_mist
                                } else {
                                    p.bg_tint_solid
                                },
                                8.0.into(),
                            )
                            .border(Border {
                                color: if prop.checked {
                                    rgba(p.brand).scale_alpha(0.45)
                                } else {
                                    rgba(p.ink_4).scale_alpha(0.2)
                                },
                                width: 1.0,
                                radius: 8.0.into(),
                            })
                        }),
                );
            }
        }
    } else {
        body = body.push(
            text("点击左侧画布中的表/记录卡片查看详情与修正草案。")
                .size(12.0)
                .color(ink3)
                .shaping(text::Shaping::Advanced),
        );
    }

    // Bottom sticky action bar (Draft-Only safe staging; right padding clears floating AI chat FAB)
    let footer = container(
        column![
            text(format!(
                "安全草稿箱 · 已勾选 {total_checked} / {total_props} 项（AI 零直写权限）"
            ))
            .size(11.0)
            .color(ink3)
            .shaping(text::Shaping::Advanced),
            row![
                button(
                    text(format!("审阅修正单与回滚 SQL（{total_checked}）"))
                        .size(12.5)
                        .font(semibold_font())
                        .color(if total_checked > 0 {
                            p.brand_ink
                        } else {
                            ink3
                        })
                        .shaping(text::Shaping::Advanced),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .style(flat_button(
                    if total_checked > 0 {
                        rgba(p.brand)
                    } else {
                        p.bg_tint_solid
                    },
                    rgba(p.brand_deep),
                    p.brand_ink,
                    8.0.into(),
                ))
                .on_press_maybe((total_checked > 0).then_some(Message::Db(PreviewDiagnosisCommit))),
                space::horizontal().width(48),
            ],
        ]
        .spacing(6),
    )
    .padding([10, 12])
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_paper, 8.0.into()));

    container(
        column![
            paper_scroll(body, p)
                .width(Length::Fill)
                .height(Length::Fill),
            footer,
        ]
        .spacing(8)
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fixed(396.0))
    .height(Length::Fill)
    .padding([10, 10])
    .style(move |_| {
        flat_surface(p.bg_paper, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.22),
            width: 1.0,
            radius: 10.0.into(),
        })
    })
    .into()
}
