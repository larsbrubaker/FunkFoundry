//! The commands that answer in the terminal instead of opening the window.

use funk_foundry_core::listen::{self, Heard};
use funk_foundry_core::mixdown::{self, Format, What};
use funk_foundry_core::song::Project;
use funk_foundry_core::{demo, wav, Library};
use std::path::Path;

/// Runs a command, if `words` is one.
pub fn run(library: &Library, words: Vec<String>) -> bool {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["songs"] => {
            library.songs().iter().for_each(|name| println!("{name}"));
            Ok(())
        }
        ["listen", what] => listen(library, what, None),
        ["listen", what, picture] => listen(library, what, Some(Path::new(picture))),
        ["export", what, file] => export(library, what, Path::new(file)),
        _ => return false,
    };
    if let Err(problem) = done {
        eprintln!("{problem}");
        std::process::exit(1);
    }
    true
}

/// `what` is a song's file, its name, or "demo".
fn song(library: &Library, what: &str) -> Result<Project, String> {
    if what == "demo" {
        return Ok(demo::song());
    }
    if what.ends_with(".json") {
        let text = std::fs::read_to_string(what).map_err(|e| format!("{what}: {e}"))?;
        let mut project = Project::from_json(&text)?;
        library.fetch_sounds(&mut project);
        return Ok(project);
    }
    library.open(what).map_err(|e| format!("\"{what}\": {e}"))
}

/// Saves a song as a WAV or MP3 file, whichever the name ends with.
fn export(library: &Library, what: &str, file: &Path) -> Result<(), String> {
    let format = Format::ALL
        .into_iter()
        .find(|f| file.extension().is_some_and(|e| e == f.extension()))
        .ok_or("the file's name must end with .wav or .mp3")?;
    let seconds = mixdown::save(&song(library, what)?, What::Song, format, file)?;
    println!("{}: {seconds:.1} s", file.display());
    Ok(())
}

/// `what` is a WAV file or a [`song`].
fn listen(library: &Library, what: &str, picture: Option<&Path>) -> Result<(), String> {
    let heard: Heard = if what.ends_with(".wav") {
        let bytes = std::fs::read(what).map_err(|e| format!("{what}: {e}"))?;
        let (rate, frames) = wav::read(&bytes)?;
        listen::recording(what, &frames, rate)
    } else {
        listen::song(&song(library, what)?)?
    };
    println!("{}", heard.report);
    if let Some(path) = picture {
        let p = heard.picture;
        let png = agg_gui::screenshot::encode_png_rgba(&p.rgba, p.width, p.height)
            .map_err(|e| e.to_string())?;
        std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("Picture: {}", path.display());
    }
    Ok(())
}
