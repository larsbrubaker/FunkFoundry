//! Files in memory, for the browser.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
struct File {
    bytes: Vec<u8>,
    /// When it was written, counted in writes.
    changed: u64,
}

#[derive(Default)]
pub struct Memory {
    files: BTreeMap<PathBuf, File>,
    writes: u64,
    /// Written, renamed or removed since [`Memory::take_changes`].
    touched: BTreeSet<PathBuf>,
}

/// A file as the browser is to keep it, or `None` when it is gone.
pub type Change = (PathBuf, Option<(Vec<u8>, u64)>);

fn missing(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{} is not there", path.display()),
    )
}

impl Memory {
    /// Puts back a file that was kept from an earlier visit.
    pub fn restore(&mut self, path: PathBuf, bytes: Vec<u8>, changed: u64) {
        self.writes = self.writes.max(changed);
        self.files.insert(path, File { bytes, changed });
    }

    pub fn write(&mut self, path: &Path, bytes: Vec<u8>) {
        self.writes += 1;
        self.touched.insert(path.into());
        let changed = self.writes;
        self.files.insert(path.into(), File { bytes, changed });
    }

    pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let file = self.files.get(path).ok_or_else(|| missing(path))?;
        Ok(file.bytes.clone())
    }

    pub fn exists(&self, path: &Path) -> bool {
        self.files.contains_key(path)
    }

    pub fn remove(&mut self, path: &Path) -> io::Result<()> {
        self.files.remove(path).ok_or_else(|| missing(path))?;
        self.touched.insert(path.into());
        Ok(())
    }

    pub fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let file = self.files.remove(from).ok_or_else(|| missing(from))?;
        self.touched.extend([from.into(), to.into()]);
        self.files.insert(to.into(), file);
        Ok(())
    }

    pub fn newest(&self, folder: &Path, extension: &str) -> Vec<String> {
        let mut found: Vec<_> = self
            .files
            .iter()
            .filter(|(path, _)| {
                path.parent() == Some(folder) && path.extension().is_some_and(|e| e == extension)
            })
            .filter_map(|(path, file)| Some((file.changed, path.file_stem()?.to_str()?)))
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        found.into_iter().map(|(_, name)| name.into()).collect()
    }

    /// Takes the finished files out of `folder`; drafts, whose names begin with a dot, stay.
    pub fn take_from(&mut self, folder: &Path) -> Vec<(String, Vec<u8>)> {
        let ready: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|path| path.parent() == Some(folder))
            .filter(|path| !name(path).starts_with('.'))
            .cloned()
            .collect();
        ready
            .into_iter()
            .filter_map(|path| Some((name(&path), self.files.remove(&path)?.bytes)))
            .collect()
    }

    /// What to keep, or forget, that is not in `except`.
    pub fn take_changes(&mut self, except: &Path) -> Vec<Change> {
        std::mem::take(&mut self.touched)
            .into_iter()
            .filter(|path| !path.starts_with(except))
            .map(|path| {
                let file = self.files.get(&path);
                let file = file.map(|f| (f.bytes.clone(), f.changed));
                (path, file)
            })
            .collect()
    }
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// The one set of files the page has, called as `std::fs` is.
#[cfg(target_arch = "wasm32")]
pub mod shared {
    use super::{Change, Memory};
    use crate::files::OUTGOING;
    use std::cell::RefCell;
    use std::io::{self, Cursor, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};

    thread_local! {
        static FILES: RefCell<Memory> = RefCell::default();
    }

    fn with<T>(act: impl FnOnce(&mut Memory) -> T) -> T {
        FILES.with_borrow_mut(act)
    }

    pub fn restore(path: PathBuf, bytes: Vec<u8>, changed: u64) {
        with(|m| m.restore(path, bytes, changed));
    }

    pub fn take_changes() -> Vec<Change> {
        with(|m| m.take_changes(Path::new(OUTGOING)))
    }

    pub fn take_downloads() -> Vec<(String, Vec<u8>)> {
        with(|m| m.take_from(Path::new(OUTGOING)))
    }

    pub fn create_dir_all(_: impl AsRef<Path>) -> io::Result<()> {
        Ok(())
    }

    pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
        with(|m| m.read(path.as_ref()))
    }

    pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
        String::from_utf8(read(path)?).map_err(io::Error::other)
    }

    pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
        with(|m| m.write(path.as_ref(), bytes.as_ref().to_vec()));
        Ok(())
    }

    pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
        with(|m| m.rename(from.as_ref(), to.as_ref()))
    }

    pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
        with(|m| m.remove(path.as_ref()))
    }

    pub fn exists(path: &Path) -> bool {
        with(|m| m.exists(path))
    }

    pub fn newest(folder: &Path, extension: &str) -> Vec<String> {
        with(|m| m.newest(folder, extension))
    }

    /// A file being written. It is there once this is dropped.
    pub struct NewFile {
        path: PathBuf,
        bytes: Cursor<Vec<u8>>,
    }

    pub fn create_new(path: &Path) -> io::Result<NewFile> {
        if exists(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(NewFile {
            path: path.into(),
            bytes: Cursor::default(),
        })
    }

    impl Write for NewFile {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.bytes.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for NewFile {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.bytes.seek(to)
        }
    }

    impl Drop for NewFile {
        fn drop(&mut self) {
            let bytes = std::mem::take(self.bytes.get_mut());
            with(|m| m.write(&self.path, bytes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_listed_newest_first_and_changes_are_told_once() {
        let mut m = Memory::default();
        let songs = Path::new("/Songs");
        m.restore(songs.join("kept.json"), b"k".to_vec(), 7);
        m.write(&songs.join("a.json"), b"a".to_vec());
        m.write(&songs.join("b.draft"), b"b".to_vec());
        m.rename(&songs.join("b.draft"), &songs.join("b.json"))
            .unwrap();
        m.write(&songs.join("kept.json"), b"again".to_vec());
        assert_eq!(m.newest(songs, "json"), ["kept", "b", "a"]);
        let changes = m.take_changes(Path::new("/Downloads"));
        assert_eq!(changes.len(), 4);
        assert!(changes.contains(&(songs.join("b.draft"), None)));
        assert!(changes.contains(&(songs.join("a.json"), Some((b"a".to_vec(), 8)))));
        assert!(m.take_changes(Path::new("/Downloads")).is_empty());
        assert!(m.read(&songs.join("b.draft")).is_err());
        assert!(m.remove(&songs.join("b.draft")).is_err());
    }

    #[test]
    fn finished_downloads_leave_and_are_not_kept() {
        let mut m = Memory::default();
        let out = Path::new("/Downloads");
        m.write(&out.join(".draft.part"), vec![1]);
        m.write(&out.join("song.mp3"), vec![2]);
        assert_eq!(m.take_from(out), [("song.mp3".to_string(), vec![2])]);
        assert!(m.take_from(out).is_empty());
        assert!(m.take_changes(out).is_empty());
    }
}
