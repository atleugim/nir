//! The installed apps, and what removing one would take with it.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Error;
use crate::command::{Cancel, Mole};
use crate::purge::from_home;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct App {
  pub name: String,
  pub path: PathBuf,
  /// As Mole writes it, such as `12.0MB`.
  pub size: String,
  /// `App` or `Homebrew` on macOS, `Registry` or `WindowsStore` on Windows.
  pub source: String,
}

/// What Mole would remove, and what it would leave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
  /// The app and what only it uses.
  pub files: Vec<PathBuf>,
  /// The person's data in the app, which goes too.
  pub data: Vec<PathBuf>,
  /// Data Mole found and keeps.
  pub kept: Vec<PathBuf>,
}

pub fn list(mole: &Mole) -> Result<Vec<App>, Error> {
  let output = mole.run(&["uninstall", "--list"])?;
  serde_json::from_str(&output).map_err(|_| Error::Unreadable("the list of apps"))
}

/// Asks what removing `app` would do. The app goes by its path: two may share a name.
pub fn plan(mole: &Mole, app: &App, home: &Path, cancel: &Cancel) -> Result<Plan, Error> {
  let path = app
    .path
    .to_str()
    .ok_or(Error::Unreadable("the app's path"))?;
  let output = mole.run_with(&["uninstall", "--dry-run", path], cancel, |_| {})?;
  if !output.contains("Dry run complete") {
    return Err(Error::Unreadable("the plan did not finish"));
  }
  let plan = parse_plan(&output, home);
  if !plan.files.contains(&app.path) {
    return Err(Error::Unreadable("the plan leaves out the app picked"));
  }
  Ok(plan)
}

/// The plan in `output`, which a preview and a real run write alike.
pub fn parse_plan(output: &str, home: &Path) -> Plan {
  enum Part {
    Files,
    Data,
    Kept,
  }
  let mut plan = Plan::default();
  let mut part = None;
  for line in output.lines().map(str::trim) {
    if line.starts_with("Files to be removed") {
      part = Some(Part::Files);
    } else if line.starts_with("Personal data to remove") {
      part = Some(Part::Data);
    } else if line.starts_with("Personal data kept") {
      part = Some(Part::Kept);
    } else if let Some((_, rest)) = line.split_once(' ') {
      let rest = rest.trim();
      let path = rest.rsplit_once(" · ").map_or(rest, |(path, _)| path);
      let Some(path) = from_home(path, home) else {
        continue;
      };
      match part {
        Some(Part::Files) => plan.files.push(path),
        Some(Part::Data) => plan.data.push(path),
        Some(Part::Kept) => plan.kept.push(path),
        None => {}
      }
    }
  }
  plan
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn apps_are_read_from_the_list() {
    let apps: Vec<App> =
      serde_json::from_str(include_str!("../fixtures/macos-1.78.0/uninstall-list.json"))
        .expect("the fixture is Mole's list");
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[1].path, Path::new("/Applications/Notes Plus.app"));
  }

  // Windows takes no path without a drive as absolute, so the fixture means nothing there.
  #[cfg(unix)]
  #[test]
  fn a_plan_keeps_personal_data_apart() {
    let plan = parse_plan(
      include_str!("../fixtures/macos-1.78.0/uninstall-plan.txt"),
      Path::new("/Users/me"),
    );
    assert_eq!(plan.files, [Path::new("/Applications/Notes Plus.app")]);
    assert_eq!(
      plan.data,
      [
        Path::new("/Users/me/Library/Containers/com.example.notes"),
        Path::new("/Users/me/Library/Application Scripts/com.example.notes"),
      ]
    );
    assert_eq!(plan.kept, [Path::new("/Users/me/Documents/Notes Plus")]);
  }
}
