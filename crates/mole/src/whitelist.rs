//! The paths `mo clean` must never touch.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::Error;

/// The file Mole reads its protected paths from.
pub fn path(home: &Path) -> PathBuf {
  let name = if cfg!(windows) {
    "whitelist.txt"
  } else {
    "whitelist"
  };
  home.join(".config").join("mole").join(name)
}

/// Whether paths can be added. On macOS a file nir creates would replace Mole's own default
/// protections, so Mole has to write the first one.
pub fn is_ready(home: &Path) -> bool {
  cfg!(windows) || path(home).is_file()
}

/// Protects `target` in every later cleanup.
pub fn protect(home: &Path, target: &Path) -> Result<(), Error> {
  if !is_ready(home) {
    return Err(Error::Unreadable(
      "mo has not made its list of protected paths yet",
    ));
  }
  let target = target
    .to_str()
    .filter(|target| !target.contains(['\n', '\r', '*', '?', '[']))
    .ok_or(Error::Unreadable("the path can't be protected"))?;
  let io = |error: std::io::Error| Error::Io(error.to_string());
  let file = path(home);
  let current = match std::fs::read_to_string(&file) {
    Ok(current) => current,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
    Err(error) => return Err(io(error)),
  };
  if current.lines().any(|line| line.trim() == target) {
    return Ok(());
  }
  let separator = if current.is_empty() || current.ends_with('\n') {
    ""
  } else {
    "\n"
  };
  std::fs::OpenOptions::new()
    .create(true)
    .append(true)
    .open(&file)
    .and_then(|mut file| file.write_all(format!("{separator}{target}\n").as_bytes()))
    .map_err(io)
}

#[cfg(all(test, unix))]
mod tests {
  use super::*;

  fn home(name: &str) -> PathBuf {
    let home = std::env::temp_dir().join(format!("nir-whitelist-{name}-{}", std::process::id()));
    std::fs::create_dir_all(home.join(".config/mole")).expect("a temporary home");
    home
  }

  #[test]
  fn a_path_is_added_once_and_the_rest_stays() {
    let home = home("add");
    std::fs::write(path(&home), "# mine\n/keep").expect("write the list");
    protect(&home, Path::new("/Users/me/x")).expect("added");
    protect(&home, Path::new("/Users/me/x")).expect("already there");
    let list = std::fs::read_to_string(path(&home)).expect("read the list");
    std::fs::remove_dir_all(&home).expect("clean up");
    assert_eq!(list, "# mine\n/keep\n/Users/me/x\n");
  }

  #[test]
  fn nir_never_creates_the_list_or_adds_a_pattern() {
    let home = home("missing");
    assert!(protect(&home, Path::new("/Users/me/x")).is_err());
    assert!(!path(&home).exists());
    std::fs::write(path(&home), "").expect("write the list");
    assert!(protect(&home, Path::new("/Users/me/*")).is_err());
    std::fs::remove_dir_all(&home).expect("clean up");
  }
}
