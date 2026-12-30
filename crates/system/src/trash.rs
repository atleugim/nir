//! Moving folders to the Trash, only while they are still what the person was shown.

use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};

/// A file or folder as it was when it was listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
  path: PathBuf,
  identity: Identity,
}

/// What tells a file from another one put in its place.
#[cfg(unix)]
type Identity = (u64, u64);
#[cfg(windows)]
type Identity = (u64, u64);

impl Snapshot {
  /// Takes note of `path`. Fails for a link, which may lead anywhere, and for anything that isn't
  /// strictly inside `root`.
  pub fn take(path: &Path, root: &Path) -> io::Result<Self> {
    let real = path.canonicalize()?;
    let root = root.canonicalize()?;
    // Comparing with the real path also refuses a link in any folder above it.
    let inside = path.strip_prefix(&root).ok();
    let expected = inside.map(|rest| root.join(rest));
    if real == root || expected.as_deref() != Some(real.as_path()) {
      return Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "the path is a link or is outside the home folder",
      ));
    }
    Ok(Self {
      path: path.to_path_buf(),
      identity: identity(&std::fs::symlink_metadata(path)?),
    })
  }

  pub fn path(&self) -> &Path {
    &self.path
  }

  /// Moves it to the Trash, unless something else is there now.
  pub fn trash(&self, root: &Path) -> io::Result<()> {
    if Self::take(&self.path, root)? != *self {
      return Err(io::Error::other("the folder changed after the preview"));
    }
    move_to_trash(&self.path)
  }
}

#[cfg(unix)]
fn identity(metadata: &Metadata) -> Identity {
  use std::os::unix::fs::MetadataExt;
  (metadata.dev(), metadata.ino())
}

#[cfg(windows)]
fn identity(metadata: &Metadata) -> Identity {
  use std::os::windows::fs::MetadataExt;
  (metadata.creation_time(), metadata.file_attributes().into())
}

#[cfg(target_os = "macos")]
fn move_to_trash(path: &Path) -> io::Result<()> {
  use objc2_foundation::{NSFileManager, NSString, NSURL};

  let text = path
    .to_str()
    .ok_or_else(|| io::Error::other("the path is not valid text"))?;
  let url = NSURL::fileURLWithPath(&NSString::from_str(text));
  NSFileManager::defaultManager()
    .trashItemAtURL_resultingItemURL_error(&url, None)
    .map_err(|error| io::Error::other(error.localizedDescription().to_string()))
}

/// The Recycle Bin comes with the Windows version. Until then nothing is removed.
#[cfg(not(target_os = "macos"))]
fn move_to_trash(_path: &Path) -> io::Result<()> {
  Err(io::Error::new(
    io::ErrorKind::Unsupported,
    "not available on this platform",
  ))
}

#[cfg(all(test, unix))]
mod tests {
  use super::*;
  use std::fs;

  struct Folder(PathBuf);

  impl Folder {
    fn new(name: &str) -> Self {
      let path = std::env::temp_dir()
        .canonicalize()
        .expect("a temporary folder")
        .join(format!("nir-trash-{name}-{}", std::process::id()));
      fs::create_dir_all(path.join("project/dist")).expect("a test project");
      Self(path)
    }
  }

  impl Drop for Folder {
    fn drop(&mut self) {
      let _ = fs::remove_dir_all(&self.0);
    }
  }

  #[test]
  fn links_and_outside_paths_are_refused() {
    let folder = Folder::new("links");
    let root = &folder.0;
    let link = root.join("project/link");
    std::os::unix::fs::symlink(root.join("project/dist"), &link).expect("a link");
    std::os::unix::fs::symlink(root.join("project"), root.join("other")).expect("a link");
    assert!(Snapshot::take(&link, root).is_err());
    assert!(Snapshot::take(&root.join("other/dist"), root).is_err());
    assert!(Snapshot::take(&root.join("project/../project/dist"), root).is_err());
    assert!(Snapshot::take(root, root).is_err());
    assert!(Snapshot::take(Path::new("/usr/bin"), root).is_err());
    assert!(Snapshot::take(&root.join("project/dist"), root).is_ok());
  }

  #[test]
  fn a_folder_put_in_its_place_is_not_removed() {
    let folder = Folder::new("replaced");
    let root = &folder.0;
    let dist = root.join("project/dist");
    let seen = Snapshot::take(&dist, root).expect("it is there");
    // Renamed, not deleted, so the new folder can't get the old one's inode.
    fs::rename(&dist, root.join("project/old")).expect("rename");
    fs::create_dir(&dist).expect("a new folder");
    assert!(seen.trash(root).is_err());
    assert!(dist.exists());
  }
}
