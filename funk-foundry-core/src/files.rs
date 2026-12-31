//! Where files are: the disk on a computer, [`memory`] in a browser, which has none to offer.
//!
//! Only what this app needs, called as in `std::fs`. The browser's shell keeps the files in
//! memory in the browser's own storage, and hands those in [`OUTGOING`] to the user.

#[cfg(any(test, target_arch = "wasm32"))]
pub mod memory;

#[cfg(target_arch = "wasm32")]
pub use memory::shared::*;

#[cfg(not(target_arch = "wasm32"))]
pub use disk::*;

/// In a browser, files put here are downloads.
pub const OUTGOING: &str = "/Downloads";

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    pub use std::fs::{create_dir_all, read, read_to_string, remove_file, rename, write};
    use std::io::{self, BufWriter};
    use std::path::Path;

    /// A file being written.
    pub type NewFile = BufWriter<std::fs::File>;

    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    /// Fails if there is one at `path`.
    pub fn create_new(path: &Path) -> io::Result<NewFile> {
        std::fs::File::create_new(path).map(BufWriter::new)
    }

    /// The names of the files in `folder` that end in `.extension`, without it, last changed first.
    pub fn newest(folder: &Path, extension: &str) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        let mut found: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let wanted = path.extension().is_some_and(|e| e == extension);
                let name = path.file_stem()?.to_str()?.to_string();
                let changed = entry.metadata().ok()?.modified().ok()?;
                wanted.then_some((changed, name))
            })
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        found.into_iter().map(|(_, name)| name).collect()
    }
}
