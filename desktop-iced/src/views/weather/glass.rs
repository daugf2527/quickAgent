//! Wet glass on the main composer only. One instanced quad per droplet pair,
//! including the trail, rather than a full-card or full-screen fragment pass.
mod beads;

use crate::state::{AppRuntime, Message};
use crate::views::composer_shader::{Material, Pipeline};
use crate::weather::WetGlass;
use iced::widget::{
    Shader,
    shader::{self, Viewport},
};
use iced::{Element, Length, Rectangle, mouse, wgpu};

pub(crate) fn backdrop<'a>(
    app: &AppRuntime,
    controls: Element<'a, Message>,
) -> Element<'a, Message> {
    let glass = &app.weather.ui.glass;
    let visible = !app.graphics.software() && glass.moisture > 0.0;
    let layer = Shader::new(Surface {
        glass: glass.clone(),
        night: if visible {
            app.weather.lighting().night
        } else {
            0.
        },
        dark: app.tone.is_dark(),
    })
    .width(Length::Fill)
    .height(Length::Fill);
    // Keep the same widget tree when the rain starts/stops, including the last
    // evaporation frame. Only the controls participate in layout and hit testing.
    crate::views::snow_effect::frost_backdrop(visible, layer.into(), controls)
}

struct Surface {
    glass: WetGlass,
    dark: bool,
    night: f32,
}
impl shader::Program<Message> for Surface {
    type State = ();
    type Primitive = Glass;

    fn draw(&self, _: &(), _: mouse::Cursor, bounds: Rectangle) -> Glass {
        Glass {
            drops: beads::layout(bounds.width, bounds.height, &self.glass),
            moisture: self.glass.moisture,
            time: self.glass.seconds,
            dark: self.dark,
            night: self.night,
        }
    }
}

#[derive(Debug)]
struct Glass {
    drops: Vec<beads::Bead>,
    moisture: f32,
    time: f32,
    dark: bool,
    night: f32,
}
impl Material for Glass {
    const LABEL: &'static str = "composer rain glass";
    const SOURCE: &'static str = include_str!("glass.wgsl");
    const BYTES: usize = (2 + 2 * beads::LIMIT) * 16;
}

impl shader::Primitive for Glass {
    type Pipeline = Pipeline<Self>;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        _: &Viewport,
    ) {
        let header = [
            bounds.width,
            bounds.height,
            self.moisture,
            self.time,
            f32::from(self.dark),
            f32::from(pipeline.srgb),
            self.night,
            0.,
        ];
        let values = header.into_iter().chain(
            self.drops
                .iter()
                .flat_map(|b| b.shape.into_iter().chain(b.companion)),
        );
        let mut bytes = [0; Glass::BYTES];
        for (dst, v) in bytes.chunks_exact_mut(4).zip(values) {
            dst.copy_from_slice(&v.to_ne_bytes());
        }
        pipeline.upload(queue, &bytes);
    }

    fn draw(&self, pipeline: &Self::Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        pipeline.draw(pass, 6, self.drops.len() as u32)
    }
}
