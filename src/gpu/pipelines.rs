//! Bind groups and pipelines.

use eframe::wgpu;

use super::target::Target;
use super::volume::VOLUME_FORMAT;
use super::{LINES_FORMAT, THROUGH_FORMAT, View};

/// Makes an empty uniform buffer.
pub fn uniform(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Layouts of the bake pass.
pub struct BakeLayouts {
    /// Recipe, view and noise. The view has a dynamic offset, so one group serves all targets.
    base: wgpu::BindGroupLayout,
    /// The light volume. Separate, because the pass that fills it cannot read it.
    light: wgpu::BindGroupLayout,
}

impl BakeLayouts {
    /// Makes both layouts.
    pub fn new(device: &wgpu::Device) -> Self {
        let buffer = |dynamic| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        };
        let volume = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);

        Self {
            base: layout(device, &[buffer(false), buffer(true), volume, sampler]),
            light: layout(device, &[volume, sampler]),
        }
    }
}

/// A layout with one fragment binding for each type, numbered from 0.
fn layout(device: &wgpu::Device, types: &[wgpu::BindingType]) -> wgpu::BindGroupLayout {
    let entries: Vec<_> = (0..)
        .zip(types)
        .map(|(binding, &ty)| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        })
        .collect();

    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bake"),
        entries: &entries,
    })
}

/// Binds the recipe and view buffers, and the noise and light volumes.
pub fn bake_groups(
    device: &wgpu::Device,
    layouts: &BakeLayouts,
    [params, views]: [&wgpu::Buffer; 2],
    [noise, light]: [&wgpu::TextureView; 2],
) -> [wgpu::BindGroup; 2] {
    let view = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer: views,
        offset: 0,
        size: wgpu::BufferSize::new(size_of::<View>() as u64),
    });
    let tiled = linear_sampler(device, wgpu::AddressMode::Repeat);
    let clamped = linear_sampler(device, wgpu::AddressMode::ClampToEdge);

    [
        group(
            device,
            &layouts.base,
            vec![
                params.as_entire_binding(),
                view,
                wgpu::BindingResource::TextureView(noise),
                wgpu::BindingResource::Sampler(&tiled),
            ],
        ),
        group(
            device,
            &layouts.light,
            vec![
                wgpu::BindingResource::TextureView(light),
                wgpu::BindingResource::Sampler(&clamped),
            ],
        ),
    ]
}

/// A bind group whose bindings are numbered from 0.
pub fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: Vec<wgpu::BindingResource<'_>>,
) -> wgpu::BindGroup {
    let entries: Vec<_> = (0..)
        .zip(resources)
        .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
        .collect();

    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

/// A sampler that interpolates.
pub fn linear_sampler(device: &wgpu::Device, address: wgpu::AddressMode) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    })
}

/// The pipeline that fills the noise volume.
pub fn noise_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let source = wgpu::include_wgsl!("../../shaders/noise.wgsl");

    fullscreen_pipeline(
        device,
        source,
        "fs_main",
        None,
        &[Some(VOLUME_FORMAT.into())],
    )
}

/// The pipeline that fills the light volume.
pub fn light_pipeline(device: &wgpu::Device, layouts: &BakeLayouts) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("light"),
        bind_group_layouts: &[Some(&layouts.base)],
        ..Default::default()
    });
    let source = wgpu::include_wgsl!("../../shaders/bake.wgsl");
    let targets = [Some(VOLUME_FORMAT.into())];

    fullscreen_pipeline(device, source, "fs_light", Some(&layout), &targets)
}

/// The pipeline that marches the volume. The blend constant is the weight of the new sample.
pub fn bake_pipeline(device: &wgpu::Device, layouts: &BakeLayouts) -> wgpu::RenderPipeline {
    let average = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Constant,
        dst_factor: wgpu::BlendFactor::OneMinusConstant,
        operation: wgpu::BlendOperation::Add,
    };
    let targets = [LINES_FORMAT, THROUGH_FORMAT].map(|format| {
        Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState {
                color: average,
                alpha: average,
            }),
            write_mask: wgpu::ColorWrites::ALL,
        })
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("bake"),
        bind_group_layouts: &[Some(&layouts.base), Some(&layouts.light)],
        ..Default::default()
    });
    let source = wgpu::include_wgsl!("../../shaders/bake.wgsl");

    fullscreen_pipeline(device, source, "fs_main", Some(&layout), &targets)
}

/// The pipeline that draws the sky to `format`.
pub fn sky_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let source = wgpu::include_wgsl!("../../shaders/sky.wgsl");

    fullscreen_pipeline(device, source, "fs_main", None, &[Some(format.into())])
}

/// A pipeline that covers the viewport with one triangle.
pub fn fullscreen_pipeline(
    device: &wgpu::Device,
    source: wgpu::ShaderModuleDescriptor<'_>,
    fragment: &str,
    layout: Option<&wgpu::PipelineLayout>,
    targets: &[Option<wgpu::ColorTargetState>],
) -> wgpu::RenderPipeline {
    let label = source.label;
    let module = device.create_shader_module(source);

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label,
        layout,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(fragment),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Binds the sky uniform, both pictures of the moving camera, the picture at rest, and the lines
/// of both glow cubes.
pub fn sky_group(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    uniform: &wgpu::Buffer,
    pictures: [&Target; 3],
    glows: [&Target; 2],
) -> wgpu::BindGroup {
    let sampler = linear_sampler(device, wgpu::AddressMode::ClampToEdge);
    let mut resources = vec![
        uniform.as_entire_binding(),
        wgpu::BindingResource::Sampler(&sampler),
    ];
    let views = pictures.into_iter().flat_map(|t| &t.sampled);
    let views = views.chain(glows.into_iter().map(|t| &t.sampled[0]));
    resources.extend(views.map(wgpu::BindingResource::TextureView));

    group(device, &pipeline.get_bind_group_layout(0), resources)
}
