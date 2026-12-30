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

With [Task](https://taskfile.dev), `task` lists shortcuts for these commands and for the checks.

Drag to look, scroll to zoom, double-click to go back, `Space` for a new nebula, `H` to hide the
panel. Double-click a slider to reset it.

## How it works

1. **Volumes:** `shaders/noise.wgsl` fills a small noise texture once. For each nebula, the light pass
   in `shaders/bake.wgsl` stores the shadows of all stars in a 96³ texture.
2. **Camera in motion** (`shaders/flow.wgsl`): each frame ray-marches a small image of the current view
   and adds it to the picture so far, as games do for clouds. Old pixels that do not agree with the
   new image are corrected, so fast motion can make the gas softer, but cannot bend it.
3. **Camera at rest** (`shaders/bake.wgsl`): small tiles build a picture with 32 samples for each pixel
   of the screen. When it is done, it costs nothing.
4. **Sky:** `shaders/sky.wgsl` runs each frame. It adds glow, maps lines to colours, and draws the stars.
   Dark dust hides the stars behind it. A planet for scale is optional, and off by default.

Where the GPU has timestamps, a timer keeps the work near **GPU time** (6 ms for each frame by default).
Elsewhere, the renderer aims at 60 frames per second.

## Flight

Fly with W A S D, and with Q and E for down and up, or tick **Drift past the nebula**. The gas has a
radius of about 2 units, and the ship stays within about 1 to 2 units of the start.

## In a game

`src/gpu.rs` needs wgpu (here from eframe) but no user interface. Call `set_params` once for each nebula
and `set_screen_size` for each window size. Then call `advance`, `set_sky` and `draw` for each frame.

## Skybox files

The faces are `px nx py ny pz nz`, in the WebGPU / Direct3D cube map layout. Baked stars can only be
as sharp as a texel. For sharp stars in your own engine, export with **Number** (stars) at 0 and draw
them with the star functions of `sky.wgsl`.

## GitHub Pages

`.github/workflows/pages.yml` builds and publishes each push to `main`. Set the Pages source to
"GitHub Actions" in the repository settings first.

## License

[EUPL-1.2](LICENSE)
