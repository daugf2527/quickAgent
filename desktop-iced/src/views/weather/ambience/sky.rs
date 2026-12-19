//! A single background pass, underneath the transcript and its selectable text.
use crate::state::{AppRuntime, Message};
use crate::views::composer_shader::{Material, Pipeline};
use crate::weather::Scene;
use iced::widget::{
    Shader,
    shader::{self, Viewport},
    space,
};
use iced::{Element, Event, Length, Rectangle, mouse, wgpu, window};
use std::time::{Duration, Instant};

pub(super) fn active_scene(app: &AppRuntime) -> Option<Scene> {
    let scene = if app.snow.enabled {
        Scene::Snow
    } else {
        app.weather.effect()
    };
    matches!(
        scene,
        Scene::Clear | Scene::Cloud | Scene::Mist | Scene::Rain | Scene::Snow
    )
    .then_some(scene)
}

pub(super) fn view(app: &AppRuntime) -> Element<'static, Message> {
    let Some(scene) = active_scene(app) else {
        return space().width(Length::Fill).height(Length::Fill).into();
    };
    let kind = match scene {
        Scene::Clear => 0.,
        Scene::Cloud => 1.,
        Scene::Mist => 2.,
        Scene::Rain => 3.,
        Scene::Snow => 4.,
        _ => unreachable!(),
    };
    let dark = app.tone.is_dark();
    let light = app.weather.lighting();
    if app.graphics.software() {
        return super::paper::sky(scene, dark, light);
    }
    let paper = app.tone.palette().bg_paper;
    Shader::new(Sky {
        kind,
        dark,
        light,
        paper: [paper.r, paper.g, paper.b],
        // Rain and snow already have animation clocks.
        moving: !app.graphics.paused
            && app.active_modal.is_none()
            && !matches!(scene, Scene::Rain | Scene::Snow),
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

struct Sky {
    kind: f32,
    dark: bool,
    paper: [f32; 3],
    light: crate::weather::solar::Lighting,
    moving: bool,
}

#[derive(Default)]
struct Clock {
    previous: Option<Instant>,
    seconds: f32,
}

impl shader::Program<Message> for Sky {
    type State = Clock;
    type Primitive = Atmosphere;

    fn update(
        &self,
        clock: &mut Clock,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<shader::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        if !self.moving {
            clock.previous = None;
            return None;
        }
        if let Some(last) = clock.previous.replace(*now) {
            clock.seconds += now.saturating_duration_since(last).as_secs_f32().min(0.25);
        }
        // Slow drift without sending application messages or waking the layout code.
        Some(shader::Action::request_redraw_at(
            *now + Duration::from_millis(125),
        ))
    }

    fn draw(&self, clock: &Clock, _: mouse::Cursor, _: Rectangle) -> Atmosphere {
        Atmosphere {
            kind: self.kind,
            dark: self.dark,
            paper: self.paper,
            light: self.light,
            seconds: clock.seconds,
        }
    }
}

#[derive(Debug)]
struct Atmosphere {
    kind: f32,
    dark: bool,
    paper: [f32; 3],
    light: crate::weather::solar::Lighting,
    seconds: f32,
}
impl Material for Atmosphere {
    const LABEL: &'static str = "chat daylight and atmosphere";
    const SOURCE: &'static str = include_str!("sky.wgsl");
    const BYTES: usize = 64;
}
impl shader::Primitive for Atmosphere {
    type Pipeline = Pipeline<Self>;
    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        _: &Viewport,
    ) {
        let values = [
            bounds.width,
            bounds.height,
            self.kind,
            self.seconds,
            self.paper[0],
            self.paper[1],
            self.paper[2],
            f32::from(self.dark),
            f32::from(pipeline.srgb),
            super::SIDEBAR_FADE,
            super::OUTER_FADE,
            super::COMPOSER_FADE,
            self.light.day,
            self.light.night,
            self.light.dawn,
            self.light.dusk,
        ];
        pipeline.upload(queue, values.map(f32::to_ne_bytes).as_flattened());
    }
    fn draw(&self, pipeline: &Self::Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        pipeline.draw(pass, 3, 1)
    }
}
