//! The commands that answer in the terminal instead of opening the window.

use funk_foundry_core::listen::{self, Heard};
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
        _ => return false,
    };
    if let Err(problem) = done {
        eprintln!("{problem}");
        std::process::exit(1);
    }
    true
}

/// `what` is a WAV file, a song's file, its name, or "demo".
fn listen(library: &Library, what: &str, picture: Option<&Path>) -> Result<(), String> {
    let read = || std::fs::read(what).map_err(|e| format!("{what}: {e}"));
    let heard: Heard = if what.ends_with(".wav") {
        let (rate, frames) = wav::read(&read()?)?;
        listen::recording(what, &frames, rate)
    } else if what.ends_with(".json") {
        let text = String::from_utf8(read()?).map_err(|e| e.to_string())?;
        listen::song(&Project::from_json(&text)?)?
    } else if what == "demo" {
        listen::song(&demo::song())?
    } else {
        let project = library.open(what).map_err(|e| format!("\"{what}\": {e}"))?;
        listen::song(&project)?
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
