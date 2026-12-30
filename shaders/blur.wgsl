// Makes one smaller level of the preview cube from the level above it. The sky pass reads the
// small levels as glow around bright gas.

struct View {
    right: vec4<f32>,
    up: vec4<f32>,
    forward: vec4<f32>,
    quality: vec4<f32>,
};

@group(0) @binding(0) var<uniform> V: View;
@group(0) @binding(1) var above: texture_cube<f32>;
@group(0) @binding(2) var smp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return VsOut(vec4<f32>(xy, 0.0, 1.0), xy);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let texel = 2.0 / f32(textureDimensions(above).x);
    var sum = vec4<f32>(0.0);
    var weights = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let o = vec2<f32>(f32(x), f32(y));
            let w = exp(-dot(o, o) * 0.35);
            let at = in.ndc + o * texel * 1.2;
            let dir = V.forward.xyz + at.x * V.right.xyz + at.y * V.up.xyz;
            sum += w * textureSampleLevel(above, smp, dir, 0.0);
            weights += w;
        }
    }
    return sum / weights;
}
