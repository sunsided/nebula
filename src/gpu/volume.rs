//! Small 3D textures that the march reads instead of repeating work: noise, and shadows.

use eframe::wgpu;

/// Edge length of the noise volume. Must match `SIZE` in `noise.wgsl`.
pub const NOISE_SIZE: u32 = 128;
/// Edge length of the light volume. Must match `LIGHT_SIZE` in `bake.wgsl`.
pub const LIGHT_SIZE: u32 = 96;
/// Four signed channels that every backend can filter and render to.
pub const VOLUME_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Makes a volume with `size` texels per edge.
pub fn create(device: &wgpu::Device, label: &str, size: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: size,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: VOLUME_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });

    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Draws every slice of a volume. The vertex offset tells the shader the slice.
pub fn fill(
    encoder: &mut wgpu::CommandEncoder,
    volume: &wgpu::TextureView,
    size: u32,
    pipeline: &wgpu::RenderPipeline,
    group: Option<&wgpu::BindGroup>,
) {
    for slice in 0..size {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("volume"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: volume,
                depth_slice: Some(slice),
                resolve_target: None,
                ops: wgpu::Operations::default(),
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        if let Some(group) = group {
            pass.set_bind_group(0, group, &[0]);
        }
        pass.draw(3 * slice..3 * slice + 3, 0..1);
    }
}
