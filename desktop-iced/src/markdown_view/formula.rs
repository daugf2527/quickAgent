//! Display math keeps each matrix's line breaks local to that matrix. The
//! surrounding equation is a single horizontal run, even on a narrow panel.
use super::{CosmicWeight, MacTextCache, Message, Palette, rgba};
use iced::widget::{column, container, row, svg};
use iced::{Alignment, Element, Length};
use crate::math_format::{MathPart, layout_latex_math};
use crate::theme::paper_scroll_x;

pub(super) fn render<'a>(
    latex: &str,
    compact: bool,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let layout = layout_latex_math(latex);
    let (size, height) = if compact { (13.5, 21.0) } else { (15.0, 24.0) };
    let label = |value: &str, size, height| {
        cache.render_selectable_text(
            value, size, height, f32::INFINITY, p.brand_deep, CosmicWeight::MEDIUM, false,
        )
    };
    let mut lines = column![];
    let mut line = row![].align_y(Alignment::Center);
    for part in layout.parts {
        match part {
            MathPart::Text(value) => line = line.push(label(&value, size, height)),
            MathPart::Script { value, raised } => {
                let script = label(&value, size * 0.75, height * 0.68);
                let position = if raised { Alignment::Start } else { Alignment::End };
                line = line.push(container(script).height(height).align_y(position));
            }
            MathPart::Break => {
                lines = lines.push(line);
                line = row![].align_y(Alignment::Center);
            }
            MathPart::Grid { env, rows } => {
                let h = height * rows.len() as f32;
                let count = rows.iter().map(Vec::len).max().unwrap_or(0);
                let mut grid = row![].spacing(12);
                for i in 0..count {
                    let align = match env.as_str() {
                        "cases" => Alignment::Start,
                        "align" | "align*" | "aligned" if i % 2 == 0 => Alignment::End,
                        "align" | "align*" | "aligned" => Alignment::Start,
                        _ => Alignment::Center,
                    };
                    let mut cells = column![].align_x(align);
                    for values in &rows {
                        let value = values.get(i).map(String::as_str).unwrap_or("");
                        cells = cells.push(container(label(value, size, height)).height(height));
                    }
                    grid = grid.push(cells);
                }
                let mut group = row![].spacing(4).align_y(Alignment::Center);
                if let Some(left) = delimiter(&env, false, h, p) {
                    group = group.push(left);
                }
                group = group.push(grid);
                if let Some(right) = delimiter(&env, true, h, p) {
                    group = group.push(right);
                }
                line = line.push(container(group).padding([0, 5]));
            }
        }
    }
    let mut body = container(lines.push(line));
    if layout.boxed {
        body = body.padding([4, 9]).style(move |_| container::Style {
            border: iced::Border::default().width(1).color(rgba(p.brand_deep)),
            ..Default::default()
        });
    }
    paper_scroll_x(body, p).width(Length::Fill).height(Length::Shrink).into()
}

// Draw one continuous delimiter at the exact grid height, independent of font
// support for the Unicode bracket extension characters.
fn delimiter<'a>(env: &str, right: bool, height: f32, p: Palette) -> Option<Element<'a, Message>> {
    let mid = height / 2.0;
    let end = height - 1.0;
    let path = match env {
        "bmatrix" => format!("M8 1 H2 V{end} H8"),
        "pmatrix" => format!("M8 1 Q-3 {mid} 8 {end}"),
        "vmatrix" => format!("M5 1 V{end}"),
        "Vmatrix" => format!("M3 1 V{end} M7 1 V{end}"),
        "cases" if right => return None,
        "cases" | "Bmatrix" => format!(
            "M9 1 C1 1 9 {mid} 1 {mid} C9 {mid} 1 {end} 9 {end}"
        ),
        _ => return None,
    };
    let transform = if right { "translate(10 0) scale(-1 1)" } else { "" };
    let [r, g, b, _] = p.brand_deep;
    let data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="{height}">
        <path transform="{transform}" d="{path}" fill="none" stroke="rgb({r},{g},{b})" stroke-width="1.4"/>
        </svg>"#
    );
    Some(svg(svg::Handle::from_memory(data.into_bytes())).width(10).height(height).into())
}
