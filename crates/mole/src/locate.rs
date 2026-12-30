//! Finding `mo` and checking it is a version whose output nir knows.

use std::path::{Path, PathBuf};

use crate::command::Mole;
use crate::text::plain;

/// The oldest `mo` nir was written against: the two editions number their releases apart.
pub const MINIMUM: Version = if cfg!(windows) {
  Version(1, 48, 0)
} else {
  Version(1, 78, 0)
};

/// A release of `mo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl std::fmt::Display for Version {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}.{}.{}", self.0, self.1, self.2)
  }
}

/// Whether there is a `mo` to work with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
  Ready(Mole),
  TooOld(Version),
  Missing,
}

/// Looks for `mo` and asks for its version. Runs a program, so keep it off the render path.
pub fn find() -> Found {
  let Some(program) = candidates().into_iter().find(|path| path.is_file()) else {
    return Found::Missing;
  };
  let mole = Mole::new(program);
  let version = mole
    .run(&["--version"])
    .ok()
    .and_then(|output| parse_version(&output));
  match version {
    Some(version) if version >= MINIMUM => Found::Ready(mole),
    Some(version) => Found::TooOld(version),
    None => Found::Missing,
  }
}

/// Where package managers put `mo`, then the PATH: an app opened from the Finder gets a PATH
/// without Homebrew's folder.
fn candidates() -> Vec<PathBuf> {
  let names: &[&str] = if cfg!(windows) {
    &["mo.exe", "mo.cmd"]
  } else {
    &["mo"]
  };
  let mut folders: Vec<PathBuf> = Vec::new();
  if cfg!(windows) {
    if let Some(home) = std::env::var_os("USERPROFILE") {
      folders.push(Path::new(&home).join("scoop").join("shims"));
    }
  } else {
    folders.push("/opt/homebrew/bin".into());
    folders.push("/usr/local/bin".into());
  }
  if let Some(path) = std::env::var_os("PATH") {
    folders.extend(std::env::split_paths(&path));
  }
  folders
    .iter()
    .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
    .collect()
}

fn parse_version(output: &str) -> Option<Version> {
  let output = plain(output);
  let number = output
    .lines()
    .find_map(|line| line.trim().split_once("ersion "))?
    .1;
  let mut parts = number.trim().split('.').map(|part| part.parse().ok());
  Some(Version(parts.next()??, parts.next()??, parts.next()??))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_version_is_read_from_what_mo_prints() {
    assert_eq!(
      parse_version("\nMole version 1.78.0\nmacOS: 27.3.1\n"),
      Some(Version(1, 78, 0))
    );
    assert_eq!(parse_version("something else"), None);
    assert!(Version(1, 9, 0) < Version(1, 78, 0));
  }
}
