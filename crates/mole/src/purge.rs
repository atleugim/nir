//! The project artifacts `mo purge --dry-run` finds. Mole can only remove all of them without a
//! terminal, so nir lists them with Mole and moves the ones picked to the Trash itself.

use std::path::{Path, PathBuf};

use crate::Error;
use crate::command::{Cancel, Mole};
use crate::text::parse_size;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
  pub path: PathBuf,
  pub size: Option<u64>,
}

pub fn preview(mole: &Mole, home: &Path, cancel: &Cancel) -> Result<Vec<Artifact>, Error> {
  let output = mole.run_with(&["purge", "--dry-run"], cancel, |_| {})?;
  parse(&output, home)
}

fn parse(output: &str, home: &Path) -> Result<Vec<Artifact>, Error> {
  let nothing_found = output.contains("No old project artifacts to clean");
  if !output.contains("Dry run complete") && !nothing_found {
    return Err(Error::Unreadable("the search did not finish"));
  }
  Ok(
    output
      .lines()
      .filter_map(|line| line.split_once("[DRY RUN] "))
      .filter_map(|(_, item)| {
        // From the right: a folder's name may hold a comma.
        let (path, size) = item.trim().rsplit_once(", ")?;
        Some(Artifact {
          path: from_home(path, home)?,
          size: parse_size(size),
        })
      })
      .collect(),
  )
}

/// The full path of one Mole wrote with `~`. `None` for a relative one, which names no known place.
pub(crate) fn from_home(path: &str, home: &Path) -> Option<PathBuf> {
  match path.strip_prefix("~/") {
    Some(rest) => Some(home.join(rest)),
    None => Path::new(path).is_absolute().then(|| path.into()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn artifacts_get_full_paths() {
    let found = parse(
      include_str!("../fixtures/macos-1.78.0/purge.txt"),
      Path::new("/Users/me"),
    )
    .expect("the fixture is a finished preview");
    assert_eq!(found.len(), 3);
    assert_eq!(
      found[0].path,
      Path::new("/Users/me/Developer/shop/ios/Pods")
    );
    assert_eq!(found[0].size, Some(580_900_000));
    assert_eq!(found[2].path, Path::new("/Users/me/Developer/a, b/dist"));
  }

  #[test]
  fn an_unfinished_search_is_refused() {
    let output = "✓ [DRY RUN] ~/Developer/shop/dist, 1KB\n";
    assert!(parse(output, Path::new("/Users/me")).is_err());
  }

  #[test]
  fn relative_paths_are_dropped() {
    assert_eq!(from_home("dist", Path::new("/Users/me")), None);
  }
}
