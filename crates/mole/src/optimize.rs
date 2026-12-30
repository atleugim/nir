//! What `mo optimize` does, or would do, task by task.

use crate::Error;
use crate::command::{Cancel, Mole};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
  pub name: String,
  pub notes: Vec<String>,
}

/// Lists the tasks and what each would do.
pub fn preview(mole: &Mole, cancel: &Cancel) -> Result<Vec<Task>, Error> {
  let output = mole.run_with(&["optimize", "--dry-run"], cancel, |_| {})?;
  if !output.contains("Dry Run Complete") {
    return Err(Error::Unreadable("the preview did not finish"));
  }
  Ok(parse(&output))
}

/// Runs every task. It starts at once; Mole itself asks for the administrator password, in a window
/// of its own, for the tasks that need it.
pub fn run(mole: &Mole, cancel: &Cancel, on_line: impl FnMut(&str)) -> Result<String, Error> {
  mole.run_with(&["optimize"], cancel, on_line)
}

/// The tasks in `output`, of a preview or of a real run.
pub fn parse(output: &str) -> Vec<Task> {
  let mut tasks: Vec<Task> = Vec::new();
  for line in output.lines().map(str::trim) {
    if line.starts_with("=====") {
      break;
    }
    if let Some(name) = line.strip_prefix("➤ ") {
      tasks.push(Task {
        name: name.to_owned(),
        notes: Vec::new(),
      });
    } else if let (Some(task), Some((_, note))) = (tasks.last_mut(), line.split_once(' ')) {
      task.notes.push(note.trim().to_owned());
    }
  }
  tasks
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn each_task_has_its_notes() {
    let tasks = parse(include_str!("../fixtures/macos-1.78.0/optimize.txt"));
    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks[0].name, "Finder Cache Refresh");
    assert_eq!(
      tasks[0].notes,
      [
        "QuickLook thumbnails refreshed",
        "Icon services cache rebuilt"
      ]
    );
    assert_eq!(
      tasks[2].notes,
      ["Shared file lists not readable (check directory permissions and Full Disk Access)"]
    );
  }
}
