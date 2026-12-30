//! What `mo clean --dry-run` says it would remove.

use std::path::{Path, PathBuf};

use crate::Error;
use crate::command::{Cancel, Mole};
use crate::text::parse_size;

/// What a cleanup would do. `mo clean` has no way to pick parts: it is all of it or none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
  /// The parts with something in them, in Mole's order.
  pub sections: Vec<Section>,
  /// Mole's own total, such as `643.5MB · 125 items`.
  pub total: Option<String>,
  /// The paths Mole listed. Not everything has one: what a tool cleans itself is only in
  /// `sections`.
  pub paths: Vec<PathEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
  pub name: String,
  pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
  pub kind: ItemKind,
  pub name: String,
  pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
  /// A real run removes it.
  Removed,
  /// Mole points it out and leaves it alone.
  Review,
  /// Something Mole says about the section, such as why it skipped a part.
  Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathEntry {
  pub section: String,
  pub path: PathBuf,
  /// `None` when Mole could not measure it.
  pub size: Option<u64>,
  /// Its size is already part of another entry's.
  pub nested: bool,
}

impl Preview {
  /// Whether a real run would remove anything.
  pub fn has_work(&self) -> bool {
    self
      .sections
      .iter()
      .flat_map(|section| &section.items)
      .any(|item| item.kind == ItemKind::Removed)
  }
}

/// Runs the preview. Takes a while: keep it off the render path.
pub fn preview(mole: &Mole, home: &Path, cancel: &Cancel) -> Result<Preview, Error> {
  let output = mole.run_with(&["clean", "--dry-run"], cancel, |_| {})?;
  let list = std::fs::read_to_string(list_path(home)).map_err(|e| Error::Io(e.to_string()))?;
  parse(&output, &list)
}

/// Removes everything a preview listed, permanently. It starts at once and asks nothing: call it
/// only after the person has seen a [`Preview`] and agreed.
pub fn run(mole: &Mole, cancel: &Cancel, on_line: impl FnMut(&str)) -> Result<String, Error> {
  mole.run_with(&["clean"], cancel, on_line)
}

fn list_path(home: &Path) -> PathBuf {
  home.join(".config").join("mole").join("clean-list.txt")
}

fn parse(output: &str, list: &str) -> Result<Preview, Error> {
  if !output.contains("Dry run complete") {
    return Err(Error::Unreadable("the preview did not finish"));
  }
  let mut sections: Vec<Section> = Vec::new();
  let mut total = None;
  for line in output.lines() {
    let line = line.trim();
    if line.starts_with("=====") {
      // The summary starts here, after every section.
      sections.push(Section {
        name: String::new(),
        items: Vec::new(),
      });
    } else if let Some(name) = line.strip_prefix("➤ ") {
      sections.push(Section {
        name: name.to_owned(),
        items: Vec::new(),
      });
    } else if let Some(rest) = line.strip_prefix("Potential space: ") {
      total = Some(rest.to_owned());
    } else if let Some(section) = sections.last_mut() {
      section.items.extend(parse_item(line));
    }
  }
  sections.retain(|section| !section.items.is_empty() && !section.name.is_empty());
  Ok(Preview {
    sections,
    total,
    paths: parse_list(list),
  })
}

fn parse_item(line: &str) -> Option<Item> {
  let (glyph, rest) = line.split_once(' ')?;
  let kind = match glyph {
    "○" => ItemKind::Removed,
    "⊙" => ItemKind::Review,
    "◎" => ItemKind::Note,
    _ => return None,
  };
  // "dry" only repeats that this is a preview.
  let rest = rest.trim().trim_end_matches(" dry");
  let (name, detail) = rest.split_once(" · ").unwrap_or((rest, ""));
  Some(Item {
    kind,
    name: name.to_owned(),
    detail: detail.to_owned(),
  })
}

fn parse_list(list: &str) -> Vec<PathEntry> {
  let mut section = "";
  let mut entries = Vec::new();
  for line in list.lines() {
    if let Some(name) = line
      .strip_prefix("=== ")
      .and_then(|rest| rest.strip_suffix(" ==="))
    {
      section = name;
      continue;
    }
    if line.starts_with('#') {
      continue;
    }
    // From the right: a path may hold the separator itself.
    let Some((path, note)) = line.rsplit_once("  # ") else {
      continue;
    };
    entries.push(PathEntry {
      section: section.to_owned(),
      path: path.into(),
      size: note.split(", ").next().and_then(parse_size),
      nested: note.contains("counted under "),
    });
  }
  entries
}

#[cfg(test)]
mod tests {
  use super::*;

  const OUTPUT: &str = include_str!("../fixtures/macos-1.78.0/clean.txt");
  const LIST: &str = include_str!("../fixtures/macos-1.78.0/clean-list.txt");

  #[test]
  fn a_preview_keeps_what_would_go_apart_from_what_stays() {
    let preview = parse(OUTPUT, LIST).expect("the fixture is a finished preview");
    let names: Vec<&str> = preview.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
      names,
      [
        "User essentials",
        "Developer tools",
        "Large files",
        "Project artifacts"
      ]
    );
    let tools = &preview.sections[1].items;
    assert_eq!(tools[0].name, "npm cache");
    assert_eq!(tools[0].kind, ItemKind::Removed);
    assert_eq!(tools[1].kind, ItemKind::Review);
    assert_eq!(preview.sections[0].items[0].detail, "10 items, 54.7MB");
    assert_eq!(preview.total.as_deref(), Some("643.5MB · 125 items"));
    assert!(preview.has_work());
  }

  #[test]
  fn paths_keep_their_size_and_section() {
    let paths = parse_list(LIST);
    assert_eq!(paths.len(), 4);
    assert_eq!(
      paths[0].path,
      Path::new("/Users/me/Library/Caches/GeoServices")
    );
    assert_eq!(paths[0].size, Some(53_800_000));
    assert_eq!(paths[0].section, "User essentials");
    assert!(!paths[0].nested);
    assert!(paths[1].nested);
    assert_eq!(
      paths[2].path,
      Path::new("/Users/me/Library/Logs/Odd  # name")
    );
    assert_eq!(paths[3].size, None);
  }

  #[test]
  fn a_preview_cut_short_is_refused() {
    let cut = OUTPUT
      .split("Dry run complete")
      .next()
      .expect("a first part");
    assert!(matches!(parse(cut, LIST), Err(Error::Unreadable(_))));
  }
}
