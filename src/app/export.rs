//! Saves images to disk. The work runs on its own thread, so the window stays usable.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use eframe::egui::{Button, RichText, Ui};
use eframe::egui_wgpu::RenderState;

use crate::camera::Pose;
use crate::look::Look;
use crate::offline::Studio;
use crate::recipe::Recipe;
use crate::theme::MUTED;

/// Directory for single images, below the current directory.
const SHOT_DIR: &str = "screenshots";

/// What to save.
#[derive(Clone, Copy)]
enum Task {
    /// The six cube faces, with this edge length, from this position.
    Skybox(u32, [f32; 3]),
    /// The view on the screen, without the panel.
    View(Pose, [u32; 2]),
}

/// The state of the export.
#[derive(Default)]
pub struct Export {
    /// Set for the one frame in which a button was pressed.
    asked: Option<Task>,
    /// The thread that writes the files. Returns a message for the user.
    worker: Option<JoinHandle<String>>,
    /// The result of the last export.
    message: String,
}

impl Export {
    /// Shows the buttons and the last result. `view` is what the screen shows, with its size.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        recipe: &Recipe,
        look: &Look,
        cube_size: u32,
        view: (Pose, [u32; 2]),
    ) {
        if let Some(worker) = self.worker.take_if(|w| w.is_finished()) {
            self.message = worker
                .join()
                .unwrap_or_else(|_| "The export failed.".to_owned());
        }

        let busy = self.worker.is_some();
        ui.horizontal(|ui| {
            let dir = folder(recipe, look);
            let hint = format!(
                "Six PNG faces of {cube_size} × {cube_size}, to {}",
                dir.display()
            );
            if ui
                .add_enabled(!busy, Button::new("Export skybox"))
                .on_hover_text(hint)
                .clicked()
            {
                self.asked = Some(Task::Skybox(cube_size, view.0.eye));
            }
            let hint = format!("This view at full quality, to {SHOT_DIR}");
            if ui
                .add_enabled(!busy, Button::new("Save view"))
                .on_hover_text(hint)
                .clicked()
            {
                self.asked = Some(Task::View(view.0, view.1));
            }
            if busy {
                ui.spinner();
            }
        });
        if !self.message.is_empty() {
            ui.label(RichText::new(&self.message).small().color(MUTED));
        }
    }

    /// Starts the worker if a button was pressed.
    pub fn start_if_asked(&mut self, gpu: &RenderState, recipe: &Recipe, look: &Look) {
        let Some(task) = self.asked.take() else {
            return;
        };

        self.message.clear();
        let mut studio = Studio::on(&gpu.device, &gpu.queue);
        let (recipe, look) = (*recipe, *look);
        self.worker = Some(std::thread::spawn(move || {
            match save(&mut studio, task, &recipe, &look) {
                Ok(path) => format!("Saved to {}", path.display()),
                Err(error) => format!("The export failed: {error}"),
            }
        }));
    }
}

/// Does the work and returns the path of the result.
fn save(
    studio: &mut Studio,
    task: Task,
    recipe: &Recipe,
    look: &Look,
) -> Result<PathBuf, Box<dyn Error + Send + Sync>> {
    match task {
        Task::Skybox(size, eye) => {
            let dir = unused(&folder(recipe, look));
            studio.export(recipe, look, size, eye, &dir)?;
            Ok(dir)
        }
        Task::View(view, size) => {
            let image = studio.shoot(recipe, look, view, size, true)?;
            Ok(image.save_in_dir_timestamped(SHOT_DIR)?)
        }
    }
}

/// The directory for a skybox, below the current directory.
fn folder(recipe: &Recipe, look: &Look) -> PathBuf {
    let palette = crate::palette::PALETTES[look.palette].name;
    let name = format!("{}-{}-{palette}", recipe.kind.name(), recipe.seed);

    PathBuf::from("skybox").join(name.to_lowercase())
}

/// `dir`, or the first of `dir-2`, `dir-3` and so on that does not exist. The name does not hold the
/// knobs and the position, so two different skyboxes can ask for the same directory.
fn unused(dir: &Path) -> PathBuf {
    let mut free = dir.to_owned();
    let mut number = 2_u32;
    while free.exists() {
        let mut name = dir.as_os_str().to_owned();
        name.push(format!("-{number}"));
        free = name.into();
        number += 1;
    }

    free
}

#[cfg(test)]
mod tests {
    use super::unused;

    /// An export never gets a directory that is already there.
    #[test]
    fn exports_do_not_overwrite() {
        let root = std::env::temp_dir().join(format!("nebula-test-{}", std::process::id()));
        let dir = root.join("pillars-1-hubble");
        assert_eq!(unused(&dir), dir);

        std::fs::create_dir_all(&dir).expect("the temporary directory is writable");
        let second = root.join("pillars-1-hubble-2");
        assert_eq!(unused(&dir), second);

        std::fs::create_dir(&second).expect("the temporary directory is writable");
        assert_eq!(unused(&dir), root.join("pillars-1-hubble-3"));
        std::fs::remove_dir_all(&root).expect("the test made this directory");
    }
}
