//! A single composer cap, shaded in iced's existing render pass. The heightfield
//! stays shared with the software path; no snow texture is uploaded on wgpu.
use super::{DRIFT_BUCKETS, Message, SnowState};
use iced::widget::shader::{self, Viewport};
use iced::{Rectangle, mouse, wgpu};

pub(super) const RIM: f32 = 22.0;
pub(super) const HEIGHT: f32 = RIM + 12.0;

pub(super) struct Surface<'a> {
    pub snow: &'a SnowState,
    pub dark: bool,
}

impl shader::Program<Message> for Surface<'_> {
    type State = ();
    type Primitive = Snow;

    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Snow {
        Snow {
            heights: self.snow.drift,
            dark: self.dark,
            time: self.snow.elapsed,
        }
    }
}

#[derive(Debug)]
pub(super) struct Snow {
    heights: [f32; DRIFT_BUCKETS],
    dark: bool,
    time: f32,
}

// Two vec4s and 32 packed vec4s. Uniform arrays of scalar floats would require
// a 16-byte stride on WebGPU. Keep the shader and the simulation in sync.
const _: () = assert!(DRIFT_BUCKETS == 128);
const BYTE_COUNT: usize = (8 + DRIFT_BUCKETS) * size_of::<f32>();

impl Snow {
    fn uniforms(&self, bounds: &Rectangle, srgb: bool) -> [u8; BYTE_COUNT] {
        let header = [
            bounds.width,
            bounds.height,
            RIM,
            self.time,
            f32::from(self.dark),
            f32::from(srgb),
            0.0,
            0.0,
        ];
        let mut bytes = [0; BYTE_COUNT];
        for (dst, value) in bytes
            .chunks_exact_mut(4)
            .zip(header.iter().chain(&self.heights))
        {
            dst.copy_from_slice(&value.to_ne_bytes());
        }
        bytes
    }
}

pub(super) struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    group: wgpu::BindGroup,
    srgb: bool,
}

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let label = Some("composer snow");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Wgsl(include_str!("snow.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label,
            size: BYTE_COUNT as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: params.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            params,
            group,
            srgb: format.is_srgb(),
        }
    }
}

impl shader::Primitive for Snow {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        _: &Viewport,
    ) {
        // Only the main composer owns a cap (one instance per frame).
        queue.write_buffer(&pipeline.params, 0, &self.uniforms(bounds, pipeline.srgb));
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &pipeline.group, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snow_uniforms_preserve_bucket_boundaries_and_theme() {
        let snow = Snow {
            heights: std::array::from_fn(|i| i as f32 / 8.0),
            dark: true,
            time: 2.5,
        };
        let bounds = Rectangle {
            width: 721.5,
            height: HEIGHT,
            ..Default::default()
        };
        let data = snow.uniforms(&bounds, false);
        assert_eq!(data.len(), 34 * 16);
        let values: Vec<_> = data
            .chunks_exact(4)
            .map(|chunk| f32::from_ne_bytes(chunk.try_into().unwrap()))
            .collect();
        assert_eq!(&values[..6], &[721.5, HEIGHT, RIM, 2.5, 1.0, 0.0]);
        assert_eq!(values[8..], snow.heights);
    }
}
