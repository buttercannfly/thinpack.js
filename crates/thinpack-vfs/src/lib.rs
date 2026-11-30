use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use thinpack_core::{VirtualEntry, VirtualFiles, VirtualStat};
use thinpack_resolve::{FileSystem, Format};

#[derive(Debug)]
pub struct Vfs {
    payload: Arc<thinpack_pack::Pack>,
    files: BTreeMap<PathBuf, Range<usize>>,
    directories: BTreeSet<PathBuf>,
    formats: BTreeMap<PathBuf, Format>,
}

/// The virtual root a payload is mounted at.
///
/// Paths under it belong to the payload; the rest of the path space is the host
/// file system, and both the `fs` module and the module loader split on it.
pub const ROOT: &str = "/app";

/// The blob range a file record names, when it fits the blob.
fn file_range(record: &thinpack_pack::FileRecord, blob_len: usize) -> Option<Range<usize>> {
    let start = usize::try_from(record.offset).ok()?;
    let end = start.checked_add(record.length as usize)?;
    (end <= blob_len).then_some(start..end)
}

impl Vfs {
    /// Builds a virtual file system over a payload copy.
    ///
    /// The runtime shares its payload instead; this keeps the constructor for
    /// callers that only have a borrowed [`thinpack_pack::Pack`].
    ///
    /// # Errors
    ///
    /// Returns [`thinpack_pack::Error::Invalid`] when a file in the manifest lives
    /// outside `/app` or is missing from the payload blob.
    pub fn from_pack(pack: &thinpack_pack::Pack) -> Result<Self, thinpack_pack::Error> {
        Self::from_shared(Arc::new(thinpack_pack::Pack {
            manifest: pack.manifest.clone(),
            blob: pack.blob.clone(),
        }))
    }

    /// Builds a virtual file system that indexes the shared payload in place.
    ///
    /// File records become ranges into the payload blob, so the runtime, its
    /// workers and its hook isolate share one copy of every file instead of each
    /// keeping its own.
    ///
    /// # Errors
    ///
    /// Returns [`thinpack_pack::Error::Invalid`] when a file in the manifest lives
    /// outside `/app` or is missing from the payload blob.
    pub fn from_shared(pack: Arc<thinpack_pack::Pack>) -> Result<Self, thinpack_pack::Error> {
        let mut files = BTreeMap::new();
        let mut directories = BTreeSet::new();

        for record in &pack.manifest.files {
            let path = PathBuf::from(&record.path);
            if !path.starts_with(ROOT) {
                return Err(thinpack_pack::Error::Invalid(format!(
                    "{}: payload paths must live under {ROOT}",
                    record.path
                )));
            }
            let range = file_range(record, pack.blob.len()).ok_or_else(|| {
                thinpack_pack::Error::Invalid(format!(
                    "{}: missing from the payload blob",
                    record.path
                ))
            })?;
            let mut parent = path.parent();
            while let Some(directory) = parent {
                if !directories.insert(directory.to_path_buf()) {
                    break;
                }
                parent = directory.parent();
            }
            files.insert(path, range);
        }

        let mut formats = BTreeMap::new();
        for record in &pack.manifest.formats {
            let path = PathBuf::from(&record.path);
            if !path.starts_with(ROOT) || !files.contains_key(&path) {
                return Err(thinpack_pack::Error::Invalid(format!(
                    "{}: format override does not name a packed file",
                    record.path
                )));
            }
            formats.insert(path, record.format);
        }

        Ok(Self {
            payload: pack,
            files,
            directories,
            formats,
        })
    }

    /// The payload key for a path handed to `fs`.
    ///
    /// Packed paths arrive exactly as the manifest recorded them, so a path with
    /// no parent segment is its own key, borrowed, and costs no allocation. A
    /// path with `..` is resolved the way a file system resolves it: while it
    /// walks. A parent segment only cancels the directory the walk entered, so
    /// `/app/lib/../data.txt` names `/app/data.txt`, while
    /// `/app/missing/../data.txt` names nothing, because the payload holds no
    /// `missing` directory to enter. A path that leaves the mount is not
    /// resolved either; only the payload is walked.
    fn key<'a>(&self, path: &'a Path) -> Option<Cow<'a, Path>> {
        // Only `..` can change which payload path a caller means.
        if !path
            .components()
            .any(|segment| segment == Component::ParentDir)
        {
            return Some(Cow::Borrowed(path));
        }

        let mut resolved = PathBuf::from(ROOT);
        let mut segments = path.strip_prefix(ROOT).ok()?.components().peekable();
        while let Some(segment) = segments.next() {
            match segment {
                Component::ParentDir => {
                    if resolved == Path::new(ROOT) {
                        return None;
                    }
                    resolved.pop();
                }
                Component::Normal(name) => {
                    resolved.push(name);
                    // A segment with more path behind it must be a directory;
                    // nothing below a file or an unpacked directory exists.
                    if segments.peek().is_some() && !self.directories.contains(&resolved) {
                        return None;
                    }
                }
                // Only `Normal` and `ParentDir` appear: `Components` drops
                // `.`, and `strip_prefix` already removed the root.
                _ => return None,
            }
        }
        Some(Cow::Owned(resolved))
    }
}

impl VirtualFiles for Vfs {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let range = self.files.get(self.key(Path::new(path))?.as_ref())?;
        Some(self.payload.blob[range.clone()].to_vec())
    }

    fn stat(&self, path: &str) -> Option<VirtualStat> {
        let path = self.key(Path::new(path))?;
        let path = path.as_ref();
        if let Some(range) = self.files.get(path) {
            return Some(VirtualStat {
                len: range.len() as u64,
                is_file: true,
                is_dir: false,
            });
        }
        self.directories.contains(path).then_some(VirtualStat {
            len: 0,
            is_file: false,
            is_dir: true,
        })
    }

    fn entries(&self, path: &str) -> Option<Vec<VirtualEntry>> {
        let directory = self.key(Path::new(path))?;
        let directory = directory.as_ref();
        if !self.directories.contains(directory) {
            return None;
        }
        let mut entries: BTreeMap<String, bool> = BTreeMap::new();
        for file in self.files.keys() {
            if file.parent() == Some(directory)
                && let Some(name) = file.file_name()
            {
                entries.insert(name.to_string_lossy().into_owned(), false);
            }
        }
        for child in &self.directories {
            if child.parent() == Some(directory)
                && let Some(name) = child.file_name()
                && child.starts_with(ROOT)
            {
                entries.insert(name.to_string_lossy().into_owned(), true);
            }
        }
        Some(
            entries
                .into_iter()
                .map(|(name, is_dir)| VirtualEntry { name, is_dir })
                .collect(),
        )
    }
}

impl FileSystem for Vfs {
    fn is_file(&self, path: &Path) -> bool {
        self.files.contains_key(path)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.directories.contains(path)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let range = self
            .files
            .get(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(self.payload.blob[range.clone()].to_vec())
    }

    fn format_override(&self, path: &Path) -> Option<Format> {
        self.formats.get(path).copied()
    }

    fn custom_conditions(&self) -> &[String] {
        &self.payload.manifest.conditions
    }
}
