# Nebula

A procedural generator for false-colour space nebulae. Every seed is a new sky, and every sky is a
full skybox.

![One nebula of each kind](docs/images/gallery.jpg)

- **Nine kinds:** pillars, horsehead, cliffs, rosette, planetary, butterfly, supernova remnant,
  reflection, and an immersive cloud that surrounds the camera.
- **Emission lines, not paint:** the shader computes S II, Hα and O III from the light of nearby hot
  stars. A palette (Hubble, Webb, natural, …) maps the lines to colours, so it changes at once.
- **Sharp at any size:** stars are drawn per screen pixel and are never baked. When the camera
  rests, the gas renders again at native resolution, with more detail the closer you zoom.

## Run

```sh
cargo run --release                                  # desktop
cargo run --release -- shots out --seeds 4           # one PNG for each kind and seed
cargo run --release -- skybox out --only pillars --size 4096x4096
trunk serve --release                                # browser, http://localhost:8080
```

Drag to look, scroll to zoom, double-click to go back, `Space` for a new nebula, `H` to hide the
panel. Double-click a slider to reset it.

## How it works

1. **Volumes:** `shaders/noise.wgsl` fills a small noise texture once. For each nebula, the light pass
   in `shaders/bake.wgsl` stores the shadows of all stars in a 96³ texture.
2. **Bake:** `shaders/bake.wgsl` ray-marches the gas in small tiles into a preview cube, a large cube
   and a screen-sized target. Where the GPU has timestamps, a timer keeps this within **GPU time** (4 ms
   for each frame by default). When the bake is done, it costs nothing.
3. **Sky:** `shaders/sky.wgsl` runs each frame. It blends the best texture that is ready, adds glow,
   maps lines to colours, and draws the stars. A planet for scale is optional, and off by default.

## In a game

`src/gpu.rs` needs wgpu (here from eframe) but no user interface: call `set_params`, then `advance` and
`draw` each frame. The camera can turn freely. It cannot fly through the gas: the nebula is infinitely
far away.

## Skybox files

The faces are `px nx py ny pz nz`, in the WebGPU / Direct3D cube map layout. Baked stars can only be
as sharp as a texel. For sharp stars in your own engine, export with **Number** (stars) at 0 and draw
them with the star functions of `sky.wgsl`.

## GitHub Pages

`.github/workflows/pages.yml` builds and publishes each push to `main`. Set the Pages source to
"GitHub Actions" in the repository settings first.
