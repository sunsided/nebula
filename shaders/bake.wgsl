// Marches one nebula volume and writes emission-line strengths, not colours.
//
// target 0: rgb = S II, H-alpha, O III; a = starlight scattered by dust
// target 1: r   = transmittance of everything behind the nebula, g = 1 / distance of the gas
//
// The sky pass maps the lines to colours, the way narrow-band images are composed.

const KIND_PILLARS: u32 = 0u;
const KIND_HORSEHEAD: u32 = 1u;
const KIND_CLIFFS: u32 = 2u;
const KIND_ROSETTE: u32 = 3u;
const KIND_PLANETARY: u32 = 4u;
const KIND_BUTTERFLY: u32 = 5u;
const KIND_REMNANT: u32 = 6u;
const KIND_REFLECTION: u32 = 7u;
const KIND_IMMERSIVE: u32 = 8u;

const MAX_LIGHTS: u32 = 4u;
// Period of the noise volume. Must match CELLS in `noise.wgsl`.
const NOISE_CELLS: f32 = 16.0;
// Edge length of the light volume. Must match LIGHT_SIZE in `volume.rs`.
const LIGHT_SIZE: f32 = 96.0;

struct Params {
    // xyz: offset into noise space, w: kind
    origin: vec4<f32>,
    // turbulence, roughness, density, dust opacity
    matter: vec4<f32>,
    // ionisation, background haze, camera distance, bounding radius
    scene: vec4<f32>,
    // xyz: symmetry axis, w: number of capsules
    axis: vec4<f32>,
    // free parameters of each kind
    shape: vec4<f32>,
    // xyz: position, w: power
    lights: array<vec4<f32>, 4>,
    // pairs of (end point, radius)
    capsules: array<vec4<f32>, 24>,
};

struct View {
    // xyz: basis scaled by tan(fov / 2), w: target size in pixels
    right: vec4<f32>,
    up: vec4<f32>,
    // xyz: direction, w: angle of one pixel in radians
    forward: vec4<f32>,
    // x: march steps, yzw: distance of the camera from the start position
    quality: vec4<f32>,
};

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<uniform> V: View;
@group(0) @binding(2) var noise_volume: texture_3d<f32>;
@group(0) @binding(3) var tiled: sampler;
// Transmittance from each point to each of the four lights.
@group(1) @binding(0) var light_volume: texture_3d<f32>;
@group(1) @binding(1) var clamped: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) pass_index: u32,
};

// The vertex offset carries the sample index: three vertices for each sample.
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

// Four independent gradient noises, about -1..1.
fn noise4(p: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(noise_volume, tiled, p / NOISE_CELLS, 0.0);
}

fn noise(p: vec3<f32>) -> f32 {
    return noise4(p).x;
}

// Rotates between octaves so that the lattice never lines up.
const TURN = mat3x3<f32>(
    vec3<f32>(0.00, 0.80, 0.60),
    vec3<f32>(-0.80, 0.36, -0.48),
    vec3<f32>(-0.60, -0.48, 0.64),
);

fn fbm(p0: vec3<f32>, octaves: i32) -> f32 {
    var p = p0;
    var amp = 0.5;
    var sum = 0.0;
    for (var i = 0; i < octaves; i++) {
        sum += amp * noise(p);
        p = TURN * p * 2.03 + 17.3;
        amp *= P.matter.y;
    }
    return sum;
}

// Round lumps with sharp creases: the cauliflower look of cold gas. 0..1.
fn billow(p0: vec3<f32>, octaves: i32) -> f32 {
    var p = p0;
    var amp = 0.5;
    var sum = 0.0;
    for (var i = 0; i < octaves; i++) {
        sum += amp * abs(noise(p));
        p = TURN * p * 2.07 + 11.9;
        amp *= P.matter.y;
    }
    return sum * 1.6;
}

// Three fbm fields for the price of one.
fn warp3(p0: vec3<f32>, octaves: i32) -> vec3<f32> {
    var p = p0;
    var amp = 0.5;
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < octaves; i++) {
        sum += amp * noise4(p).yzw;
        p = TURN * p * 2.03 + 17.3;
        amp *= P.matter.y;
    }
    return sum;
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

fn capsules(p: vec3<f32>, k: f32) -> f32 {
    var d = 1e3;
    let n = i32(P.axis.w);
    for (var i = 0; i < n; i++) {
        let a = P.capsules[2 * i];
        let b = P.capsules[2 * i + 1];
        let ab = b.xyz - a.xyz;
        let h = clamp(dot(p - a.xyz, ab) / dot(ab, ab), 0.0, 1.0);
        d = smin(d, length(p - a.xyz - ab * h) - mix(a.w, b.w, h), k);
    }
    return d;
}

struct Medium {
    // cold dusty gas: absorbs, scatters, glows only where starlight reaches it
    cold: f32,
    // thin gas that is already ionised: glows, does not absorb
    hot: f32,
    // line emission that does not depend on the lights (shocks, shells)
    lines: vec4<f32>,
    // distance to the nearest surface, 0 if unknown
    room: f32,
};

// True while only `cold` matters. Lets the kinds skip the glowing gas.
var<private> shade_only: bool = false;

fn eye() -> vec3<f32> {
    return vec3<f32>(0.0, 0.0, P.scene.z) + V.quality.yzw;
}

fn kind() -> u32 {
    return u32(P.origin.w);
}

// Fades out near the bounding sphere, along a ragged edge.
fn envelope(p: vec3<f32>, ragged: f32) -> f32 {
    return smoothstep(P.scene.w, P.scene.w * 0.62, length(p) + ragged * 0.9);
}

fn solid(d: f32, softness: f32) -> f32 {
    return smoothstep(0.0, softness, -d);
}

fn pillars(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let w = warp3(q * 1.7, min(oct, 4));
    let s = p + w * 0.26 * P.matter.x;
    // Long lumps along the columns, as if starlight blew the gas downwards.
    let grain = vec3<f32>(1.0, 0.40, 1.0);
    let lumps = billow((q + w * 0.16) * grain * 4.2, oct);
    let floor_d = s.y - P.shape.x + 0.55 * fbm(q * 1.2, 3) - 0.22 * smoothstep(0.3, 1.6, abs(s.x));
    let d = smin(capsules(s, 0.14), floor_d, 0.28) - (lumps - 0.36) * 0.34;

    let env = envelope(p, w.x * 0.6);
    m.cold = solid(d, 0.035) * (0.35 + 1.5 * lumps) * env;
    m.room = max(d, 0.0);
    if shade_only {
        return m;
    }
    let mist = max(0.42 + 1.25 * fbm(q * 1.3 + w * 1.1, min(oct, 7)), 0.0);
    // Gas that boils off the surface streams away from it.
    let steam = exp(-max(d, 0.0) * 16.0) * (0.2 + mist);
    m.hot = (0.20 * mist * mist + 0.34 * steam) * env;
    return m;
}

fn horsehead(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let w = warp3(q * 1.9, min(oct, 4));
    let s = p + w * 0.17 * P.matter.x;
    let lumps = billow((q + w * 0.2) * 3.8, oct);
    let bank = s.y - P.shape.x + 0.30 * fbm(q * vec3<f32>(1.1, 1.0, 1.0), 3) + 0.10 * s.x;
    let bank_d = max(bank, abs(s.z) - 0.5);
    let d = smin(capsules(s, 0.10), bank_d, 0.2) - (lumps - 0.33) * 0.20;

    let env = envelope(p, w.x);
    m.cold = solid(d, 0.035) * (0.35 + 1.1 * lumps) * env;
    m.room = max(d, 0.0);
    // Thin smoke that peels off the bank.
    m.cold += 0.035 * smoothstep(0.35, -0.1, d) * smoothstep(0.15, 0.5, lumps) * env;

    if shade_only {
        return m;
    }

    // The curtain: a glowing sheet behind the dust, combed into fine vertical rays.
    let sheet = exp(-pow((p.z + 0.80 + w.z * 0.35) / 0.24, 2.0));
    let combed = q * vec3<f32>(6.5, 0.45, 2.0) + w * vec3<f32>(1.3, 0.3, 0.8) + vec3<f32>(0.0, 0.0, q.x * P.shape.y);
    let rays = 0.50 + 0.85 * fbm(combed, min(oct, 7));
    let clouds = 0.50 + 1.7 * fbm(q * 1.2 + w, min(oct, 6));
    let lit = smoothstep(-0.9, 0.35, p.y - P.shape.x + 0.4 * w.y);
    let glow = sheet * max(rays, 0.0) * pow(max(clouds, 0.05), 1.7) * lit * smoothstep(P.scene.w, 0.3, length(p.xy * vec2<f32>(0.62, 0.95)) + 0.8 * w.y);
    let blue = smoothstep(-0.25, 0.55, noise(q * 0.8 + 3.0) + 0.55 * (p.y - 0.4));
    let near_star = 1.0 + 3.0 * exp(-3.0 * length(p.xy - P.lights[0].xy));
    m.lines = mix(vec4<f32>(0.55, 0.95, 0.05, 0.10), vec4<f32>(0.10, 0.60, 0.65, 0.45), blue) * glow * near_star * 4.6;
    m.hot = 0.05 * exp(-max(d, 0.0) * 12.0) * env;
    return m;
}

fn cliffs(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let w = warp3(q * 1.3, min(oct, 5));
    let s = p + w * 0.36 * P.matter.x;
    let ridge = 0.42 * noise(vec3<f32>(q.x * 1.3, 0.0, q.z * 1.1)) + 0.22 * noise(vec3<f32>(q.x * 3.1, 4.0, q.z * 2.3));
    let lumps = billow((q + w * 0.24) * vec3<f32>(1.0, 0.60, 1.0) * 3.0, oct);
    let wall = s.y * 0.8 + 0.22 * s.z - P.shape.x - ridge + P.shape.y * s.x;
    let d = smin(wall, capsules(s, 0.15), 0.22) - (lumps - 0.36) * 0.62;

    let env = envelope(p, w.x);
    m.cold = solid(d, 0.035) * (0.25 + 1.6 * lumps) * env;
    m.room = max(d, 0.0);
    if shade_only {
        return m;
    }
    let mist = max(0.42 + 1.2 * fbm(q * vec3<f32>(1.8, 0.9, 1.8) + w * 1.1, min(oct, 7)), 0.0);
    m.hot = (0.36 * exp(-max(d, 0.0) * 9.0) * mist + 0.19 * mist * mist) * env;
    return m;
}

fn rosette(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let w = warp3(q * 1.5, min(oct, 5));
    let s = p + w * 0.62 * P.matter.x;
    let r = length(s * vec3<f32>(1.0, 1.0, 0.85));
    let dir = s / max(r, 1e-3);
    // Trunks: noise that is long in the radial direction points at the cluster.
    let trunks = billow(dir * 3.4 + P.origin.xyz + vec3<f32>(r * 1.3) + w * 0.5, oct);
    let puffs = fbm(q * 2.3 + w * 1.2, oct);
    let hole = P.shape.x;
    let shell = smoothstep(hole * 0.75, hole * 1.5, r) * smoothstep(1.75, 0.7, r + 0.5 * puffs);

    let env = envelope(p, w.x);
    let gas = max(0.34 + puffs * 1.35, 0.0);
    m.hot = shell * gas * gas * 0.75 * env;
    let dark = smoothstep(0.42, 0.72, trunks + puffs * 0.55) * smoothstep(hole * 0.75, hole * 1.6, r);
    m.cold = dark * 0.42 * (0.3 + trunks) * env;
    return m;
}

fn planetary(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let along = dot(p, P.axis.xyz);
    let across = p - along * P.axis.xyz;
    let w = warp3(q * 2.2, min(oct, 4));
    let s = across / P.shape.x + P.axis.xyz * along / P.shape.y + w * 0.16 * P.matter.x;
    let e = length(s);
    let dir = s / max(e, 1e-3);

    // Cometary knots: spokes at high angular frequency, long along the radius.
    let spokes = billow(dir * 9.0 + P.origin.xyz + vec3<f32>(e * 1.1), oct);
    let clumps = 0.6 + 1.7 * fbm(q * 2.6 + w * 1.5, oct);
    // Loops: the shell is a stack of torn layers, not one smooth wall.
    let tear = 0.30 * fbm(dir * 2.6 + P.origin.yzx, 5);
    let inner = exp(-pow((e - 0.74 - tear) / 0.10, 2.0));
    let rim = exp(-pow((e - 0.95 - tear * 0.8) / 0.055, 2.0)) + 0.5 * exp(-pow((e - 1.02 + tear) / 0.035, 2.0));
    let edge = exp(-pow((e - 1.10 - tear * 0.5) / 0.06, 2.0));
    let fill = smoothstep(1.0, 0.45, e) * 0.16;
    let petals = 0.5 + 0.5 * noise(dir * 3.0 + P.origin.zxy);
    let halo = smoothstep(1.05, 1.2, e) * exp(-max(e - 1.1, 0.0) * 3.4) * (0.35 + spokes) * petals;
    let rings = 0.6 + 0.4 * sin(e * P.shape.z);
    let knots = mix(1.0, 2.6 * pow(smoothstep(0.62, 0.05, spokes), 2.0), 0.85);
    // The shell is a barrel: open at the poles, bright at the waist.
    let pole = abs(dot(dir, P.axis.xyz));
    let barrel = mix(1.0, 0.10, smoothstep(0.35, 0.95, pole));
    let bright = max(clumps, 0.0) * barrel;
    let env = envelope(p, 0.0);

    m.lines = vec4<f32>(
        (edge * 1.0 + rim * 0.35) * knots * bright + halo * 0.22 * rings,
        (rim * 1.25 + edge * 0.55 + inner * 0.18) * knots * bright + halo * 0.34 * rings,
        (inner * 1.25 + fill * 2.6) * mix(barrel, bright, 0.6) + fill * 2.2 * max(clumps, 0.0) + rim * 0.18 * barrel + halo * 0.07,
        fill * 0.05,
    ) * 1.5 * env;
    m.cold = (edge + rim) * smoothstep(0.48, 0.80, spokes) * 0.07 * env;
    return m;
}

fn butterfly(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let w = warp3(q * 1.8, min(oct, 4));
    let s = p + w * 0.2 * P.matter.x * smoothstep(0.05, 0.7, length(p));
    let along = dot(s, P.axis.xyz);
    let radial = s - along * P.axis.xyz;
    let r = length(radial);
    let z = abs(along);
    let wall = P.shape.x + P.shape.y * pow(z, 0.72);
    let len = length(s);
    let dir = s / max(len, 1e-3);

    // Everything streams outwards, so the noise is stretched along the radius.
    let streams = billow(dir * 5.5 + P.origin.xyz + vec3<f32>(len * 0.8), oct);
    let clumps = max(0.55 + 1.2 * fbm(q * 2.4 + w, oct), 0.0);
    let end = smoothstep(1.7, 0.6, len + 0.8 * w.y);
    let skin = exp(-pow((r - wall) / (0.035 + 0.10 * z), 2.0));
    let inside = smoothstep(wall, wall * 0.35, r) * smoothstep(0.02, 0.2, z);
    let torn = 0.35 + 1.4 * smoothstep(0.1, 0.6, streams);

    m.lines = vec4<f32>(
        skin * torn * 0.95,
        skin * torn * 0.75 + inside * 0.20 * clumps,
        inside * (0.85 * clumps + 0.15) + skin * 0.15,
        inside * exp(-z * 6.0) * 0.6,
    ) * end * clumps / (0.05 + len * (0.6 + 0.9 * len)) * 2.2;
    let torus = exp(-pow((along + 0.10 * w.z) / 0.05, 2.0)) * smoothstep(0.30, 0.05, r + 0.3 * w.x) * (0.2 + streams);
    m.cold = (torus * 1.2 + skin * smoothstep(0.50, 0.8, streams) * 0.12) * end;
    return m;
}

fn remnant(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let w = warp3(q * 1.1, 4);
    let s = q + w * 0.40 * P.matter.x;
    let stretched = p * mix(vec3<f32>(1.0), vec3<f32>(1.2, 0.95, 1.0), P.shape.y);
    let r = length(stretched + w * 0.34);
    let env = envelope(p, 0.0);
    let mist = max(0.35 + 1.1 * fbm(s * 2.0, min(oct, 7)), 0.0);

    // Shock fronts are thin folded sheets. Where a fold is seen edge-on, it becomes a filament.
    let detail = max(oct - 2, 3);
    for (var i = 0; i < 3; i++) {
        let k = f32(i);
        let at = s * (2.3 + 0.7 * k) + vec3<f32>(k * 37.0, 0.0, k * 11.0);
        let fold = noise(at) + 0.42 * fbm(at * 2.6, detail);
        let radius = 1.12 - 0.17 * k;
        let d = r - radius - fold * P.shape.x * 2.4;
        let thin = 0.020;
        let front = exp(-pow(d / thin, 2.0));
        // Oxygen glows just behind the hydrogen front.
        let behind = exp(-pow((d + 0.040) / (thin * 1.5), 2.0));
        let patch_a = smoothstep(-0.30, 0.50, noise(q * 1.7 + 9.0 + k * 5.0));
        let patch_b = smoothstep(-0.20, 0.55, noise(q * 1.5 - 23.0 - k * 7.0));
        m.lines += vec4<f32>(front * patch_a * patch_a * 1.1, front * patch_a * 1.7, behind * patch_b * 2.0, 0.0);
    }
    let shell = exp(-pow((r - 0.95) / 0.30, 2.0));
    m.lines = m.lines * (0.3 + 1.2 * mist) * env * 3.0;
    m.lines += vec4<f32>(0.05, 0.12, 0.16, 0.0) * shell * mist * mist * env * 2.2;
    // Synchrotron light from the pulsar wind.
    m.lines.a += P.shape.z * smoothstep(0.95, 0.1, r) * (0.15 + 1.2 * mist * mist) * 1.1;
    return m;
}

fn reflection(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let w = warp3(q * 1.2, min(oct, 5));
    // Magnetic fields comb the dust into long parallel fibres.
    let bent = q + w * 0.45 * P.matter.x;
    let along = dot(bent, P.axis.xyz);
    let combed = (bent - P.axis.xyz * along * 0.90) * vec3<f32>(1.0, 1.0, 0.22);
    let fibres = 1.0 - 3.4 * abs(fbm(combed * 4.6, oct));
    let clouds = 0.36 + 1.5 * fbm(q * vec3<f32>(1.35, 1.35, 0.5) + w * 1.1, min(oct, 7));
    let env = envelope(p, w.x);
    let wisps = max(fibres, 0.0);
    let lanes = smoothstep(0.30, 0.62, billow(q * 1.7 + w * 1.4, min(oct, 7)));
    let body = max(clouds, 0.0);
    m.cold = (body * body * mix(0.03, 1.0, wisps * wisps) * 0.13 + lanes * body * 0.10) * env;
    m.hot = 0.02 * max(clouds, 0.0) * env;
    return m;
}

fn immersive(p: vec3<f32>, q: vec3<f32>, oct: i32) -> Medium {
    var m: Medium;
    let w = warp3(q * 0.9, min(oct, 5));
    let puffs = fbm(q * 1.5 + w * 1.4 * P.matter.x, oct);
    let lumps = billow(q * 1.9 + w * 0.8, oct);
    let band = exp(-pow((dot(p, P.axis.xyz) + 0.5 * w.y) / 0.75, 2.0));
    let env = envelope(p, 0.0) * mix(0.25, 1.0, band);
    let gas = max(0.20 + puffs * 1.5, 0.0);
    m.hot = gas * gas * 0.42 * env;
    m.cold = smoothstep(0.10, 0.45, puffs * 0.9 + lumps - 0.38) * (0.2 + lumps) * 0.34 * env;
    return m;
}

fn medium(p: vec3<f32>, oct: i32) -> Medium {
    let q = p + P.origin.xyz;
    var m: Medium;
    switch kind() {
        case KIND_PILLARS: { m = pillars(p, q, oct); }
        case KIND_HORSEHEAD: { m = horsehead(p, q, oct); }
        case KIND_CLIFFS: { m = cliffs(p, q, oct); }
        case KIND_ROSETTE: { m = rosette(p, q, oct); }
        case KIND_PLANETARY: { m = planetary(p, q, oct); }
        case KIND_BUTTERFLY: { m = butterfly(p, q, oct); }
        case KIND_REMNANT: { m = remnant(p, q, oct); }
        case KIND_REFLECTION: { m = reflection(p, q, oct); }
        default: { m = immersive(p, q, oct); }
    }
    if kind() >= KIND_ROSETTE {
        // No hard surface: always the plain step length.
        m.room = 0.11;
    }
    // Keeps the camera itself in clear space.
    // The shadows are the same for every camera, so they ignore this.
    let clear = select(smoothstep(0.12, 0.75, length(p - eye())), 1.0, shade_only);
    m.cold *= P.matter.z * clear;
    m.hot *= P.matter.z * clear;
    m.lines *= P.matter.z;
    return m;
}

const COLD_OPACITY: f32 = 46.0;

// Dust right in front of a surface, finer than a voxel of the light volume.
fn crevice(p: vec3<f32>, to_light: vec3<f32>, oct: i32) -> f32 {
    let depth = medium(p + to_light * 0.018, oct).cold * 0.022 + medium(p + to_light * 0.055, oct).cold * 0.045;
    return exp(-depth * COLD_OPACITY * 0.5 * P.matter.w);
}

// One slice of the light volume.
@fragment
fn fs_light(in: VsOut) -> @location(0) vec4<f32> {
    shade_only = true;
    let uvw = vec3<f32>(in.pos.xy, f32(in.pass_index) + 0.5) / LIGHT_SIZE;
    let p = (uvw * 2.0 - 1.0) * P.scene.w;
    var through = vec4<f32>(1.0);
    for (var i = 0u; i < MAX_LIGHTS; i++) {
        let light = P.lights[i];
        if light.w <= 0.0 {
            continue;
        }
        let to = light.xyz - p;
        let steps = 20;
        var depth = 0.0;
        var last = 0.0;
        for (var k = 0; k < steps; k++) {
            // Steps grow with distance: near dust shapes the shadow.
            let x = (f32(k) + 0.7) / f32(steps);
            let t = x * sqrt(x);
            depth += medium(p + to * t, 4).cold * (t - last);
            last = t;
        }
        through[i] = exp(-depth * length(to) * COLD_OPACITY * 0.45 * P.matter.w);
    }
    return through;
}

// Emission of the medium at `p`: ionisation balance under the light of nearby hot stars.
fn emission(p: vec3<f32>, m: Medium, view_dir: vec3<f32>, oct: i32) -> vec4<f32> {
    var out = m.lines;
    let total = m.cold + m.hot;
    if total < 0.004 {
        return out;
    }

    // Temperature differs from place to place, so one cloud shows more than one colour.
    let vary = exp2(2.6 * noise(p * 0.9 + P.origin.zxy) + 1.3 * noise(p * 2.3 + P.origin.yxz));
    let shadows = textureSampleLevel(light_volume, clamped, p / P.scene.w * 0.5 + 0.5, 0.0);
    for (var i = 0u; i < MAX_LIGHTS; i++) {
        let light = P.lights[i];
        if light.w <= 0.0 {
            continue;
        }
        let to = light.xyz - p;
        let dist = length(to);
        let l = to / dist;
        var flux = light.w / (dist * dist + 0.03);
        var lit = shadows[i];
        if m.cold > 0.02 {
            lit *= crevice(p, l, min(oct, 6));
        }
        // The second term is light that scatters around corners.
        flux *= lit + 0.03 * pow(lit, 0.12);

        let hardness = flux * P.scene.x * vary;
        let u = hardness / (total + 0.04);
        let ionised = u / (u + 1.2);
        let front = 4.0 * ionised * (1.0 - ionised);
        let hard = u / (u + 14.0);
        let ratio = vec4<f32>(1.0 * front, ionised * (1.0 - 0.75 * hard), 1.7 * hard * ionised, 0.0);
        // Thin gas glows in its whole volume, brightest next to the star.
        out += ratio * m.hot * flux * 2.6 / (1.0 + 0.10 * flux);

        // A cold cloud is opaque: only its skin glows. Strong light ionises the skin all the way.
        let v = hardness * 1.2;
        let skin = v / (v + 1.4);
        let crisp = v / (v + 18.0);
        let face = vec4<f32>(0.85 * (1.0 - skin * 0.85), 1.0 * skin, 1.3 * crisp * skin, 0.0) * min(v * 4.0, 1.0);
        let mu = dot(l, view_dir);
        // Backlit edges burn: dust throws most light forwards.
        let forward = 0.35 + 1.6 * pow(max(mu, 0.0), 5.0);
        let glow = m.cold * flux * COLD_OPACITY;
        out += face * glow * (0.30 + 0.5 * forward);
        out.a += glow * forward * 0.30;
    }
    return out;
}

// Faint gas far behind the subject, so that no part of the sky is empty.
fn backdrop(dir: vec3<f32>, oct: i32) -> vec4<f32> {
    let q = dir * 1.5 + P.origin.yzx;
    let w = warp3(q, min(oct, 5));
    let clouds = max(0.30 + fbm(q * 1.4 + w * 1.4, oct), 0.0);
    let oxygen = max(0.16 + fbm(q * 1.2 - w * 1.2 + 8.0, min(oct, 6)), 0.0);
    let lanes = smoothstep(0.55, 0.15, billow(q * 2.1 + w * 0.9, oct));
    let band = 0.3 + 0.7 * smoothstep(-0.4, 0.5, w.y + 0.2);
    let c = clouds * clouds * lanes * band;
    // Gas behind the cluster catches its light.
    let cam = eye();
    var halo = 0.0;
    for (var i = 0u; i < MAX_LIGHTS; i++) {
        let away = 1.0 - dot(dir, normalize(P.lights[i].xyz - cam));
        halo += min(P.lights[i].w, 2.0) * (exp(-away * 9.0) + 0.6 * exp(-away * 60.0));
    }
    let shine = 0.40 + 1.3 * halo;
    return vec4<f32>(0.20 * c, 0.46 * c, 1.7 * oxygen * oxygen * lanes, 0.08 * c) * P.scene.y * shine + vec4<f32>(0.0, 0.012, 0.055, 0.0) * halo * (0.4 + clouds) * P.scene.y;
}

struct Out {
    @location(0) lines: vec4<f32>,
    @location(1) through: vec4<f32>,
};

@fragment
fn fs_main(in: VsOut) -> Out {
    let sample = f32(in.pass_index);
    // R2 sequence: even coverage of the pixel for any number of samples.
    let sub = fract(vec2<f32>(0.5) + sample * vec2<f32>(0.7548777, 0.5698403));
    let size = vec2<f32>(V.right.w, V.up.w);
    let ndc = (floor(in.pos.xy) + sub) / size * 2.0 - 1.0;
    let dir = normalize(V.forward.xyz + ndc.x * V.right.xyz - ndc.y * V.up.xyz);
    let grain = pcg3d(vec3<u32>(vec2<u32>(in.pos.xy), 7u)).x >> 8u;
    let jitter = fract(f32(grain) / 16777216.0 + sample * 0.6180340);

    let cam = eye();
    // Stops the noise at the size of a pixel: more zoom, more octaves.
    let footprint = V.forward.w * max(P.scene.z, 0.6);
    let oct = clamp(i32(floor(log2(0.22 / footprint))), 3, 10);

    var sum = vec4<f32>(0.0);
    // Mean of 1 / distance, weighted with what each step adds to the image.
    var nearness = 0.0;
    var weights = 1e-4;
    // Blue light is absorbed more than red light.
    var through = vec4<f32>(1.0);
    let extinction = vec4<f32>(0.74, 0.78, 1.12, 1.0);

    let b = dot(cam, dir);
    let c = dot(cam, cam) - P.scene.w * P.scene.w;
    let disc = b * b - c;
    if disc > 0.0 {
        let root = sqrt(disc);
        let t0 = max(-b - root, 0.0);
        let t1 = -b + root;
        if t1 > t0 {
            let steps = i32(V.quality.x);
            // Same step length for every ray, so that short rays are cheap.
            let dt = 2.0 * P.scene.w / f32(steps);
            var t = t0 + dt * jitter;
            // The first factor covers rays that take only short steps.
            for (var i = 0; i < 2 * steps; i++) {
                if t > t1 || through.x < 0.004 {
                    break;
                }
                let p = cam + dir * t;
                let m = medium(p, oct);
                // Long steps through open mist, short steps at a surface.
                let len = dt * clamp(m.room * 9.0, 0.6, 2.2);
                let step_through = exp(-m.cold * COLD_OPACITY * P.matter.w * len * extinction);
                let e = emission(p, m, dir, oct);
                let light = through * (0.5 + 0.5 * step_through) * e * len;
                sum += light;
                let weight = dot(light, vec4<f32>(1.0)) + 0.5 * through.a * (1.0 - step_through.a);
                nearness += weight / max(t, 0.1);
                weights += weight;
                through *= step_through;
                t += len;
            }
        }
    }

    // The backdrop is infinitely far away, so it adds only to the weight.
    let back = backdrop(dir, oct) * through;
    sum += back;
    weights += dot(back, vec4<f32>(1.0));
    return Out(min(sum, vec4<f32>(400.0)), vec4<f32>(through.a, nearness / weights, 0.0, 1.0));
}
