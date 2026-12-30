# Nebula

A procedural generator for false-colour space nebulae, written in Rust and WGSL. It runs on the desktop
and [in the browser](https://sunsided.github.io/nebula/).

![One nebula of each kind](docs/images/gallery.jpg)

I once made a few skyboxes that looked fine until they were shown on a big screen, where the stars in
particular were super blurry. Here, the stars are never baked into a texture: they are drawn per screen
pixel, in every frame, and stay sharp at any zoom. The gas behind them is ray-marched, much like the clouds in
current games, and gets the full resolution of the screen as soon as the camera rests.

There are nine kinds of nebula: pillars, horsehead, cliffs, rosette, planetary, butterfly, supernova
remnant, reflection, and an immersive cloud with the camera in the middle of it. The shader doesn't
paint them in colour. It estimates how strongly S II, Hα and O III glow in the light of the nearby hot
stars, and a palette (Hubble, Webb, natural, …) maps these emission lines to colours, which is why
switching the palette is instant.

There's also an optional planet, for scale.

## Running it

To open the window:

```sh
cargo run --release
```

To write images without one, either as plain views or as the six faces of a skybox:

```sh
cargo run --release -- shots out --seeds 4
cargo run --release -- skybox out --only pillars --size 4096x4096
```

For the browser version, at http://localhost:8080:

```sh
trunk serve --release
```

If you have [Task](https://taskfile.dev), `task` lists shortcuts for all of these and for the checks.

## Controls

| Input | Effect |
|---|---|
| Drag | Look around |
| Scroll | Zoom |
| `W` `A` `S` `D`, `Q` `E` | Fly, and move down and up |
| Double-click | Back to the start |
| `Space` | Discover a new nebula |
| `H` | Hide or show the panel |

Double-clicking a slider resets it. **Drift past the nebula** does the flying for you. The gas has a
radius of about 2 units and the ship stays within 1 to 2 units of its start.

## How it works

1. **Volumes:** `shaders/noise.wgsl` fills a small noise texture once. For each nebula, the light pass in
   `shaders/bake.wgsl` then stores the shadows of all its stars in a 96³ texture.
2. **Camera in motion:** each frame ray-marches a small image of the current view, and
   `shaders/flow.wgsl` adds it to the picture so far. Old pixels that disagree with the new image are
   corrected. Fast flight therefore makes the gas softer, but doesn't bend it.
3. **Camera at rest:** `shaders/bake.wgsl` builds a picture with 32 samples per screen pixel, tile by
   tile. Once that is done, there is no more gas to march until something changes.
4. **Sky:** `shaders/sky.wgsl` adds the glow, maps the lines to colours and draws the stars. Dark dust
   hides the stars behind it, as it does in the real Horsehead.

The ray marching gets a time budget, 6 ms of GPU time per frame by default. This needs a GPU with
timestamp queries; without them (e.g. in WebGL), the renderer watches the frame time and aims at 60
frames per second instead.

## Using it in a game

`src/gpu.rs` needs wgpu (here by way of eframe), but no user interface. Call `set_params` once per nebula
and `set_screen_size` whenever the window size changes, then `advance`, `set_sky` and `draw` in each
frame.

An exported skybox has the faces `px nx py ny pz nz` in the WebGPU / Direct3D cube map layout. Note that
its stars are baked after all, so they can only be as sharp as a texel. To keep them sharp in your own
engine, set **Number** under **Stars** to 0 before the export and draw them with the star functions from
`sky.wgsl`.

## GitHub Pages

`.github/workflows/pages.yml` builds and publishes every push to `main`. In a fork, set the Pages source
to "GitHub Actions" in the repository settings first.

## License

[EUPL-1.2](LICENSE)
