//! Single-uniform materials for the main composer. Each material gets its own
//! iced pipeline type (and buffer); only one instance batch is submitted per frame.
use iced::{wgpu, widget::shader};
use std::marker::PhantomData;

pub(crate) trait Material: Send + Sync + 'static {
    const LABEL: &'static str;
    const SOURCE: &'static str;
    const BYTES: usize;
}

pub(crate) struct Pipeline<M> {
    material: PhantomData<M>,
    pipeline: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    group: wgpu::BindGroup,
    pub(crate) srgb: bool,
}

impl<M: Material> shader::Pipeline for Pipeline<M> {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let label = Some(M::LABEL);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Wgsl(M::SOURCE.into()),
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
            size: M::BYTES as u64,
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
            material: PhantomData,
        }
    }
}

impl<M: Material> Pipeline<M> {
    pub(crate) fn upload(&self, queue: &wgpu::Queue, data: &[u8]) {
        debug_assert_eq!(data.len(), M::BYTES);
        queue.write_buffer(&self.params, 0, data);
    }

    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        vertices: u32,
        instances: u32,
    ) -> bool {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..vertices, 0..instances);
        true
    }
}
