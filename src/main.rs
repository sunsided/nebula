//! Procedural false-colour nebulae, baked into a skybox on the GPU.
//!
//! The gas is ray-marched once into emission-line textures, and the stars are drawn per screen
//! pixel on top. See [`gpu`] for the pipeline.
#![forbid(unsafe_code)]

mod app;
mod camera;
mod gpu;
mod look;
#[cfg(not(target_arch = "wasm32"))]
mod offline;
mod palette;
mod recipe;
mod rng;
mod theme;
mod widgets;

/// Command line help.
#[cfg(not(target_arch = "wasm32"))]
const USAGE: &str = "\
Usage: nebula                       open the window
       nebula shots DIR [OPTIONS]   write one PNG for each nebula
       nebula skybox DIR [OPTIONS]  write six cube faces for each nebula

Options:
  --only NAME      only the kinds whose name contains NAME
  --seed N         first seed (default 1)
  --seeds N        number of seeds for each kind (default 1)
  --size WxH       image size (default 1920x1080); a skybox uses W for both edges
  --samples N      samples for each pixel, 1 to 32 (default 32)";

/// Opens the window, or writes images if the first argument is `shots` or `skybox`.
#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    env_logger::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        None => open_window(),
        Some((command, rest)) if command == "shots" => shots(rest, false),
        Some((command, rest)) if command == "skybox" => shots(rest, true),
        Some(_) => Err(USAGE.into()),
    }
}

/// Runs the user interface until the window closes.
#[cfg(not(target_arch = "wasm32"))]
fn open_window() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Nebula")
            .with_inner_size([1600.0, 960.0]),
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    eframe::run_native(
        "nebula",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)?))),
    )
    .map_err(|e| e.to_string().into())
}

/// The default setup of eframe, plus timestamps for the bake timer if the GPU has them.
#[cfg(not(target_arch = "wasm32"))]
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};

    let mut options = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        let default = std::sync::Arc::clone(&setup.device_descriptor);
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut descriptor = default(adapter);
            descriptor.required_features |= adapter.features() & gpu::timer::FEATURES;
            descriptor
        });
    }

    options
}

/// Parses the options of the `shots` and `skybox` commands and runs them.
#[cfg(not(target_arch = "wasm32"))]
fn shots(args: &[String], skybox: bool) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (dir, options) = args.split_first().ok_or(USAGE)?;
    let mut job = offline::Job {
        skybox,
        ..Default::default()
    };
    for pair in options.chunks(2) {
        let [name, value] = pair else {
            return Err(USAGE.into());
        };
        match name.as_str() {
            "--only" => job.only = value.to_lowercase(),
            "--seed" => job.first_seed = value.parse()?,
            "--seeds" => job.seeds = value.parse()?,
            "--samples" => job.samples = value.parse::<u32>()?.max(1),
            "--size" => {
                let (width, height) = value.split_once('x').ok_or(USAGE)?;
                job.size = [width.parse::<u32>()?.max(1), height.parse::<u32>()?.max(1)];
            }
            _ => return Err(USAGE.into()),
        }
    }

    offline::shots(dir.as_ref(), &job)
}

/// Starts the app on the canvas of the page.
#[cfg(target_arch = "wasm32")]
fn main() {
    use web_sys::wasm_bindgen::JsCast as _;

    eframe::WebLogger::init(log::LevelFilter::Warn).ok();
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window().and_then(|w| w.document());
        let canvas = document
            .as_ref()
            .and_then(|d| d.get_element_by_id("nebula"))
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("index.html has a canvas with the id `nebula`");

        let app = Box::new(|cc: &eframe::CreationContext<'_>| {
            Ok(Box::new(app::App::new(cc)?) as Box<dyn eframe::App>)
        });
        let started = eframe::WebRunner::new()
            .start(canvas, eframe::WebOptions::default(), app)
            .await;
        let Err(error) = started else { return };
        log::error!("The app did not start: {error:?}");
        if let Some(note) = document.and_then(|d| d.get_element_by_id("note")) {
            note.set_text_content(Some("This page needs WebGPU or WebGL 2."));
        }
    });
}
