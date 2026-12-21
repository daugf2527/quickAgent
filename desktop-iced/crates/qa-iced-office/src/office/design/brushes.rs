//! Krita-inspired Brush Presets Docker with live S-curve stroke previews,
//! HSV color selector, and smooth dynamics sliders.

use super::color_picker::view_hsv_color_picker;
use crate::state::{DesignMessage, DesignStudioState, Message};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, canvas, column, container, row, slider, space, text};
use iced::{Alignment, Border, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use rust_design::{BrushPresetId, BrushSettings, Rgba8};

struct BrushStrokePreview {
    settings: BrushSettings,
    color: Rgba8,
    dark: bool,
    compact: bool,
}

impl canvas::Program<Message> for BrushStrokePreview {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let is_eraser = self.settings.preset == BrushPresetId::SoftEraser;

        // Subtle studio preview backdrop (checkerboard for eraser)
        if is_eraser {
            let cell = 6.0;
            let c1 = if self.dark {
                Color::from_rgb8(0x28, 0x2F, 0x38)
            } else {
                Color::from_rgb8(0xE2, 0xE8, 0xF0)
            };
            let c2 = if self.dark {
                Color::from_rgb8(0x1E, 0x24, 0x2B)
            } else {
                Color::from_rgb8(0xF8, 0xFA, 0xFC)
            };
            let cols = (bounds.width / cell).ceil() as usize;
            let rows = (bounds.height / cell).ceil() as usize;
            for r in 0..rows {
                for c in 0..cols {
                    frame.fill_rectangle(
                        Point::new(c as f32 * cell, r as f32 * cell),
                        Size::new(cell, cell),
                        if (r + c) % 2 == 0 { c1 } else { c2 },
                    );
                }
            }
        } else {
            let bg = if self.dark {
                Color::from_rgb8(0x18, 0x1D, 0x22)
            } else {
                Color::from_rgb8(0xFA, 0xFC, 0xFB)
            };
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);
        }

        // Draw authentic S-curve brush dabs matching the preset's nib/grain/scatter/taper
        let pad_x = if self.compact { 10.0 } else { 18.0 };
        let w = (bounds.width - pad_x * 2.0).max(16.0);
        let mid_y = bounds.height * 0.52;
        let amp = (bounds.height * 0.24).clamp(4.0, 14.0);
        let base_r = if self.compact {
            (self.settings.radius * 0.34).clamp(2.0, 8.5)
        } else {
            (self.settings.radius * 0.55).clamp(2.5, 16.0)
        };
        if self.settings.preset == BrushPresetId::FlowLine
            || (!self.compact && self.settings.preset == BrushPresetId::Watercolor)
        {
            // Preview the real footprint and paper response, not translucent stamps.
            let mut brush = self.settings;
            brush.radius = base_r;
            let points: Vec<_> = (0..=64).map(|i| {
                let t = i as f32 / 64.0;
                [pad_x + t * w, mid_y - (t * std::f32::consts::TAU).sin() * amp]
            }).collect();
            let mut bitmap = rust_design::TiledBitmap::new();
            bitmap.stroke_path_with_brush(&points, &brush, self.color, false);
            let size = rust_design::raster::TILE_SIZE as u32;
            for ((x, y), tile) in bitmap.tiles {
                let rect = Rectangle::new(Point::new(x as f32 * size as f32, y as f32 * size as f32),
                    Size::new(size as f32, size as f32));
                let handle = iced::widget::image::Handle::from_rgba(size, size, (*tile).clone());
                frame.draw_image(rect, &handle);
            }
            return vec![frame.into_geometry()];
        }
        let steps = if self.settings.scatter > 0.8 { 18 } else { 52 };
        let is_clean_water = self.settings.preset == BrushPresetId::CleanWater;
        let draw_col = if is_eraser {
            Color::from_rgba8(255, 255, 255, 0.92)
        } else if is_clean_water {
            if self.dark {
                Color::from_rgba8(125, 206, 245, 0.72)
            } else {
                Color::from_rgba8(82, 168, 224, 0.62)
            }
        } else {
            Color::from_rgb8(self.color.r, self.color.g, self.color.b)
        };

        let round = self.settings.roundness.clamp(0.18, 1.0);

        if self.settings.preset.is_hatch() {
            // Render crisp angled parallel (or 60° diamond cross) pencil hatch lines along the S-curve!
            let is_cross = self.settings.preset == BrushPresetId::CrossHatch;
            let band_r = if self.compact { 7.0 } else { (self.settings.radius * 0.44).clamp(7.0, 15.0) };
            let line_step = if self.compact { 3.6 } else { (3.2 + self.settings.spacing * 6.5).clamp(3.2, 8.5) };
            let draw_pass = |frame: &mut canvas::Frame, deg: f32, alpha: f32, step: f32| {
                let rad = deg.to_radians();
                let (sa, ca) = rad.sin_cos();
                let count = ((w / step).ceil() as usize).max(6);
                for k in 0..=count {
                    let t = k as f32 / count as f32;
                    let cx = pad_x + t * w;
                    let cy = mid_y - (t * std::f32::consts::TAU).sin() * amp;
                    let taper_mul = (t.min(1.0 - t) / 0.18).clamp(0.28, 1.0);
                    let half = band_r * taper_mul;
                    let p0 = Point::new(cx - ca * half, cy - sa * half);
                    let p1 = Point::new(cx + ca * half, cy + sa * half);
                    frame.stroke(
                        &canvas::Path::line(p0, p1),
                        canvas::Stroke::default()
                            .with_color(draw_col.scale_alpha(alpha * taper_mul))
                            .with_width(if self.compact { 1.0 } else { 1.25 }),
                    );
                }
            };
            let base_a = (self.settings.opacity * 0.85).clamp(0.25, 0.92);
            draw_pass(&mut frame, self.settings.angle_deg, base_a, line_step);
            if is_cross {
                draw_pass(&mut frame, self.settings.angle_deg + 58.0, base_a * 0.72, line_step * 1.15);
            }
            return vec![frame.into_geometry()];
        }

        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let mut x = pad_x + t * w;
            let mut y = mid_y - (t * std::f32::consts::TAU).sin() * amp;
            let taper_mul = if self.settings.taper {
                (t.min(1.0 - t) / 0.18).clamp(0.24, 1.0)
            } else {
                1.0
            };
            let mut r = base_r * taper_mul;
            if self.settings.scatter > 0.05 {
                let h1 = ((i as u32).wrapping_mul(2654435761) ^ 0x5A17) as f32 / u32::MAX as f32;
                let h2 = ((i as u32).wrapping_mul(1597334677) ^ 0x3C6E) as f32 / u32::MAX as f32;
                let spread = (self.settings.scatter * 4.5).min(bounds.height * 0.34);
                x += (h1 * 2.0 - 1.0) * spread;
                y += (h2 * 2.0 - 1.0) * spread;
                if self.settings.scatter > 0.8 {
                    r *= 0.45 + 0.8 * h1;
                }
            }
            let dab_alpha = (self.settings.opacity * if self.settings.hardness < 0.35 { 0.32 } else { 0.72 })
                .clamp(0.12, 0.95);

            // Soft outer halo for airbrush / watercolor
            if self.settings.hardness < 0.55 {
                let halo_r = r * 1.45;
                frame.fill(
                    &canvas::Path::circle(Point::new(x, y), halo_r),
                    draw_col.scale_alpha(dab_alpha * 0.28),
                );
            }
            if round < 0.85 {
                let (sin_a, cos_a) = self.settings.nib_angle_at(t).to_radians().sin_cos();
                // Rotated elliptical / calligraphic chisel dab
                let dab_path = canvas::Path::new(|p| {
                    let segs = 12;
                    for k in 0..segs {
                        let a = k as f32 * std::f32::consts::TAU / segs as f32;
                        let lx = a.cos() * r;
                        let ly = a.sin() * r * round;
                        let px = x + lx * cos_a - ly * sin_a;
                        let py = y + lx * sin_a + ly * cos_a;
                        if k == 0 {
                            p.move_to(Point::new(px, py));
                        } else {
                            p.line_to(Point::new(px, py));
                        }
                    }
                    p.close();
                });
                frame.fill(&dab_path, draw_col.scale_alpha(dab_alpha));
            } else {
                frame.fill(
                    &canvas::Path::circle(Point::new(x, y), r.max(1.2)),
                    draw_col.scale_alpha(dab_alpha),
                );
            }
            // Paper grain speckles for charcoal / watercolor
            if self.settings.grain > 0.25 && i % 2 == 0 {
                let gx = x + (((i * 37) % 11) as f32 - 5.0) * 0.7;
                let gy = y + (((i * 53) % 11) as f32 - 5.0) * 0.7;
                frame.fill(
                    &canvas::Path::circle(Point::new(gx, gy), (r * 0.25).max(0.8)),
                    draw_col.scale_alpha(0.35),
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

fn slider_row<'a>(
    label: &'static str,
    val_text: String,
    range: std::ops::RangeInclusive<f32>,
    value: f32,
    step: f32,
    p: Palette,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message> {
    let ink2 = rgba(p.ink_2);
    let ink1 = rgba(p.ink_1);
    let brand = rgba(p.brand);
    let rail_bg = rgba(p.ink_4).scale_alpha(0.35);

    column![
        row![
            text(label)
                .size(11.0)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            space::horizontal(),
            text(val_text).size(10.5).font(mono_font()).color(ink1),
        ]
        .align_y(Alignment::Center),
        slider(range, value, on_change)
            .step(step)
            .width(Length::Fill)
            .height(16.0)
            .style(move |_, _| slider::Style {
                rail: slider::Rail {
                    backgrounds: (brand.into(), rail_bg.into()),
                    width: 4.0,
                    border: Border {
                        radius: 2.0.into(),
                        ..Border::default()
                    },
                },
                handle: slider::Handle {
                    shape: slider::HandleShape::Circle { radius: 6.0 },
                    background: Color::WHITE.into(),
                    border_width: 1.8,
                    border_color: brand,
                },
            }),
    ]
    .spacing(2)
    .width(Length::Fill)
    .into()
}

fn watercolor_controls<'a>(brush: BrushSettings, p: Palette) -> Element<'a, Message> {
    use rust_design::{WatercolorStyle, WatercolorTexture};
    let mut controls = column![
        text("水彩材质").size(11.0).font(bold_font())
            .shaping(text::Shaping::Advanced).color(rgba(p.ink_3)),
    ].spacing(7).width(Length::Fill);
    for pair in WatercolorStyle::ALL.chunks(2) {
        let mut choices = row![].spacing(6);
        for &style in pair {
            let mut sample = brush;
            style.apply(&mut sample);
            let active = sample == brush;
            let bg = if active { p.brand_soft } else { p.bg_tint_solid };
            let ink = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
            let label = text(style.label()).size(11.0).font(semibold_font())
                .shaping(text::Shaping::Advanced).width(Length::Fill).center();
            choices = choices.push(
                button(label).padding([6, 4]).width(Length::FillPortion(1))
                    .style(flat_button(bg, p.bg_tint_hover, ink, 6.0.into()))
                    .on_press(Message::Design(DesignMessage::SelectWatercolorStyle(style))),
            );
        }
        controls = controls.push(choices);
    }
    let current = brush.watercolor;
    let adjust = |t| Message::Design(DesignMessage::SetWatercolorTexture(t));
    let percent = |v: f32| format!("{:.0}%", v * 100.0);
    controls
        .push(slider_row("回流强度", percent(current.backrun_strength), 0.0..=1.0,
            current.backrun_strength, 0.01, p, move |backrun_strength| {
                adjust(WatercolorTexture { backrun_strength, ..current })
            }))
        .push(slider_row("回流尺度 · 细纹 → 大水花", percent(current.backrun_scale), 0.0..=1.0,
            current.backrun_scale, 0.01, p, move |backrun_scale| {
                adjust(WatercolorTexture { backrun_scale, ..current })
            }))
        .push(slider_row("颜料沉积", percent(current.sediment), 0.0..=1.0,
            current.sediment, 0.01, p, move |sediment| {
                adjust(WatercolorTexture { sediment, ..current })
            }))
        .push(slider_row("湿边积色", percent(current.wet_edge), 0.0..=1.0,
            current.wet_edge, 0.01, p, move |wet_edge| {
                adjust(WatercolorTexture { wet_edge, ..current })
            }))
        .push(slider_row("毛细扩散", percent(current.capillary), 0.0..=1.0,
            current.capillary, 0.01, p, move |capillary| {
                adjust(WatercolorTexture { capillary, ..current })
            }))
        .push(slider_row("纸张粗糙度", percent(current.paper_roughness), 0.0..=1.0,
            current.paper_roughness, 0.01, p, move |paper_roughness| {
                adjust(WatercolorTexture { paper_roughness, ..current })
            }))
        .into()
}

pub fn view_brushes_panel<'a>(st: &'a DesignStudioState, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let dark = p.bg_paper.r < 0.5;
    let border_c = rgba(p.ink_4).scale_alpha(0.32);

    // 1. Live Large Stroke Preview Banner
    let live_preview = container(
        column![
            row![
                text(st.active_brush_display_name())
                    .size(12.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                text(format!(
                    "{:.0}px · {:.0}%",
                    st.brush_radius,
                    st.brush.opacity * 100.0
                ))
                .size(10.5)
                .font(mono_font())
                .color(brand_deep),
            ]
            .align_y(Alignment::Center),
            container(
                canvas::Canvas::new(BrushStrokePreview {
                    settings: st.brush,
                    color: st.brush_color,
                    dark,
                    compact: false,
                })
                .width(Length::Fill)
                .height(Length::Fixed(52.0)),
            )
            .style(move |_| flat_surface(p.bg_paper, 8.0.into()))
            .clip(true),
        ]
        .spacing(6),
    )
    .padding(8)
    .style(move |_| flat_surface(p.bg_tint_panel, 10.0.into()));

    // 2. Built-in brush grid
    let mut preset_grid = column![].spacing(6).width(Length::Fill);
    for pair in BrushPresetId::ALL.chunks(2) {
        let mut r = row![].spacing(6).width(Length::Fill);
        for &preset in pair {
            let active = st.active_imported_brush_id.is_none() && st.brush.preset == preset;
            let p_settings = preset.default_settings();
            let card_bg = if active { p.brand_soft } else { p.bg_tint_panel };
            let card = button(
                column![
                    container(
                        canvas::Canvas::new(BrushStrokePreview {
                            settings: p_settings,
                            color: if active { st.brush_color } else { Rgba8::rgb(29, 158, 117) },
                            dark,
                            compact: true,
                        })
                        .width(Length::Fill)
                        .height(Length::Fixed(28.0)),
                    )
                    .style(move |_| flat_surface(p.bg_paper, 6.0.into()))
                    .clip(true),
                    text(preset.label())
                        .size(11.0)
                        .font(if active { bold_font() } else { semibold_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink1 }),
                    text(preset.subtitle())
                        .size(9.5)
                        .font(ui_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(3)
                .width(Length::Fill),
            )
            .width(Length::FillPortion(1))
            .padding([7, 8])
            .style(flat_button(card_bg, p.bg_tint_hover, ink1, 9.0.into()))
            .on_press(Message::Design(DesignMessage::SelectBrushPreset(preset)));
            r = r.push(card);
        }
        if pair.len() == 1 {
            r = r.push(space().width(Length::FillPortion(1)));
        }
        preset_grid = preset_grid.push(r);
    }

    let mut flow_controls = column![].spacing(7).width(Length::Fill);
    if st.brush.preset == BrushPresetId::Watercolor && st.active_imported_brush().is_none() {
        flow_controls = flow_controls.push(watercolor_controls(st.brush, p));
    } else if st.brush.preset == BrushPresetId::FlowLine {
        let f = st.brush.flow;
        let (rise, fall) = f.ramps();
        let mut shapes = row![].spacing(3).width(Length::Fill);
        for shape in rust_design::FlowShape::ALL {
            let active = f.shape == shape;
            let bg = if active { p.brand_soft } else { p.bg_tint_solid };
            let label = text(shape.label()).size(10.5).font(semibold_font())
                .shaping(text::Shaping::Advanced).center();
            shapes = shapes.push(button(label).padding([5, 4])
                .width(Length::FillPortion(if shape == rust_design::FlowShape::LongLeaf { 3 } else { 2 }))
                .style(flat_button(bg, p.bg_tint_hover, if active { brand_deep } else { ink2 }, 6.0.into()))
                .on_press(Message::Design(DesignMessage::SetBrushFlow(shape.profile()))));
        }
        let change = |v| Message::Design(DesignMessage::SetBrushFlow(v));
        let pct = |v: f32| format!("{:.0}%", v * 100.0);
        flow_controls = flow_controls.push(shapes)
            .push(slider_row("起锋长度", pct(rise), 0.0..=1.0, rise, 0.01, p, move |v| {
                change(f.with_ramps(v, fall))
            }))
            .push(slider_row("收锋长度", pct(fall), 0.0..=1.0, fall, 0.01, p, move |v| {
                change(f.with_ramps(rise.min(1.0 - v), v))
            }))
            .push(slider_row("最宽位置", pct(f.peak), 0.0..=1.0, f.peak, 0.01, p, move |v| {
                let plateau = f.plateau.min(2.0 * v.min(1.0 - v));
                change(rust_design::FlowProfile { peak: v, plateau, ..f })
            }))
            .push(slider_row("中段等宽", pct(f.plateau), 0.0..=1.0, f.plateau, 0.01, p, move |v| {
                let peak = f.peak.clamp(v * 0.5, 1.0 - v * 0.5);
                change(rust_design::FlowProfile { peak, plateau: v, ..f })
            }))
            .push(slider_row("渐宽曲线 · 越大越慢", format!("{:.2}", f.curve), 0.5..=3.0,
                f.curve, 0.05, p, move |curve| change(rust_design::FlowProfile { curve, ..f })))
            .push(slider_row("宽处淡  /  匀色  /  宽处深", format!("{:+.0}%", f.ink * 100.0),
                -1.0..=1.0, f.ink, 0.02, p, move |ink| change(rust_design::FlowProfile { ink, ..f })));
    }

    // 3. Smooth Krita Brush Dynamics Sliders
    let taper_btn = button(
        text(if st.brush.taper { "压感收尖：开" } else { "压感收尖：关" })
            .size(10.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(if st.brush.taper { brand_deep } else { ink2 }),
    )
    .padding([4, 9])
    .style(flat_button(
        if st.brush.taper { p.brand_soft } else { p.bg_tint_solid },
        p.bg_tint_hover,
        ink1,
        6.0.into(),
    ))
    .on_press(Message::Design(DesignMessage::ToggleBrushTaper));

    let dynamics = column![
        row![
            text("笔刷动力学")
                .size(11.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            taper_btn,
        ]
        .align_y(Alignment::Center),
        slider_row(
            "笔刷大小",
            format!("{:.1} px", st.brush_radius),
            1.0..=96.0,
            st.brush_radius,
            0.5,
            p,
            |v| Message::Design(DesignMessage::SetBrushRadius(v)),
        ),
        slider_row(
            "流量 / 不透明度",
            format!("{:.0}%", st.brush.opacity * 100.0),
            0.05..=1.0,
            st.brush.opacity,
            0.01,
            p,
            |v| Message::Design(DesignMessage::SetBrushOpacity(v)),
        ),
        slider_row(
            "拉绳防抖（鼠标平滑）",
            format!("{:.0}%", st.brush_stabilizer * 100.0),
            0.0..=1.0,
            st.brush_stabilizer,
            0.05,
            p,
            |v| Message::Design(DesignMessage::SetBrushStabilizer(v)),
        ),
        slider_row(
            "边缘硬度",
            format!("{:.0}%", st.brush_hardness * 100.0),
            0.0..=1.0,
            st.brush_hardness,
            0.02,
            p,
            |v| Message::Design(DesignMessage::SetBrushHardness(v)),
        ),
        slider_row(
            "笔尖扁平度",
            format!("{:.0}%", st.brush.roundness * 100.0),
            0.15..=1.0,
            st.brush.roundness,
            0.02,
            p,
            |v| Message::Design(DesignMessage::SetBrushRoundness(v)),
        ),
        slider_row(
            if st.brush.preset.is_hatch() {
                "排线角度"
            } else {
                "笔尖角度"
            },
            format!("{:.0}°", st.brush.angle_deg),
            -90.0..=90.0,
            st.brush.angle_deg,
            1.0,
            p,
            |v| Message::Design(DesignMessage::SetBrushAngle(v)),
        ),
        row![
            text("快捷角度")
                .size(10.0)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            button(text("-45°").size(10.0).font(mono_font()).color(if (st.brush.angle_deg + 45.0).abs() < 2.0 { brand_deep } else { ink2 }))
                .padding([2, 6])
                .style(flat_button(if (st.brush.angle_deg + 45.0).abs() < 2.0 { p.brand_soft } else { p.bg_tint_solid }, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Design(DesignMessage::SetBrushAngle(-45.0))),
            button(text("+45°").size(10.0).font(mono_font()).color(if (st.brush.angle_deg - 45.0).abs() < 2.0 { brand_deep } else { ink2 }))
                .padding([2, 6])
                .style(flat_button(if (st.brush.angle_deg - 45.0).abs() < 2.0 { p.brand_soft } else { p.bg_tint_solid }, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Design(DesignMessage::SetBrushAngle(45.0))),
            button(text("0°").size(10.0).font(mono_font()).color(if st.brush.angle_deg.abs() < 2.0 { brand_deep } else { ink2 }))
                .padding([2, 6])
                .style(flat_button(if st.brush.angle_deg.abs() < 2.0 { p.brand_soft } else { p.bg_tint_solid }, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Design(DesignMessage::SetBrushAngle(0.0))),
            button(text("90°").size(10.0).font(mono_font()).color(if (st.brush.angle_deg - 90.0).abs() < 2.0 { brand_deep } else { ink2 }))
                .padding([2, 6])
                .style(flat_button(if (st.brush.angle_deg - 90.0).abs() < 2.0 { p.brand_soft } else { p.bg_tint_solid }, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Design(DesignMessage::SetBrushAngle(90.0))),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
        slider_row(
            "纸纹颗粒",
            format!("{:.0}%", st.brush.grain * 100.0),
            0.0..=1.0,
            st.brush.grain,
            0.02,
            p,
            |v| Message::Design(DesignMessage::SetBrushGrain(v)),
        ),
        slider_row(
            "散点散布",
            format!("{:.0}%", st.brush.scatter * 100.0),
            0.0..=2.5,
            st.brush.scatter,
            0.05,
            p,
            |v| Message::Design(DesignMessage::SetBrushScatter(v)),
        ),
        slider_row(
            "笔触间距",
            format!("{:.0}%", st.brush.spacing * 100.0),
            0.08..=2.0,
            st.brush.spacing,
            0.02,
            p,
            |v| Message::Design(DesignMessage::SetBrushSpacing(v)),
        ),
        slider_row(
            match st.brush.preset {
                BrushPresetId::Watercolor => "湿纸渗色",
                BrushPresetId::CleanWater => "清水润化",
                _ => "湿混色（Oklab）",
            },
            format!("{:.0}%", st.brush.wet_mix * 100.0),
            0.0..=1.0,
            st.brush.wet_mix,
            0.02,
            p,
            |v| Message::Design(DesignMessage::SetBrushWetMix(v)),
        ),
        slider_row(
            "色相抖动",
            format!("±{:.1}°", st.brush.hue_jitter),
            0.0..=24.0,
            st.brush.hue_jitter,
            0.5,
            p,
            |v| Message::Design(DesignMessage::SetBrushHueJitter(v)),
        ),
        slider_row(
            "干笔飞白",
            format!("{:.0}%", st.brush.dry_edge * 100.0),
            0.0..=1.0,
            st.brush.dry_edge,
            0.02,
            p,
            |v| Message::Design(DesignMessage::SetBrushDryEdge(v)),
        ),
    ]
    .spacing(7);

    let dynamics = if matches!(
        st.brush.preset,
        BrushPresetId::Watercolor | BrushPresetId::CleanWater
    ) && st.active_imported_brush().is_none()
    {
        let d = dynamics.push(slider_row(
            "笔腹含水量",
            format!("{:.0}%", st.brush.water_load * 100.0),
            0.0..=1.0,
            st.brush.water_load,
            0.02,
            p,
            |v| Message::Design(DesignMessage::SetBrushWaterLoad(v)),
        ));
        if st.brush.preset == BrushPresetId::Watercolor {
            d.push(slider_row(
                "颜料消耗",
                format!("{:.0}%", st.brush.pigment_depletion * 100.0),
                0.0..=1.0,
                st.brush.pigment_depletion,
                0.02,
                p,
                |v| Message::Design(DesignMessage::SetBrushPigmentDepletion(v)),
            ))
        } else {
            d
        }
    } else {
        dynamics
    };

    let dynamics = if st.brush.preset.supports_nib_turn() && st.active_imported_brush().is_none() {
        dynamics.push(slider_row(
            "转锋幅度 · 笔中转动后回正",
            format!("{:+.0}°", st.brush.turn_deg),
            -180.0..=180.0,
            st.brush.turn_deg,
            1.0,
            p,
            |v| Message::Design(DesignMessage::SetBrushTurn(v)),
        ))
    } else {
        dynamics
    };

    // 4. Krita HSV Color Selector + active swatch readout
    let cur_c = Color::from_rgb8(st.brush_color.r, st.brush_color.g, st.brush_color.b);
    let color_section = column![
        row![
            text("HSV 调色盘")
                .size(11.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            container(space::horizontal())
                .width(Length::Fixed(18.0))
                .height(Length::Fixed(14.0))
                .style(move |_| {
                    flat_surface(cur_c, 4.0.into()).border(Border {
                        color: border_c,
                        width: 1.0,
                        radius: 4.0.into(),
                    })
                }),
            text(st.brush_color.to_hex())
                .size(10.5)
                .font(mono_font())
                .color(ink1),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        view_hsv_color_picker(st.hsv, p, 128.0),
    ]
    .spacing(6);

    // 2b. Imported Krita / Photoshop Brush Library (`.bundle` / `.kpp` / `.gbr` / `.gih` / `.abr`)
    let mut imported_section = column![
        row![
            text(format!("Krita / PS 笔刷库（{} 支）", st.imported_brushes.len()))
                .size(11.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            button(
                text("+ 导入笔刷包")
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 8])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Design(DesignMessage::ImportBrushPack)),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(6)
    .width(Length::Fill);

    if st.imported_brushes.is_empty() {
        imported_section = imported_section.push(
            container(
                text("支持直接导入 Krita (.bundle / .kpp / .gbr / .gih) 与 Photoshop (.abr) 笔刷包")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([8, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_panel, 8.0.into())),
        );
    } else {
        for pair in st.imported_brushes.chunks(2) {
            let mut r = row![].spacing(6).width(Length::Fill);
            for b in pair {
                let active = st.active_imported_brush_id.as_deref() == Some(b.id.as_str());
                let card_bg = if active { p.brand_soft } else { p.bg_tint_panel };
                let role = if b.is_eraser {
                    "橡皮"
                } else if b.is_smudge {
                    "涂抹擦笔"
                } else if b.is_watercolor {
                    "水彩湿边"
                } else if b.paper_texture.is_some() {
                    "纸纹笔尖"
                } else {
                    "贴图笔尖"
                };
                let sub = format!("{} · {}", b.pack_name, role);
                let id_clone = b.id.clone();
                let card = button(
                    column![
                        text(b.name.clone())
                            .size(10.8)
                            .font(if active { bold_font() } else { semibold_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if active { brand_deep } else { ink1 }),
                        text(sub)
                            .size(9.3)
                            .font(ui_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                )
                .width(Length::FillPortion(1))
                .padding([7, 8])
                .style(flat_button(card_bg, p.bg_tint_hover, ink1, 9.0.into()))
                .on_press(Message::Design(DesignMessage::SelectImportedBrush(id_clone)));
                r = r.push(card);
            }
            if pair.len() == 1 {
                r = r.push(space().width(Length::FillPortion(1)));
            }
            imported_section = imported_section.push(r);
        }
    }

    paper_scroll(
        column![
            live_preview,
            flow_controls,
            imported_section,
            text(format!("内置笔刷预设（{} 款）", BrushPresetId::ALL.len()))
                .size(11.0)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            preset_grid,
            color_section,
            dynamics,
        ]
        .spacing(10)
        .padding(iced::Padding {
            top: 0.0,
            right: 4.0,
            bottom: 24.0,
            left: 0.0,
        })
        .width(Length::Fill),
        p,
    )
    .height(Length::Fill)
    .into()
}
