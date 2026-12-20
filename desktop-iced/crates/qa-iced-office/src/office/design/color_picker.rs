//! Interactive Krita-style 2D HSV Saturation-Value Square + Rainbow Hue Strip,
//! plus the PS/Krita-style overlapping Foreground/Secondary swatch & floating popover.

use super::tool_icons::{StudioChromeIcon, chrome_icon};
use crate::state::{
    DesignColorPickerTarget, DesignMessage, DesignPosterMsg, DesignStudioState, Message,
    hsv_to_rgb,
};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, canvas, column, container, opaque, row, space, stack, text, tooltip};
use iced::{
    Alignment, Border, Color, Element, Length, Padding, Point, Rectangle, Renderer, Shadow, Size,
    Theme, Vector, mouse,
};
use rust_design::Rgba8;

#[derive(Debug, Default)]
pub struct ColorPickerInteraction {
    dragging_sv: bool,
    dragging_hue: bool,
}

struct HsvPickerProgram {
    hsv: [f32; 3],
    dark: bool,
    popover_mode: bool,
}

impl HsvPickerProgram {
    fn sv_rect(bounds: Rectangle) -> Rectangle {
        let hue_h = 16.0;
        let gap = 8.0;
        Rectangle {
            x: 0.0,
            y: 0.0,
            width: bounds.width.max(20.0),
            height: (bounds.height - hue_h - gap).max(40.0),
        }
    }

    fn hue_rect(bounds: Rectangle) -> Rectangle {
        let sv = Self::sv_rect(bounds);
        Rectangle {
            x: 0.0,
            y: sv.height + 8.0,
            width: bounds.width.max(20.0),
            height: 16.0,
        }
    }

    fn pick_sv(&self, pos: Point, sv: Rectangle) -> Message {
        let s = ((pos.x - sv.x) / sv.width).clamp(0.0, 1.0);
        let v = (1.0 - (pos.y - sv.y) / sv.height).clamp(0.0, 1.0);
        if self.popover_mode {
            Message::Design(DesignMessage::Poster(DesignPosterMsg::SetPopoverHsv {
                h: self.hsv[0],
                s,
                v,
            }))
        } else {
            Message::Design(DesignMessage::SetHsv {
                h: self.hsv[0],
                s,
                v,
            })
        }
    }

    fn pick_hue(&self, pos: Point, hr: Rectangle) -> Message {
        let h = (((pos.x - hr.x) / hr.width).clamp(0.0, 0.999) * 360.0).clamp(0.0, 359.5);
        if self.popover_mode {
            Message::Design(DesignMessage::Poster(DesignPosterMsg::SetPopoverHsv {
                h,
                s: self.hsv[1],
                v: self.hsv[2],
            }))
        } else {
            Message::Design(DesignMessage::SetHsv {
                h,
                s: self.hsv[1],
                v: self.hsv[2],
            })
        }
    }
}

impl canvas::Program<Message> for HsvPickerProgram {
    type State = ColorPickerInteraction;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let sv = Self::sv_rect(bounds);
        let hr = Self::hue_rect(bounds);
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if sv.contains(pos) {
                    state.dragging_sv = true;
                    state.dragging_hue = false;
                    return Some(canvas::Action::publish(self.pick_sv(pos, sv)).and_capture());
                }
                if hr.contains(pos) {
                    state.dragging_hue = true;
                    state.dragging_sv = false;
                    return Some(canvas::Action::publish(self.pick_hue(pos, hr)).and_capture());
                }
                None
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let pos = cursor.position_in(bounds)?;
                if state.dragging_sv {
                    return Some(canvas::Action::publish(self.pick_sv(pos, sv)).and_capture());
                }
                if state.dragging_hue {
                    return Some(canvas::Action::publish(self.pick_hue(pos, hr)).and_capture());
                }
                None
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.dragging_sv || state.dragging_hue {
                    state.dragging_sv = false;
                    state.dragging_hue = false;
                    return Some(canvas::Action::capture());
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
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let sv = Self::sv_rect(bounds);
        let hr = Self::hue_rect(bounds);

        // 1. 2D Saturation-Value smooth tile grid
        let cols = 22usize;
        let rows = 16usize;
        let cw = sv.width / cols as f32;
        let ch = sv.height / rows as f32;
        for row in 0..rows {
            let v = 1.0 - (row as f32 + 0.5) / rows as f32;
            for col in 0..cols {
                let s = (col as f32 + 0.5) / cols as f32;
                let c = hsv_to_rgb(self.hsv[0], s, v);
                frame.fill_rectangle(
                    Point::new(sv.x + col as f32 * cw, sv.y + row as f32 * ch),
                    Size::new(cw + 0.75, ch + 0.75),
                    Color::from_rgb8(c.r, c.g, c.b),
                );
            }
        }
        let border_c = if self.dark {
            Color::from_rgba8(255, 255, 255, 0.16)
        } else {
            Color::from_rgba8(15, 23, 42, 0.16)
        };
        frame.stroke(
            &canvas::Path::rectangle(sv.position(), sv.size()),
            canvas::Stroke::default().with_color(border_c).with_width(1.0),
        );

        // Active S-V picker reticle
        let rx = sv.x + self.hsv[1].clamp(0.0, 1.0) * sv.width;
        let ry = sv.y + (1.0 - self.hsv[2].clamp(0.0, 1.0)) * sv.height;
        frame.stroke(
            &canvas::Path::circle(Point::new(rx, ry), 6.0),
            canvas::Stroke::default()
                .with_color(Color::from_rgba8(0, 0, 0, 0.65))
                .with_width(2.2),
        );
        frame.stroke(
            &canvas::Path::circle(Point::new(rx, ry), 5.0),
            canvas::Stroke::default()
                .with_color(Color::WHITE)
                .with_width(1.8),
        );

        // 2. Full-spectrum Rainbow Hue strip
        let h_steps = 36usize;
        let hw = hr.width / h_steps as f32;
        for i in 0..h_steps {
            let hue = (i as f32 / h_steps as f32) * 360.0;
            let c = hsv_to_rgb(hue, 1.0, 1.0);
            frame.fill_rectangle(
                Point::new(hr.x + i as f32 * hw, hr.y),
                Size::new(hw + 0.75, hr.height),
                Color::from_rgb8(c.r, c.g, c.b),
            );
        }
        frame.stroke(
            &canvas::Path::rectangle(hr.position(), hr.size()),
            canvas::Stroke::default().with_color(border_c).with_width(1.0),
        );

        // Active Hue thumb
        let hx = hr.x + (self.hsv[0].rem_euclid(360.0) / 360.0) * hr.width;
        let thumb = Rectangle::new(Point::new(hx - 3.0, hr.y - 1.5), Size::new(6.0, hr.height + 3.0));
        frame.fill_rectangle(thumb.position(), thumb.size(), Color::WHITE);
        frame.stroke(
            &canvas::Path::rectangle(thumb.position(), thumb.size()),
            canvas::Stroke::default()
                .with_color(Color::from_rgba8(15, 23, 42, 0.75))
                .with_width(1.4),
        );

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.position_in(bounds).is_some() {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::default()
        }
    }
}

pub fn view_hsv_color_picker<'a>(hsv: [f32; 3], p: Palette, height: f32) -> Element<'a, Message> {
    canvas::Canvas::new(HsvPickerProgram {
        hsv,
        dark: p.bg_paper.r < 0.5,
        popover_mode: false,
    })
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .into()
}

fn view_popover_hsv_picker<'a>(hsv: [f32; 3], p: Palette, height: f32) -> Element<'a, Message> {
    canvas::Canvas::new(HsvPickerProgram {
        hsv,
        dark: p.bg_paper.r < 0.5,
        popover_mode: true,
    })
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .into()
}

/// PS / Krita-style overlapping Foreground (top-left, in front) & Secondary/Stroke
/// (bottom-right, behind) color swatch widget for the left 48px tool rail.
pub fn view_fg_bg_swatch_widget<'a>(
    st: &'a DesignStudioState,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let fg_rgba = if st.editing_layer_mask {
        st.brush_color
    } else {
        st.active_fill
    };
    let bg_rgba = st.active_stroke;
    let fg_c = Color::from_rgb8(fg_rgba.r, fg_rgba.g, fg_rgba.b);
    let bg_c = Color::from_rgb8(bg_rgba.r, bg_rgba.g, bg_rgba.b);
    let fg_editing = st.color_popover == Some(DesignColorPickerTarget::Foreground);
    let bg_editing = st.color_popover == Some(DesignColorPickerTarget::Secondary);
    let neutral_border = if p.bg_paper.r < 0.5 {
        Color::from_rgba8(255, 255, 255, 0.42)
    } else {
        Color::from_rgba8(15, 23, 42, 0.36)
    };
    let fg_border = if fg_editing { brand } else { neutral_border };
    let bg_border = if bg_editing { brand } else { neutral_border };

    // Secondary / Stroke swatch (bottom-right, behind)
    let secondary_btn = tooltip(
        button(space::horizontal())
            .width(Length::Fixed(22.0))
            .height(Length::Fixed(22.0))
            .style(move |_, _| button::Style {
                background: Some(bg_c.into()),
                border: Border {
                    color: bg_border,
                    width: if bg_editing { 2.0 } else { 1.4 },
                    radius: 5.0.into(),
                },
                ..button::Style::default()
            })
            .on_press(Message::Design(DesignMessage::Poster(
                DesignPosterMsg::ToggleColorPopover(DesignColorPickerTarget::Secondary),
            ))),
        container(
            text(format!(
                "副色 / 描边 {}（点击打开拾色器）",
                bg_rgba.to_hex()
            ))
            .size(10.5)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        )
        .padding([4, 8])
        .style(move |_| flat_surface(p.bg_paper, 6.0.into())),
        tooltip::Position::Right,
    );

    // Foreground swatch (top-left, clearly layered on top with a paper-halo cutout)
    let fg_tip = if st.editing_layer_mask {
        format!("蒙版画笔 {}（黑擦隐 / 白恢复，点击选色）", fg_rgba.to_hex())
    } else {
        format!(
            "前景色（画笔·铅笔）{}（点击打开拾色器）",
            fg_rgba.to_hex()
        )
    };
    let fg_btn = tooltip(
        container(
            button(space::horizontal())
                .width(Length::Fixed(23.0))
                .height(Length::Fixed(23.0))
                .style(move |_, _| button::Style {
                    background: Some(fg_c.into()),
                    border: Border {
                        color: fg_border,
                        width: if fg_editing { 2.2 } else { 1.4 },
                        radius: 5.0.into(),
                    },
                    ..button::Style::default()
                })
                .on_press(Message::Design(DesignMessage::Poster(
                    DesignPosterMsg::ToggleColorPopover(DesignColorPickerTarget::Foreground),
                ))),
        )
        .padding(1.5)
        .style(move |_| flat_surface(p.bg_paper, 6.5.into())),
        container(
            text(fg_tip)
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([4, 8])
        .style(move |_| flat_surface(p.bg_paper, 6.0.into())),
        tooltip::Position::Right,
    );

    let overlap = stack![
        container(secondary_btn).padding(Padding {
            top: 15.0,
            right: 1.0,
            bottom: 1.0,
            left: 15.0,
        }),
        container(fg_btn).padding(Padding {
            top: 0.0,
            right: 12.0,
            bottom: 12.0,
            left: 0.0,
        }),
    ]
    .width(Length::Fixed(38.0))
    .height(Length::Fixed(38.0));

    // Tiny Photoshop-style Black-over-White default reset icon (18x18 button)
    let reset_glyph = stack![
        container(
            container(space::horizontal())
                .width(Length::Fixed(7.0))
                .height(Length::Fixed(7.0))
                .style(move |_| container::Style {
                    background: Some(Color::WHITE.into()),
                    border: Border {
                        color: Color::from_rgba8(15, 23, 42, 0.65),
                        width: 1.0,
                        radius: 1.5.into(),
                    },
                    ..container::Style::default()
                }),
        )
        .padding(Padding {
            top: 4.0,
            right: 0.0,
            bottom: 0.0,
            left: 4.0,
        }),
        container(
            container(space::horizontal())
                .width(Length::Fixed(7.0))
                .height(Length::Fixed(7.0))
                .style(move |_| container::Style {
                    background: Some(Color::from_rgb8(0x1F, 0x1F, 0x1F).into()),
                    border: Border {
                        color: Color::from_rgba8(255, 255, 255, 0.85),
                        width: 0.8,
                        radius: 1.5.into(),
                    },
                    ..container::Style::default()
                }),
        ),
    ]
    .width(Length::Fixed(11.0))
    .height(Length::Fixed(11.0));

    let reset_btn = tooltip(
        button(reset_glyph)
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .padding(3)
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 4.0.into()))
            .on_press(Message::Design(DesignMessage::Poster(
                DesignPosterMsg::ResetDefaultColors,
            ))),
        container(
            text("恢复默认黑白（前景 #1F1F1F / 副色 #FFFFFF）")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([4, 8])
        .style(move |_| flat_surface(p.bg_paper, 6.0.into())),
        tooltip::Position::Right,
    );

    let swap_btn = tooltip(
        button(chrome_icon(StudioChromeIcon::Swap, 11.5, ink1))
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .padding(3)
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 4.0.into()))
            .on_press(Message::Design(DesignMessage::SwapFillStroke)),
        container(
            text("交换前景色与副色")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([4, 8])
        .style(move |_| flat_surface(p.bg_paper, 6.0.into())),
        tooltip::Position::Right,
    );

    column![
        text(if st.editing_layer_mask { "蒙版" } else { "前景" })
            .size(9.5)
            .font(ui_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        overlap,
        row![reset_btn, swap_btn]
            .spacing(2)
            .align_y(Alignment::Center),
    ]
    .spacing(3)
    .align_x(Alignment::Center)
    .into()
}

/// Floating compact HSV + Sketch-Grayscale color picker popover anchored beside
/// the bottom-left foreground/secondary color swatches.
pub fn view_color_popover<'a>(
    st: &'a DesignStudioState,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let target = st.color_popover?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let border_c = rgba(p.ink_4).scale_alpha(0.32);

    let (active_color, active_hsv) = match target {
        DesignColorPickerTarget::Foreground => (st.active_fill, st.hsv),
        DesignColorPickerTarget::Secondary => (st.active_stroke, st.secondary_hsv),
    };

    let dark = p.bg_paper.r < 0.5;
    let swatch_outline = if dark {
        Color::from_rgba8(255, 255, 255, 0.28)
    } else {
        Color::from_rgba8(15, 23, 42, 0.28)
    };
    let tab_btn = |label: &'static str, dot: Rgba8, t: DesignColorPickerTarget| {
        let active = target == t;
        let dot_c = Color::from_rgb8(dot.r, dot.g, dot.b);
        button(
            row![
                container(space::horizontal())
                    .width(Length::Fixed(10.0))
                    .height(Length::Fixed(10.0))
                    .style(move |_| container::Style {
                        background: Some(dot_c.into()),
                        border: Border {
                            color: swatch_outline,
                            width: 1.0,
                            radius: 3.0.into(),
                        },
                        ..container::Style::default()
                    }),
                text(label)
                    .size(11.0)
                    .font(if active { semibold_font() } else { ui_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if active { brand_deep } else { ink2 }),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([4, 8])
        .style(flat_button(
            if active { p.brand_soft } else { p.bg_tint_solid },
            p.bg_tint_hover,
            ink1,
            6.0.into(),
        ))
        .on_press_maybe((!active).then_some(Message::Design(DesignMessage::Poster(
            DesignPosterMsg::ToggleColorPopover(t),
        ))))
    };

    let active_c = Color::from_rgb8(active_color.r, active_color.g, active_color.b);
    let swatch_row = |colors: &[Rgba8]| -> Element<'a, Message> {
        let mut r = row![].spacing(4).align_y(Alignment::Center);
        for &c in colors {
            let col = Color::from_rgb8(c.r, c.g, c.b);
            let selected = c == active_color;
            let bd = if selected {
                rgba(p.brand)
            } else {
                swatch_outline
            };
            r = r.push(
                button(space::horizontal())
                    .width(Length::Fill)
                    .height(Length::Fixed(20.0))
                    .style(move |_, _| button::Style {
                        background: Some(col.into()),
                        border: Border {
                            color: bd,
                            width: if selected { 2.0 } else { 1.0 },
                            radius: 4.0.into(),
                        },
                        ..button::Style::default()
                    })
                    .on_press(Message::Design(DesignMessage::Poster(
                        DesignPosterMsg::SetPopoverColor(c),
                    ))),
            );
        }
        r.width(Length::Fill).into()
    };

    let sketch_grays = [
        Rgba8::rgb(0x11, 0x11, 0x11),
        Rgba8::rgb(0x1F, 0x1F, 0x1F),
        Rgba8::rgb(0x3D, 0x3B, 0x38),
        Rgba8::rgb(0x6E, 0x6C, 0x68),
        Rgba8::rgb(0xA3, 0xA0, 0x9A),
        Rgba8::rgb(0xD6, 0xD3, 0xCD),
        Rgba8::WHITE,
    ];
    let quick_hues = [
        Rgba8::rgb(0xC8, 0x4B, 0x31),
        Rgba8::rgb(0xD9, 0x77, 0x06),
        Rgba8::rgb(0x2E, 0x7D, 0x5B),
        Rgba8::rgb(0x25, 0x63, 0xEB),
        Rgba8::rgb(0x6D, 0x28, 0xD9),
        Rgba8::rgb(0xC2, 0x78, 0x6B),
        Rgba8::rgb(0x33, 0x41, 0x55),
    ];

    let card = container(
        column![
            row![
                tab_btn("前景色", st.active_fill, DesignColorPickerTarget::Foreground),
                tab_btn("副色/描边", st.active_stroke, DesignColorPickerTarget::Secondary),
                space::horizontal(),
                button(
                    text("×")
                        .size(13.0)
                        .font(semibold_font())
                        .color(ink3),
                )
                .padding([2, 6])
                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Design(DesignMessage::Poster(
                    DesignPosterMsg::CloseColorPopover,
                ))),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            row![
                container(space::horizontal())
                    .width(Length::Fixed(30.0))
                    .height(Length::Fixed(20.0))
                    .style(move |_| container::Style {
                        background: Some(active_c.into()),
                        border: Border {
                            color: swatch_outline,
                            width: 1.0,
                            radius: 5.0.into(),
                        },
                        ..container::Style::default()
                    }),
                text(active_color.to_hex())
                    .size(11.5)
                    .font(mono_font())
                    .color(ink1),
                space::horizontal(),
                button(
                    text("交换")
                        .size(10.5)
                        .font(ui_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([3, 7])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Design(DesignMessage::SwapFillStroke)),
                button(
                    text("黑白")
                        .size(10.5)
                        .font(ui_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([3, 7])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::Design(DesignMessage::Poster(
                    DesignPosterMsg::ResetDefaultColors,
                ))),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            view_popover_hsv_picker(active_hsv, p, 134.0),
            text("素描灰阶")
                .size(10.0)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            swatch_row(&sketch_grays),
            text("常用色")
                .size(10.0)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            swatch_row(&quick_hues),
        ]
        .spacing(7),
    )
    .width(Length::Fixed(256.0))
    .padding(11)
    .style(move |_| container::Style {
        background: Some(p.bg_paper.into()),
        border: Border {
            color: border_c,
            width: 1.0,
            radius: 12.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba8(15, 23, 42, 0.16),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
        ..container::Style::default()
    });

    Some(
        container(opaque(card))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::alignment::Horizontal::Left)
            .align_y(iced::alignment::Vertical::Bottom)
            .padding(Padding {
                top: 0.0,
                right: 0.0,
                bottom: 10.0,
                left: 54.0,
            })
            .into(),
    )
}
