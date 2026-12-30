// Fills a tileable volume with four independent gradient noises. The bake reads it instead of
// eight hashes for each noise value.

// Cells along an edge. Must match NOISE_CELLS in `bake.wgsl`.
const CELLS: i32 = 16;
// Texels along an edge. Must match NOISE_SIZE in `volume.rs`.
const SIZE: f32 = 128.0;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) slice: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let k = i % 3u;
    let xy = vec2<f32>(f32((k << 1u) & 2u), f32(k & 2u)) * 2.0 - 1.0;
    return VsOut(vec4<f32>(xy, 0.0, 1.0), i / 3u);
}

fn pcg3d(v0: vec3<u32>) -> vec3<u32> {
    var v = v0 * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3<u32>(16u));
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v;
}

fn gradient(cell: vec3<i32>, f: vec3<f32>, channel: i32) -> f32 {
    let h = pcg3d(vec3<u32>(cell % CELLS + channel * 101));
    return dot(vec3<f32>(h >> vec3<u32>(16u)) / 32767.5 - 1.0, f);
}

fn noise(p: vec3<f32>, channel: i32) -> f32 {
    let fl = floor(p);
    let i = vec3<i32>(fl);
    let f = p - fl;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    var sum = 0.0;
    for (var c = 0; c < 8; c++) {
        let e = vec3<i32>(c & 1, (c >> 1u) & 1, (c >> 2u) & 1);
        let w = mix(1.0 - u, u, vec3<f32>(e));
        sum += w.x * w.y * w.z * gradient(i + e, f - vec3<f32>(e), channel);
    }
    return sum * 1.2;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let p = vec3<f32>(in.pos.xy, f32(in.slice) + 0.5) / SIZE * f32(CELLS);
    return vec4<f32>(noise(p, 0), noise(p, 1), noise(p, 2), noise(p, 3));
}
