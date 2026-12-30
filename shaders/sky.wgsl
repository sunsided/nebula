// Draws the sky at screen resolution: maps emission lines to colours and adds the stars.
//
// The stars are never baked. Their size is given in screen pixels, so they stay sharp at any
// resolution and zoom.

struct Sky {
    // xyz: basis scaled by tan(fov / 2), w: viewport size in pixels
    right: vec4<f32>,
    up: vec4<f32>,
    // xyz: direction, w: angle of one pixel in radians
    forward: vec4<f32>,
    // weight of the picture at rest, index of the moving picture, exposure, contrast
    mixing: vec4<f32>,
    // saturation, star density, star brightness, number of spike axes
    look: vec4<f32>,
    // xy: viewport origin in pixels, z: seed, w: pixel scale of the star discs
    frame: vec4<f32>,
    // colours of S II, H-alpha, O III and scattered starlight
    palette: array<vec4<f32>, 4>,
    // xyz: direction, w: brightness; the sign tells if the star is behind the dust (< 0)
    heroes: array<vec4<f32>, 24>,
    // xyz: direction of the planet, w: angular radius, 0 if there is none
    planet: vec4<f32>,
    // xyz: direction from the planet to its sun, w: strength of the glow around bright gas
    sun: vec4<f32>,
    // xyz: position of the camera
    eye: vec4<f32>,
    // x: 1 if the star flares follow the camera, 0 if they are fixed to the sky
    lens: vec4<f32>,
    // xyz: position of each glow cube, w: blend weight
    glows: array<vec4<f32>, 2>,
};

@group(0) @binding(0) var<uniform> S: Sky;
@group(0) @binding(1) var smp: sampler;
// Two pictures of the moving camera, in turns, and the picture of the camera at rest.
@group(0) @binding(2) var flow_a_lines: texture_2d<f32>;
@group(0) @binding(3) var flow_a_through: texture_2d<f32>;
@group(0) @binding(4) var flow_b_lines: texture_2d<f32>;
@group(0) @binding(5) var flow_b_through: texture_2d<f32>;
@group(0) @binding(6) var rest_lines: texture_2d<f32>;
@group(0) @binding(7) var rest_through: texture_2d<f32>;
@group(0) @binding(8) var glow_a: texture_cube<f32>;
@group(0) @binding(9) var glow_b: texture_cube<f32>;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return vec4<f32>(xy, 0.0, 1.0);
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

fn unit(h: vec3<u32>) -> vec3<f32> {
    return vec3<f32>(h >> vec3<u32>(8u)) / 16777216.0;
}

fn face_dir(face: u32, uv: vec2<f32>) -> vec3<f32> {
    switch face {
        case 0u: { return vec3<f32>(1.0, uv); }
        case 1u: { return vec3<f32>(-1.0, uv); }
        case 2u: { return vec3<f32>(uv.x, 1.0, uv.y); }
        case 3u: { return vec3<f32>(uv.x, -1.0, uv.y); }
        case 4u: { return vec3<f32>(uv, 1.0); }
        default: { return vec3<f32>(uv, -1.0); }
    }
}

// xy: position on the face in -1..1, z: face index
fn to_face(d: vec3<f32>) -> vec3<f32> {
    let a = abs(d);
    if a.x >= a.y && a.x >= a.z {
        return vec3<f32>(d.yz / a.x, select(1.0, 0.0, d.x > 0.0));
    }
    if a.y >= a.z {
        return vec3<f32>(d.xz / a.y, select(3.0, 2.0, d.y > 0.0));
    }
    return vec3<f32>(d.xy / a.z, select(5.0, 4.0, d.z > 0.0));
}

// Cool orange through white to hot blue.
fn star_colour(h: f32) -> vec3<f32> {
    let cool = mix(vec3<f32>(1.0, 0.58, 0.32), vec3<f32>(1.0, 0.90, 0.78), smoothstep(0.0, 0.45, h));
    return mix(cool, vec3<f32>(0.62, 0.76, 1.0), smoothstep(0.45, 1.0, h));
}

// Position on the image plane in pixels. Distances here keep the stars round everywhere.
fn to_screen(d: vec3<f32>) -> vec2<f32> {
    let plane = vec2<f32>(dot(d, normalize(S.right.xyz)), dot(d, normalize(S.up.xyz)));
    return plane / max(dot(d, S.forward.xyz), 0.05) / S.forward.w;
}

// One star for each grid cell. `faint` is the brightness of the most common star.
fn star_layer(dir: vec3<f32>, cells: f32, layer: u32, chance: f32, faint: f32) -> vec3<f32> {
    let f = to_face(dir);
    let g = (f.xy * 0.5 + 0.5) * cells - 0.5;
    let base = floor(g);
    let face = u32(f.z);
    let here = to_screen(dir);
    var sum = vec3<f32>(0.0);
    for (var y = 0; y < 2; y++) {
        for (var x = 0; x < 2; x++) {
            let cell = base + vec2<f32>(f32(x), f32(y));
            if any(cell < vec2<f32>(0.0)) || any(cell >= vec2<f32>(cells)) {
                continue;
            }
            let key = vec3<u32>(vec2<u32>(cell), face + 6u * layer + 64u * u32(S.frame.z));
            let h = unit(pcg3d(key));
            let k = unit(pcg3d(key + vec3<u32>(7919u, 104729u, 1299709u)));
            if k.x > chance {
                continue;
            }
            let uv = (cell + 0.15 + 0.7 * h.xy) / cells * 2.0 - 1.0;
            let star = normalize(face_dir(face, uv));
            // Power law: few bright stars, very many faint ones.
            let flux = min(faint * pow(max(h.z, 0.002), -0.75), faint * 60.0);
            let r = length(to_screen(star) - here) / S.frame.w;
            let core = exp(-r * r * 1.35);
            let wing = 0.010 * flux / (1.0 + r * r * 0.7) * smoothstep(9.0, 3.0, r);
            sum += star_colour(k.y) * flux * (core + wing);
        }
    }
    return sum;
}

// Wavelengths of red, green and blue light. Diffraction spreads red the most.
const WAVES: vec3<f32> = vec3<f32>(1.18, 1.0, 0.82);

// Smooth noise around a circle with `n` cells.
fn ring_noise(turn: f32, n: f32, key: f32) -> f32 {
    let x = fract(turn) * n;
    let i = floor(x);
    let a = unit(pcg3d(vec3<u32>(u32(i), u32(key), 5u))).x;
    let b = unit(pcg3d(vec3<u32>(u32((i + 1.0) % n), u32(key), 5u))).x;
    return mix(a, b, smoothstep(0.0, 1.0, fract(x)));
}

// How much of a star the dust lets through. A soft mean, so that the flare fades at an edge.
fn star_shows(at: vec2<f32>) -> f32 {
    let size = vec2<f32>(S.right.w, S.up.w);
    var sum = 0.0;
    for (var i = 0; i < 5; i++) {
        let a = f32(i) * 1.2566371;
        let p = at + vec2<f32>(cos(a), sin(a)) * 2.5 * S.frame.w;
        sum += gas_at(vec2<f32>(p.x, -p.y) / size + 0.5).through;
    }
    return sum / 5.0;
}

// The flare of a bright star in the lens of a moving camera. `p` is the distance from the star in
// parts of the flare size, `thin` the width of one pixel in the same unit.
fn flare(p: vec2<f32>, at: vec2<f32>, key: f32, thin: f32) -> vec3<f32> {
    let r = length(p);
    // Where the star is in the image, and where the ship is, both turn the pattern.
    let place = at / S.up.w;
    let ship = dot(S.eye.xyz, vec3<f32>(1.0, 0.7, 0.8));
    let turn = 0.45 * place.x + 0.30 * place.y + 0.9 * ship;
    let outward = place / max(length(place), 1e-3);
    let skew = min(length(place), 1.0) * 0.45;

    var light = vec3<f32>(0.0);
    let axes = i32(S.look.w);
    for (var i = 0; i < axes; i++) {
        let a = 3.14159265 * (f32(i) + 0.5) / f32(axes) + turn;
        let axis = vec2<f32>(cos(a), sin(a));
        let along = dot(p, axis);
        let across = dot(p, vec2<f32>(-axis.y, axis.x)) / thin;
        // Away from the image centre, a lens pulls the spikes outward.
        let far = abs(along) / (1.0 + skew * dot(axis, outward) * sign(along));
        // Each spike is a chain of small spectra.
        let beads = 0.62 + 0.62 * cos(far * 26.0 / WAVES + key);
        let fall = exp(-far * 2.7 / WAVES);
        light += fall * mix(vec3<f32>(1.0), beads, smoothstep(0.02, 0.16, far)) * exp(-across * across * 0.8);
    }

    // Fine rays that shimmer as the view changes.
    let angle = atan2(p.y, p.x) / 6.2831853;
    let rays = ring_noise(angle + 0.35 * turn, 46.0, key) * ring_noise(angle - 0.8 * turn, 29.0, key + 40.0);
    light += 0.9 * smoothstep(0.25, 0.85, rays) * exp(-r * 6.5 / WAVES);
    // A faint ring of colours.
    let ring = (r - 0.42 * WAVES) * 16.0;
    light += 0.085 * exp(-ring * ring) * (0.3 + rays);
    return light;
}

// The same for an exported skybox. The pattern is fixed to the sky, so that the cube faces agree.
fn fixed_flare(offset: vec3<f32>, star: vec3<f32>, reach: f32, px: f32) -> vec3<f32> {
    let side = normalize(cross(star, vec3<f32>(0.13, 0.97, 0.21)));
    let p = vec2<f32>(dot(offset, side), dot(offset, cross(side, star)));
    var light = vec3<f32>(0.0);
    let axes = i32(S.look.w);
    for (var i = 0; i < axes; i++) {
        let a = 3.14159265 * (f32(i) + 0.5) / f32(axes);
        let along = abs(dot(p, vec2<f32>(cos(a), sin(a)))) / reach;
        let across = dot(p, vec2<f32>(-sin(a), cos(a))) / px;
        let beads = 0.75 + 0.25 * cos(along * 30.0 / WAVES);
        light += exp(-along * 3.0 / WAVES) * beads * exp(-across * across * 0.8);
    }
    return light;
}

// A bright star with the diffraction pattern of a telescope. `dust` is the transmittance at this
// pixel. It counts only for stars behind the nebula.
fn hero(dir: vec3<f32>, star: vec4<f32>, h: f32, key: f32, dust: vec3<f32>) -> vec3<f32> {
    let power = abs(star.w);
    let offset = dir - star.xyz;
    let r = length(offset);
    let reach = 0.058 * sqrt(power);
    if r > reach * 4.0 || power <= 0.0 || dot(star.xyz, S.forward.xyz) < 0.05 {
        return vec3<f32>(0.0);
    }

    let live = S.lens.x > 0.5;
    let behind = star.w < 0.0;
    let at = to_screen(star.xyz);
    let away = to_screen(dir) - at;
    let veil = select(vec3<f32>(1.0), dust, behind);
    // Flares form in the lens, so dust hides them only together with the star itself.
    var shows = veil;
    if live && behind {
        shows = vec3<f32>(star_shows(at));
    }

    let colour = star_colour(h);
    let disc_r = length(away) / (S.frame.w * (1.0 + 0.55 * sqrt(power)));
    let disc = 6.0 * exp(-disc_r * disc_r * 1.2) * mix(colour, vec3<f32>(1.0), 0.75);
    let glow = 0.0000060 * power / (r * r + 0.0000040) * smoothstep(reach * 4.0, 0.0, r);
    let halo = colour * min(glow, 1.4);
    var rays = vec3<f32>(0.0);
    if S.look.w > 0.5 {
        if live {
            let size = reach / S.forward.w;
            rays = flare(away / size, at, key, S.frame.w / size);
        } else {
            rays = fixed_flare(offset, star.xyz, reach, S.forward.w * S.frame.w);
        }
        rays *= mix(colour, vec3<f32>(1.0), 0.5) * 1.6;
    }
    return disc * veil + (halo + rays) * shows;
}

fn stars(dir: vec3<f32>, through: f32) -> vec3<f32> {
    // Young stars crowd around the hot ones, and the field itself is uneven.
    var crowd = 0.45 + 1.8 * smoothstep(0.35, 0.75, value_noise(dir * 3.1 + S.frame.z));
    for (var i = 0; i < 4; i++) {
        let away = length(dir - S.heroes[i].xyz);
        crowd += select(0.0, 5.0 * exp(-away * away * 90.0) + 1.5 * exp(-away * away * 12.0), S.heroes[i].w < 0.0);
    }
    let density = S.look.y * crowd;
    // Dust dims blue light first, so stars behind it turn red.
    let dust = pow(vec3<f32>(max(through, 0.0)), vec3<f32>(0.72, 1.0, 1.35));
    var field = star_layer(dir, 300.0, 0u, 0.22 * density, 0.022);
    field += star_layer(dir, 130.0, 1u, 0.11 * density, 0.05);
    field += star_layer(dir, 34.0, 2u, 0.09 * density, 0.22);
    var light = field * dust;
    // Very few stars stand in front of the nebula, so dark dust stays dark.
    light += star_layer(dir, 42.0, 3u, 0.004 * S.look.y, 0.12);
    for (var i = 0; i < 24; i++) {
        let star = S.heroes[i];
        let h = fract(f32(i) * 0.618034 + S.frame.z * 0.01);
        light += hero(dir, star, mix(0.35, 1.0, h), f32(i), dust);
    }
    return light * S.look.z;
}

struct Gas {
    lines: vec4<f32>,
    through: f32,
};

fn read(lines: texture_2d<f32>, through: texture_2d<f32>, uv: vec2<f32>) -> Gas {
    return Gas(textureSampleLevel(lines, smp, uv, 0.0), textureSampleLevel(through, smp, uv, 0.0).r);
}

// The gas at one place of the screen.
fn gas_at(uv: vec2<f32>) -> Gas {
    let rest = S.mixing.x;
    if rest >= 1.0 {
        return read(rest_lines, rest_through, uv);
    }
    var flow: Gas;
    if S.mixing.y < 0.5 {
        flow = read(flow_a_lines, flow_a_through, uv);
    } else {
        flow = read(flow_b_lines, flow_b_through, uv);
    }
    if rest <= 0.0 {
        return flow;
    }
    let calm = read(rest_lines, rest_through, uv);
    return Gas(mix(flow.lines, calm.lines, rest), mix(flow.through, calm.through, rest));
}

// Direction from the glow cube `i` to the gas along `dir`. Glow has no sharp edges, so one typical
// distance is enough.
fn from_cube(i: i32, dir: vec3<f32>) -> vec3<f32> {
    return dir + (S.eye.xyz - S.glows[i].xyz) * 0.45;
}

// One level of the glow cubes.
fn soft_light(dir: vec3<f32>, level: f32) -> vec4<f32> {
    return textureSampleLevel(glow_a, smp, from_cube(0, dir), level) * S.glows[0].w
        + textureSampleLevel(glow_b, smp, from_cube(1, dir), level) * S.glows[1].w;
}

// Gas light that spreads in the optics: a tight halo and a wide veil.
fn glow(dir: vec3<f32>) -> vec4<f32> {
    return 0.07 * soft_light(dir, 2.0) + 0.07 * soft_light(dir, 3.0)
        + 0.06 * soft_light(dir, 4.0) + 0.05 * soft_light(dir, 5.0);
}

fn develop(lines: vec4<f32>) -> vec3<f32> {
    let raw = (lines.x * S.palette[0].rgb + lines.y * S.palette[1].rgb
        + lines.z * S.palette[2].rgb + lines.w * S.palette[3].rgb) * S.mixing.z;
    let peak = max(max(raw.r, max(raw.g, raw.b)), 1e-5);
    // Film curve: a dark toe for deep space, a long shoulder for the core.
    let level = 1.0 - exp(-1.15 * pow(peak, S.mixing.w * 0.80));
    // Deeper colour in the shadows, white heat in the core.
    let hue = pow(raw / peak, vec3<f32>(mix(1.7, 1.0, level)));
    let heat = 1.0 - exp(-max(peak - 1.6, 0.0) * 0.22);
    var col = mix(hue, vec3<f32>(1.0, 0.97, 0.92), heat * 0.85) * level;
    let grey = dot(col, vec3<f32>(0.30, 0.55, 0.15));
    return max(mix(vec3<f32>(grey), col, S.look.x), vec3<f32>(0.0));
}

fn value_noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    var sum = 0.0;
    for (var c = 0; c < 8; c++) {
        let e = vec3<f32>(f32(c & 1), f32((c >> 1u) & 1), f32((c >> 2u) & 1));
        let w = mix(1.0 - u, u, e);
        sum += w.x * w.y * w.z * unit(pcg3d(vec3<u32>(vec3<i32>(i + e) + 4096))).x;
    }
    return sum;
}

// A gas giant in front of everything. Returns its light, and in `a` how much it covers.
fn planet(dir: vec3<f32>, gas_light: vec3<f32>) -> vec4<f32> {
    let radius = S.planet.w;
    if radius <= 0.0 || dot(dir, S.planet.xyz) < 0.0 {
        return vec4<f32>(0.0);
    }
    let side = normalize(cross(S.planet.xyz, vec3<f32>(0.22, 0.95, 0.10)));
    let top = cross(side, S.planet.xyz);
    let q = vec2<f32>(dot(dir, side), dot(dir, top)) / radius;
    let r = length(q);
    let px = S.forward.w / radius;
    let sun = vec3<f32>(dot(S.sun.xyz, side), dot(S.sun.xyz, top), -dot(S.sun.xyz, S.planet.xyz));

    // Air: a thin arc on the lit limb.
    let limb = dot(q / max(r, 1e-3), normalize(sun.xy + vec2<f32>(1e-4)));
    let lit_limb = smoothstep(-0.55, 0.9, limb);
    let air = (exp(-max(r - 1.0, 0.0) * 34.0) + 0.35 * exp(-max(r - 1.0, 0.0) * 9.0)) * lit_limb;
    var light = gas_light * air * step(1.0, r) * 0.9;
    let cover = smoothstep(1.0 + px, 1.0 - px, r);

    if r < 1.0 + px {
        let n = vec3<f32>(q, sqrt(max(1.0 - r * r, 0.0)));
        let day = max(dot(n, sun), 0.0);
        let bands = value_noise(vec3<f32>(n.x * 1.3, n.y * 9.0 + value_noise(n * 4.0) * 1.4, n.z * 1.3) + S.frame.z);
        let ground = mix(vec3<f32>(0.20, 0.15, 0.13), vec3<f32>(0.60, 0.50, 0.42), bands);
        let edge = pow(1.0 - n.z, 3.0);
        light += cover * (ground * (day * 1.3 + 0.10 * smoothstep(-0.9, 0.8, dot(n, normalize(vec3<f32>(sun.xy, 0.25))))) * mix(vec3<f32>(1.0), gas_light, 0.5) + gas_light * edge * lit_limb * 1.3);
    }

    // Rings, seen at a low angle.
    let tilt = 0.20;
    let ring = vec2<f32>(q.x, q.y / tilt);
    let d = length(ring);
    let front = q.y < 0.0;
    if d > 1.35 && d < 2.35 && (front || r > 1.0) {
        // Grooves finer than a pixel fade to their mean.
        let blur = px / tilt;
        let grooves = mix(value_noise(vec3<f32>(d * 14.0, 0.5, 7.5)), 0.5, smoothstep(0.08, 0.25, blur)) * 0.7
            + mix(value_noise(vec3<f32>(d * 60.0, 0.5, 2.5)), 0.5, smoothstep(0.08, 0.25, blur)) * 0.3;
        let gap = mix(smoothstep(0.02, 0.05, abs(d - 1.98)), 0.85, smoothstep(0.08, 0.25, blur));
        let opacity = grooves * gap * smoothstep(1.35, 1.45, d) * smoothstep(2.35, 2.2, d) * 0.75;
        // The planet throws its shadow over the rings.
        let behind = dot(ring, normalize(sun.xy)) < 0.0 && abs(ring.x * sun.y - ring.y * sun.x) < 1.0 * length(sun.xy);
        let lit = select(0.75, 0.04, behind);
        let dust = mix(vec3<f32>(0.85, 0.75, 0.62), gas_light, 0.4) * lit;
        light = mix(light, dust, opacity);
        return vec4<f32>(light, max(cover, opacity));
    }
    return vec4<f32>(light, cover);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(S.right.w, S.up.w);
    let uv = (pos.xy - S.frame.xy) / size;
    let ndc = uv * 2.0 - 1.0;
    let dir = normalize(S.forward.xyz + ndc.x * S.right.xyz - ndc.y * S.up.xyz);

    let gas = gas_at(uv);
    let lines = gas.lines + glow(dir) * S.sun.w;
    var col = develop(lines);
    let light = stars(dir, gas.through);
    // Screen blend: stars never clip to a hard edge on top of bright gas.
    col = 1.0 - (1.0 - min(col, vec3<f32>(1.0))) * exp(-light * 1.4);
    let air = develop(soft_light(S.sun.xyz, 4.0) * 1.5 + 0.12);
    let world = planet(dir, air);
    col = col * (1.0 - world.a) + world.rgb;
    // One step of noise hides the bands of 8-bit colour.
    let dither = unit(pcg3d(vec3<u32>(vec2<u32>(pos.xy), 3u))) - 0.5;
    return vec4<f32>(col + dither / 255.0, 1.0);
}
