// Builds a sharp image of the gas for a moving camera. Each frame brings a small, noisy image of
// the current view. This pass adds it to the picture so far, which it moves to the current view.
//
// Old pixels must agree with the new image around them. So a mistake in the motion can only make
// the picture softer. It cannot bend it.

struct Flow {
    // The current view. xyz: basis scaled by tan(fov / 2), w: size of the new image in pixels
    right: vec4<f32>,
    up: vec4<f32>,
    forward: vec4<f32>,
    // xyz: position, w: most samples that an old pixel counts for
    eye: vec4<f32>,
    // The view of the old picture.
    old_right: vec4<f32>,
    old_up: vec4<f32>,
    old_forward: vec4<f32>,
    // xyz: position, w: 0 if there is no old picture
    old_eye: vec4<f32>,
    // xy: place of the samples in the pixels of the new image, z: 1 if old pixels have no count
    sampling: vec4<f32>,
};

@group(0) @binding(0) var<uniform> F: Flow;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var new_lines: texture_2d<f32>;
@group(0) @binding(3) var new_through: texture_2d<f32>;
@group(0) @binding(4) var old_lines: texture_2d<f32>;
@group(0) @binding(5) var old_through: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return vec4<f32>(xy, 0.0, 1.0);
}

struct Out {
    @location(0) lines: vec4<f32>,
    // r: transmittance, g: number of samples
    @location(1) through: vec4<f32>,
};

// A sharp lookup (Catmull-Rom). A plain one blurs the picture a little more in each frame.
fn sharp(tex: texture_2d<f32>, uv: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    let at = uv * size;
    let mid = floor(at - 0.5) + 0.5;
    let f = at - mid;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let p0 = (mid - 1.0) / size;
    let p3 = (mid + 2.0) / size;
    let p12 = (mid + w2 / w12) / size;
    var sum = textureSampleLevel(tex, smp, p12, 0.0) * w12.x * w12.y;
    sum += textureSampleLevel(tex, smp, vec2<f32>(p12.x, p0.y), 0.0) * w12.x * w0.y;
    sum += textureSampleLevel(tex, smp, vec2<f32>(p0.x, p12.y), 0.0) * w0.x * w12.y;
    sum += textureSampleLevel(tex, smp, vec2<f32>(p3.x, p12.y), 0.0) * w3.x * w12.y;
    sum += textureSampleLevel(tex, smp, vec2<f32>(p12.x, p3.y), 0.0) * w12.x * w3.y;
    let weight = w12.x * w12.y + w12.x * w0.y + w0.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return sum / weight;
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> Out {
    let size = vec2<f32>(textureDimensions(old_lines));
    let few = vec2<f32>(F.right.w, F.up.w);
    let uv = pos.xy / size;
    let ndc = uv * 2.0 - 1.0;
    let dir = normalize(F.forward.xyz + ndc.x * F.right.xyz - ndc.y * F.up.xyz);

    // The new image around this pixel: mean, spread, and the samples that hit the pixel itself.
    let at = uv * few - F.sampling.xy;
    let base = round(at);
    let scale = size / few;
    var mean = vec4<f32>(0.0);
    var square = vec4<f32>(0.0);
    var hit = vec4<f32>(0.0);
    var mean_through = vec2<f32>(0.0);
    var hit_through = 0.0;
    var weights = 0.0;
    var hits = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let cell = base + vec2<f32>(f32(x), f32(y));
            let texel = vec2<i32>(clamp(cell, vec2<f32>(0.0), few - 1.0));
            let lines = textureLoad(new_lines, texel, 0);
            let through = textureLoad(new_through, texel, 0).rg;
            let away = cell - at;
            let w = exp(-1.6 * dot(away, away));
            let h = exp(-1.0 * dot(away * scale, away * scale));
            mean += lines * w;
            square += lines * lines * w;
            mean_through += through * w;
            weights += w;
            hit += lines * h;
            hit_through += through.r * h;
            hits += h;
        }
    }
    mean /= weights;
    mean_through /= weights;
    let spread = sqrt(max(square / weights - mean * mean, vec4<f32>(0.0)));
    // Without a direct hit, the soft mean counts a little.
    let soft = 0.02;
    let lines = (hit + mean * soft) / (hits + soft);
    let through = (hit_through + mean_through.r * soft) / (hits + soft);
    let gain = min(hits + soft, 1.0);

    // Where the old picture shows the gas that this pixel sees now.
    let ray = dir + (F.eye.xyz - F.old_eye.xyz) * mean_through.g;
    let depth = dot(ray, F.old_forward.xyz);
    let flat = vec2<f32>(
        dot(ray, F.old_right.xyz) / dot(F.old_right.xyz, F.old_right.xyz),
        -dot(ray, F.old_up.xyz) / dot(F.old_up.xyz, F.old_up.xyz),
    ) / max(depth, 1e-3);
    if F.old_eye.w == 0.0 || depth <= 0.0 || max(abs(flat.x), abs(flat.y)) > 1.0 {
        return Out(mix(mean, lines, gain), vec4<f32>(mix(mean_through.r, through, gain), soft, 0.0, 1.0));
    }

    let old_uv = flat * 0.5 + 0.5;
    let old = clamp(sharp(old_lines, old_uv, size), mean - 1.5 * spread, mean + 1.5 * spread);
    let memory = textureSampleLevel(old_through, smp, old_uv, 0.0).rg;
    let count = min(select(memory.g, F.eye.w, F.sampling.z > 0.5), F.eye.w);
    let total = count + gain;
    return Out(
        max((old * count + lines * gain) / total, vec4<f32>(0.0)),
        vec4<f32>((memory.r * count + through * gain) / total, total, 0.0, 1.0),
    );
}
