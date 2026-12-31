//! Asks where an export goes and which sound to load, with the system's own dialogs.
//!
//! A dialog does not hold up the interface, so the music and its lights go on behind it.

use funk_foundry_core::library::{free_file, Library};
use funk_foundry_core::ui::{read_sound, Dialogs, OpenSound, SaveAs};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;

const FOLDER: &str = "export-folder.json";

/// The folder chosen last, if it is still there.
fn last_folder(config: Option<&Path>) -> Option<PathBuf> {
    let text = std::fs::read_to_string(config?.join(FOLDER)).ok()?;
    let folder: PathBuf = serde_json::from_str(&text).ok()?;
    folder.is_dir().then_some(folder)
}

fn remember(config: Option<&Path>, file: &Path) {
    // Only a convenience: without it the dialog starts in the usual folder.
    if let (Some(config), Some(folder)) = (config, file.parent()) {
        if let Ok(text) = serde_json::to_string(folder) {
            let _ = std::fs::create_dir_all(config)
                .and_then(|()| std::fs::write(config.join(FOLDER), text));
        }
    }
}

pub fn dialogs(library: Library, config: Option<PathBuf>) -> Dialogs {
    Dialogs {
        save_as: save_as(library, config),
        open_sound: open_sound(),
    }
}

fn open_sound() -> OpenSound {
    Box::new(|| {
        let (answer, answers) = channel();
        let choosing = rfd::AsyncFileDialog::new()
            .set_title("Load a sound")
            .add_filter("Sounds", &["wav", "mp3", "WAV", "MP3"])
            .pick_file();
        std::thread::spawn(move || {
            if let Some(file) = pollster::block_on(choosing) {
                let _ = answer.send((file.file_name(), read_sound(file.path())));
            }
            drop(answer);
            agg_gui::animation::signal_async_state_change();
        });
        answers
    })
}

fn save_as(library: Library, config: Option<PathBuf>) -> SaveAs {
    Box::new(move |name, format| {
        let (answer, answers) = channel();
        let folder = last_folder(config.as_deref())
            .or_else(|| library.recordings().ok())
            .unwrap_or_default();
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title("Export")
            .add_filter(format.name(), &[format.extension()])
            .set_directory(&folder);
        if let Ok(file) = free_file(&folder, name, format.extension()) {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            dialog = dialog.set_file_name(name);
        }
        // Opened here, on the main thread, as macOS demands; waited for on another.
        let choosing = dialog.save_file();
        let config = config.clone();
        std::thread::spawn(move || {
            if let Some(file) = pollster::block_on(choosing) {
                remember(config.as_deref(), file.path());
                let _ = answer.send(file.path().to_path_buf());
            }
            drop(answer);
            agg_gui::animation::signal_async_state_change();
        });
        answers
    })
}
