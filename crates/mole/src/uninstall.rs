//! The installed apps, and what removing one would take with it.

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

use serde::Deserialize;

use crate::Error;
use crate::command::{Cancel, Mole};
use crate::purge::from_home;
#[cfg(unix)]
use crate::terminal::{Heard, Terminal};
use crate::text::parse_size;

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
  /// What goes from the system's own folders.
  pub system: Vec<PathBuf>,
  /// Data Mole found and keeps.
  pub kept: Vec<PathBuf>,
  /// What Mole found in the system's folders and never removes.
  pub kept_system: Vec<PathBuf>,
  /// What Mole warns about, such as leftovers it could not check.
  pub warnings: Vec<String>,
  /// Whether Homebrew removes the app. It deletes it for good, and only the rest goes to the Trash.
  pub homebrew: bool,
  /// Whether the app is open. Mole closes it before removing it.
  pub open: bool,
}

impl Plan {
  /// The person's data, with whether it goes. Mole takes a choice for each.
  pub fn personal(&self) -> impl Iterator<Item = (&Path, bool)> {
    let going = self.data.iter().map(|path| (path.as_path(), true));
    going.chain(self.kept.iter().map(|path| (path.as_path(), false)))
  }

  /// This plan with the data that `goes` says removed, and the rest of it kept.
  pub fn choose(&self, goes: impl Fn(&Path) -> bool) -> Self {
    let all = || self.personal().map(|(path, _)| path.to_path_buf());
    Self {
      data: all().filter(|path| goes(path)).collect(),
      kept: all().filter(|path| !goes(path)).collect(),
      ..self.clone()
    }
  }

  /// Whether both would do the same, in any order.
  #[cfg(unix)]
  fn matches(&self, other: &Self) -> bool {
    let sorted = |plan: &Self| {
      let mut plan = plan.clone();
      plan.data.sort();
      plan.kept.sort();
      plan
    };
    sorted(self) == sorted(other)
  }
}

pub fn list(mole: &Mole) -> Result<Vec<App>, Error> {
  let output = mole.run(&["uninstall", "--list"])?;
  serde_json::from_str(&output).map_err(|_| Error::Unreadable("the list of apps"))
}

/// An app to remove.
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
  pub app: &'a App,
  /// The person's home folder, which Mole writes as `~`.
  pub home: &'a Path,
}

/// The end of the question Mole asks under a plan. Nothing is removed before its answer.
const QUESTION: &str = "Enter confirm, ESC cancel:";

/// What `sudo` asks with, to tell its question from anything else on the screen.
#[cfg(unix)]
const PASSWORD: &str = "nir-password:";

/// Asks what removing the app would do. The app goes by its path: two may share a name.
#[cfg(unix)]
pub fn plan(mole: &Mole, target: Target, cancel: &Cancel) -> Result<Plan, Error> {
  let (mut terminal, plan) = ask(mole, target, true, cancel)?;
  answer(&mut terminal, b"q")?;
  while terminal.read(SOON) != Heard::End {}
  terminal.finish()?;
  if cancel.is_cancelled() {
    return Err(Error::Failed("stopped".into()));
  }
  Ok(plan)
}

/// Removes the app and what goes with it, to the Trash unless [`Plan::homebrew`], as long as Mole's
/// plan is still `shown`, which may be [`Plan::choose`] of the one [`plan`] gave.
///
/// `password` is called when an administrator has to allow it, with whether the last one was
/// wrong; without an answer the run stops. `on_step` gets what Mole is doing. Returns what Mole
/// has to say about the result.
#[cfg(unix)]
pub fn remove(
  mole: &Mole,
  target: Target,
  shown: &Plan,
  cancel: &Cancel,
  mut password: impl FnMut(bool) -> Option<String>,
  mut on_step: impl FnMut(&str),
) -> Result<Vec<String>, Error> {
  let (mut terminal, mut plan) = ask(mole, target, false, cancel)?;
  let goes = |path: &Path| shown.data.iter().any(|data| data == path);
  if !plan.matches(shown) && plan.choose(goes).matches(shown) {
    choose(&mut terminal, plan.personal().count(), goes, target.home)?;
    plan = parse_plan(&question(&mut terminal, cancel)?, target.home)?;
  }
  if !plan.matches(shown) {
    answer(&mut terminal, b"q")?;
    while terminal.read(SOON) != Heard::End {}
    terminal.finish()?;
    return Err(Error::Changed);
  }
  let start = terminal.mark();
  answer(&mut terminal, b"\r")?;
  let mut asked_at = start;
  let mut asked = false;
  loop {
    let text = terminal.since(asked_at);
    let line = text.lines().last().unwrap_or_default().trim();
    if line == PASSWORD || line == "Password:" {
      asked_at = terminal.mark();
      match password(asked) {
        // `sudo` turns the echo off before it asks, so this never comes back as output.
        Some(password) => terminal.send(format!("{password}\n").as_bytes())?,
        None => cancel.cancel(),
      }
      asked = true;
    } else if let Some(step) = line.strip_suffix("...") {
      on_step(step.trim_start_matches(|char: char| !char.is_alphanumeric()));
    }
    if terminal.read(SOON) == Heard::End {
      break;
    }
  }
  let output = terminal.since(start);
  let ended_well = terminal.finish()?;
  if cancel.is_cancelled() {
    return Err(Error::Failed("stopped".into()));
  }
  result(&output, ended_well)
}

/// Starts removing the app and reads up to Mole's question, with the plan above it.
#[cfg(unix)]
fn ask(
  mole: &Mole,
  target: Target,
  dry_run: bool,
  cancel: &Cancel,
) -> Result<(Terminal, Plan), Error> {
  let Target { app, home } = target;
  let path = app
    .path
    .to_str()
    .filter(|_| app.path.is_absolute())
    .ok_or(Error::Unreadable("the app's path"))?;
  let mut args = vec!["uninstall"];
  args.extend(dry_run.then_some("--dry-run"));
  args.push(path);
  // Set here, so that a value in nir's own environment can't turn the Trash off.
  let env = [("SUDO_PROMPT", PASSWORD), ("MOLE_DELETE_MODE", "trash")];
  let mut terminal = Terminal::open(mole, &args, &env, cancel)?;
  let output = question(&mut terminal, cancel)?;
  let plan = parse_plan(&output, home).and_then(|plan| {
    if plan.files.contains(&app.path) {
      Ok(plan)
    } else {
      Err(Error::Unreadable("the plan leaves out the app picked"))
    }
  });
  match plan {
    Ok(plan) => Ok((terminal, plan)),
    Err(error) => {
      answer(&mut terminal, b"q")?;
      while terminal.read(SOON) != Heard::End {}
      terminal.finish()?;
      Err(error)
    }
  }
}

/// Reads up to Mole's question, and returns all that was written.
#[cfg(unix)]
fn question(terminal: &mut Terminal, cancel: &Cancel) -> Result<String, Error> {
  let start = terminal.mark();
  loop {
    let end = terminal.read(SOON) == Heard::End;
    if terminal.since(start).trim_end().ends_with(QUESTION) {
      return Ok(terminal.since(0));
    }
    if end {
      return Err(Error::Failed(if cancel.is_cancelled() {
        "stopped".into()
      } else {
        last_line(&terminal.since(0))
      }));
    }
  }
}

/// Goes through Mole's own list of the person's data, which has `count` rows, and leaves marked
/// what `goes`. Mole then asks again under a new plan, which tells whether it worked.
#[cfg(unix)]
fn choose(
  terminal: &mut Terminal,
  count: usize,
  goes: impl Fn(&Path) -> bool,
  home: &Path,
) -> Result<(), Error> {
  let start = terminal.mark();
  answer(terminal, b"d")?;
  let mut row = wait_for_row(terminal, start, home, |_| true).ok_or(LOST)?;
  for left in (0..count).rev() {
    let marked = goes(&row.path);
    if row.marked != marked {
      row = press(terminal, b" ", home, |new| {
        new.path == row.path && new.marked == marked
      })?;
    }
    if left > 0 {
      row = press(terminal, b"j", home, |new| new.path != row.path)?;
    }
  }
  // Only once: a second one could answer the question that comes next, before the plan is checked.
  let end = terminal.mark();
  terminal.send(b"\r")?;
  for _ in 0..10 {
    if terminal.mark() > end {
      return Ok(());
    }
    terminal.read(SOON);
  }
  Err(LOST)
}

#[cfg(unix)]
const LOST: Error = Error::Unreadable("its list of your data");

/// The row Mole's list is on.
#[cfg(unix)]
struct Row {
  path: PathBuf,
  marked: bool,
}

/// Presses a key in Mole's list until the row it is on is as `expected`.
#[cfg(unix)]
fn press(
  terminal: &mut Terminal,
  key: &[u8],
  home: &Path,
  expected: impl Fn(&Row) -> bool,
) -> Result<Row, Error> {
  for _ in 0..3 {
    let start = terminal.mark();
    terminal.send(key)?;
    if let Some(row) = wait_for_row(terminal, start, home, &expected) {
      return Ok(row);
    }
  }
  Err(LOST)
}

/// Waits for the row Mole's list is on, as drawn after `start`, to be as `expected`.
#[cfg(unix)]
fn wait_for_row(
  terminal: &mut Terminal,
  start: usize,
  home: &Path,
  expected: impl Fn(&Row) -> bool,
) -> Option<Row> {
  let since = std::time::Instant::now();
  while since.elapsed() < Duration::from_secs(4) {
    if terminal.read(SOON) == Heard::End {
      return None;
    }
    let text = terminal.since(start);
    // A row still being written has no end of line yet.
    let (whole, _) = text.rsplit_once('\n').unwrap_or_default();
    let row = whole.lines().rev().find_map(|line| {
      let (mark, path) = line.trim().strip_prefix("➤ ")?.split_once(' ')?;
      let marked = match mark {
        "●" => true,
        "○" => false,
        _ => return None,
      };
      let path = from_home(path.trim(), home)?;
      Some(Row { path, marked })
    });
    if let Some(row) = row.filter(&expected) {
      return Some(row);
    }
  }
  None
}

/// Answers Mole's question. Mole throws away what was typed before it reads, so a key that gets no
/// reaction is sent again.
#[cfg(unix)]
fn answer(terminal: &mut Terminal, key: &[u8]) -> Result<(), Error> {
  for _ in 0..5 {
    std::thread::sleep(Duration::from_millis(300));
    terminal.send(key)?;
    if terminal.read(Duration::from_secs(3)) != Heard::Nothing {
      return Ok(());
    }
  }
  Err(Error::Unreadable("it did not take the answer"))
}

/// How long to wait for output before looking around.
#[cfg(unix)]
const SOON: Duration = Duration::from_millis(500);

#[cfg(not(unix))]
pub fn plan(_: &Mole, _: Target, _: &Cancel) -> Result<Plan, Error> {
  Err(Error::Failed("not available on this system yet".into()))
}

#[cfg(not(unix))]
pub fn remove(
  _: &Mole,
  _: Target,
  _: &Plan,
  _: &Cancel,
  _: impl FnMut(bool) -> Option<String>,
  _: impl FnMut(&str),
) -> Result<Vec<String>, Error> {
  Err(Error::Failed("not available on this system yet".into()))
}

/// What Mole said about a finished run, or why it failed.
#[cfg_attr(not(unix), allow(dead_code))]
fn result(output: &str, ended_well: bool) -> Result<Vec<String>, Error> {
  if let Some((_, summary)) = output.rsplit_once("Uninstall incomplete") {
    return Err(Error::Failed(lines(summary).join(". ")));
  }
  match output.rsplit_once("Uninstall complete") {
    Some((before, summary)) if ended_well => {
      // What Mole left behind after all is told as it goes, not in its summary.
      let left: String = before
        .split_inclusive('\n')
        .filter(|line| line.trim_start().starts_with("◎ "))
        .collect();
      let left = lines(&left);
      let lines = lines(summary);
      if lines.iter().any(|line| line.starts_with("Removed 1 app")) {
        Ok(
          lines
            .into_iter()
            .filter(|line| !line.starts_with("Removed 1 app"))
            .chain(left)
            .collect(),
        )
      } else {
        Err(Error::Failed(lines.join(". ")))
      }
    }
    _ => Err(Error::Failed(last_line(output))),
  }
}

/// The lines that say something, without the marks before them.
#[cfg_attr(not(unix), allow(dead_code))]
fn lines(text: &str) -> Vec<String> {
  text
    .lines()
    .map(|line| line.trim_start_matches(|char: char| !char.is_alphanumeric()))
    .map(|line| line.trim_end().to_owned())
    .filter(|line| !line.is_empty())
    .collect()
}

/// The last line that says something.
#[cfg_attr(not(unix), allow(dead_code))]
fn last_line(output: &str) -> String {
  output
    .lines()
    .rev()
    .map(str::trim)
    .find(|line| line.contains(char::is_alphanumeric))
    .unwrap_or_default()
    .to_owned()
}

/// The plan in `output`, up to Mole's question. Fails on a line it doesn't know: what is not
/// understood can't be shown, and what is not shown must not be removed.
pub fn parse_plan(output: &str, home: &Path) -> Result<Plan, Error> {
  enum Part {
    Files,
    Data,
    Kept,
  }
  const UNKNOWN: Error = Error::Unreadable("a line of the plan");
  let (_, body) = output
    .rsplit_once("Files to be removed")
    .ok_or(Error::Unreadable("the plan"))?;
  let mut plan = Plan::default();
  let mut part = Part::Files;
  let mut asked = false;
  for raw in body.lines().skip(1) {
    let line = raw.trim();
    if line.is_empty() {
      continue;
    }
    if line.starts_with("Personal data to remove") {
      part = Part::Data;
      continue;
    }
    if line.starts_with("Personal data kept") {
      part = Part::Kept;
      continue;
    }
    if line.ends_with(QUESTION) {
      if !line.contains("Remove 1 app") {
        return Err(UNKNOWN);
      }
      plan.open = line.contains("[Running]");
      asked = true;
      break;
    }
    let (mark, rest) = line.split_once(' ').ok_or(UNKNOWN)?;
    let rest = rest.trim();
    let path = |text: &str| {
      let path = match text.rsplit_once(" · ") {
        Some((path, size)) if parse_size(size).is_some() => path,
        _ => text,
      };
      from_home(path.trim(), home).ok_or(UNKNOWN)
    };
    match (mark, &part) {
      // The app's name over its files. A warning has the same mark, but is indented.
      ("◎", Part::Files) if !raw.starts_with(' ') => {
        let name = rest.rsplit_once(" · ").map_or(rest, |(name, _)| name);
        plan.homebrew = name.trim_end().ends_with("[Brew]");
      }
      ("✓", Part::Files) => plan.files.push(path(rest)?),
      ("✓", Part::Data) => plan.data.push(path(rest)?),
      ("⊙", Part::Kept) => plan.kept.push(path(rest)?),
      ("◎", Part::Files) => {
        if let Some(rest) = rest.strip_prefix("System: ") {
          plan.system.push(path(rest)?);
        } else if let Some(rest) = rest.strip_prefix("Review only: ") {
          plan.kept_system.push(path(rest)?);
        } else if from_home(rest, home).is_some() {
          return Err(UNKNOWN);
        } else {
          plan.warnings.push(rest.to_owned());
        }
      }
      _ => return Err(UNKNOWN),
    }
  }
  if !asked {
    return Err(Error::Unreadable("the plan did not finish"));
  }
  Ok(plan)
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

  // Windows takes no path without a drive as absolute, so the plans mean nothing there.
  #[cfg(unix)]
  const HOME: &str = "/Users/me";
  #[cfg(unix)]
  const PLAN: &str = include_str!("../fixtures/macos-1.78.0/uninstall-plan.txt");

  #[cfg(unix)]
  #[test]
  fn a_plan_tells_what_goes_from_what_stays() {
    let plan = parse_plan(PLAN, Path::new(HOME)).expect("the fixture is Mole's plan");
    assert_eq!(plan.files, [Path::new("/Applications/Notes Plus.app")]);
    assert_eq!(
      plan.data,
      [
        Path::new("/Users/me/Library/Containers/com.example.notes"),
        Path::new("/Users/me/Library/Application Scripts/com.example.notes"),
      ]
    );
    assert_eq!(
      plan.system,
      [Path::new("/Library/LaunchDaemons/com.example.notes.plist")]
    );
    assert_eq!(plan.kept, [Path::new("/Users/me/Documents/Notes · Plus")]);
    assert_eq!(
      plan.kept_system,
      [Path::new("/Library/Application Support/Notes")]
    );
    assert_eq!(plan.warnings, ["Leftovers kept (scan timed out)"]);
    assert!(plan.open);
    assert!(!plan.homebrew);
  }

  #[cfg(unix)]
  #[test]
  fn an_app_homebrew_removes_is_told_apart() {
    let plan = PLAN.replace("◎ Notes Plus · 4.5MB", "◎ Notes Plus [Brew] · 4.5MB");
    let plan = parse_plan(&plan, Path::new(HOME)).expect("it is Mole's plan");
    assert!(plan.homebrew);
  }

  #[cfg(unix)]
  #[test]
  fn a_plan_with_anything_unknown_is_refused() {
    let home = Path::new(HOME);
    for (from, to) in [
      ("✓ /Applications", "✓ Applications"),
      ("◎ System: /Library", "◎ /Library"),
      ("Remove 1 app", "Remove 2 apps"),
      ("Enter confirm", "Enter"),
      ("\nPersonal data kept", "\nstray\nPersonal data kept"),
    ] {
      assert!(PLAN.contains(from), "{from}");
      assert!(parse_plan(&PLAN.replace(from, to), home).is_err(), "{from}");
    }
  }

  #[test]
  fn a_result_is_good_only_when_mole_says_the_app_went() {
    let done = "====\nUninstall complete\nRemoved 1 app · 5MB: Notes\n☞ Kept 1 path\n====\n";
    assert_eq!(result(done, true), Ok(vec!["Kept 1 path".to_owned()]));
    assert!(result(done, false).is_err());
    let left = format!("✓ Notes\n  ◎ Kept (app may be active): ~/Library/Caches/notes\n{done}");
    assert_eq!(
      result(&left, true),
      Ok(vec![
        "Kept 1 path".to_owned(),
        "Kept (app may be active): ~/Library/Caches/notes".to_owned(),
      ])
    );
    assert!(
      result(
        "Uninstall complete\nNo applications were uninstalled.\n",
        true
      )
      .is_err()
    );
    assert_eq!(
      result(
        "Uninstall incomplete\n☰ Failed: Notes is still running\n===\n",
        false
      ),
      Err(Error::Failed("Failed: Notes is still running".into()))
    );
    assert_eq!(
      result("✗ Admin access denied\n\n", false),
      Err(Error::Failed("✗ Admin access denied".into()))
    );
  }

  /// A stand-in for `mo` that shows a plan, waits for a key and asks for a password.
  #[cfg(unix)]
  mod with_a_terminal {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Fake {
      dir: PathBuf,
      mole: Mole,
      app: App,
    }

    impl Fake {
      fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nir-uninstall-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder for the test");
        let program = dir.join("mo");
        let script = r#"#!/bin/bash
dir="$(dirname "$0")"
echo "$MOLE_DELETE_MODE $*" >> "$dir/calls"
[ -t 0 ] || exit 9
printf '\n\033[1mFiles to be removed:\033[0m\n◎ Fake · 1KB\n  ✓ /Applications/Fake.app · 1KB\n'
[ -f "$dir/extra" ] && printf '  ✓ /Applications/Extra\n'
names=(one two three); on=(1 0 1); at=0
row() {
  local arrow=' ' box='○'
  [ "$1" = "$at" ] && arrow='➤'; [ "${on[$1]}" = 1 ] && box='●'
  printf '\r\033[2K\033[36m%s %s ~/%s\033[0m\n' "$arrow" "$box" "${names[$1]}"
}
while :; do
  printf '\nPersonal data to remove, press D to choose:\n'
  for i in 0 1 2; do [ "${on[$i]}" = 1 ] && printf '  ✓ ~/%s · 4KB\n' "${names[$i]}"; done
  printf '\nPersonal data kept:\n'
  for i in 0 1 2; do [ "${on[$i]}" = 0 ] && printf '  ⊙ ~/%s\n' "${names[$i]}"; done
  printf '\n➤ Remove 1 app, 1KB  \033[32mEnter\033[0m confirm, ESC cancel: '
  IFS= read -r -s -n1 key || exit 3
  [ "$key" = d ] || break
  for i in 0 1 2; do row $i; done
  while IFS= read -r -s -n1 key; do
    case "$key" in
      j) [ $at -lt 2 ] && { at=$((at + 1)); row $((at - 1)); row $at; } ;;
      ' ') [ -f "$dir/stuck" ] || on[$at]=$((1 - on[$at])); row $at ;;
      '') break ;;
    esac
  done
  printf '\033[2J\nFiles to be removed:\n◎ Fake · 1KB\n  ✓ /Applications/Fake.app · 1KB\n'
done
echo
[ -z "$key" ] || exit 0
[ "$1" = uninstall ] && [ "$2" = --dry-run ] && exit 4
tries=0
while :; do
  stty -echo; printf '%s' "$SUDO_PROMPT"; IFS= read -r given; stty echo; echo
  [ "$given" = right ] && break
  tries=$((tries + 1)); [ $tries -lt 3 ] || { echo "Admin access denied"; exit 1; }
  echo "Sorry, try again."
done
printf '⠖ Uninstalling Fake...\r'
echo "${on[*]}" > "$dir/removed"
( sleep 1; touch "$dir/tidied" ) > /dev/null 2>&1 < /dev/null &
disown
printf '\n====\nUninstall complete\nRemoved 1 app · 1KB: Fake\n====\n'
"#;
        std::fs::write(&program, script).expect("the stand-in is written");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
          .expect("the stand-in can run");
        Self {
          mole: Mole::new(program),
          app: App {
            name: "Fake".into(),
            path: "/Applications/Fake.app".into(),
            size: "1KB".into(),
            source: "App".into(),
          },
          dir,
        }
      }

      fn target(&self) -> Target<'_> {
        Target {
          app: &self.app,
          home: Path::new(HOME),
        }
      }

      fn plan(&self) -> Plan {
        plan(&self.mole, self.target(), &Cancel::default()).expect("a plan")
      }

      fn remove(
        &self,
        shown: &Plan,
        password: impl FnMut(bool) -> Option<String>,
      ) -> Result<Vec<String>, Error> {
        remove(
          &self.mole,
          self.target(),
          shown,
          &Cancel::default(),
          password,
          |step| assert_eq!(step, "Uninstalling Fake"),
        )
      }

      fn removed(&self) -> bool {
        self.dir.join("removed").exists()
      }
    }

    impl Drop for Fake {
      fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
      }
    }

    #[test]
    fn a_plan_removes_nothing() {
      let fake = Fake::new("plan");
      assert_eq!(fake.plan().files, [Path::new("/Applications/Fake.app")]);
      assert!(!fake.removed());
    }

    #[test]
    fn a_plan_still_the_same_is_carried_out() {
      let fake = Fake::new("same");
      let mut asked = Vec::new();
      let result = fake.remove(&fake.plan(), |again| {
        asked.push(again);
        Some(if again { "right" } else { "wrong" }.into())
      });
      assert_eq!(result, Ok(Vec::new()));
      assert_eq!(asked, [false, true]);
      assert!(fake.removed());
      let calls = std::fs::read_to_string(fake.dir.join("calls")).expect("the calls");
      assert_eq!(
        calls,
        "trash uninstall --dry-run /Applications/Fake.app\n\
         trash uninstall /Applications/Fake.app\n"
      );
    }

    #[test]
    fn only_the_data_chosen_goes() {
      let fake = Fake::new("chosen");
      let plan = fake.plan();
      let home = Path::new(HOME);
      assert_eq!(plan.data, [home.join("one"), home.join("three")]);
      let shown = plan.choose(|path| !path.ends_with("one"));
      let result = fake.remove(&shown, |_| Some("right".into()));
      assert_eq!(result, Ok(Vec::new()));
      let marks = std::fs::read_to_string(fake.dir.join("removed")).expect("it was removed");
      assert_eq!(marks, "0 1 1\n");
    }

    #[test]
    fn a_choice_mole_does_not_take_removes_nothing() {
      let fake = Fake::new("stuck");
      std::fs::write(fake.dir.join("stuck"), "").expect("the list stops working");
      let shown = fake.plan().choose(|_| false);
      let result = fake.remove(&shown, |_| panic!("it went on"));
      assert_eq!(result, Err(LOST));
      assert!(!fake.removed());
      // Nor is it left at a question.
      let running = std::process::Command::new("/usr/bin/pgrep")
        .arg("-f")
        .arg(fake.mole.program())
        .status()
        .expect("pgrep runs");
      assert!(!running.success());
    }

    #[test]
    fn what_mole_leaves_running_gets_to_finish() {
      let fake = Fake::new("background");
      let result = fake.remove(&fake.plan(), |_| Some("right".into()));
      assert_eq!(result, Ok(Vec::new()));
      let tidied = fake.dir.join("tidied");
      assert!(!tidied.exists(), "it was not left running");
      let start = std::time::Instant::now();
      while !tidied.exists() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
      }
      assert!(tidied.exists(), "it was cut short");
    }

    #[test]
    fn a_plan_that_changed_removes_nothing() {
      let fake = Fake::new("changed");
      let shown = fake.plan();
      std::fs::write(fake.dir.join("extra"), "").expect("the plan changes");
      let result = fake.remove(&shown, |_| panic!("it went on"));
      assert_eq!(result, Err(Error::Changed));
      assert!(!fake.removed());
    }

    #[test]
    fn no_password_removes_nothing() {
      let fake = Fake::new("no-password");
      let result = fake.remove(&fake.plan(), |_| None);
      assert_eq!(result, Err(Error::Failed("stopped".into())));
      assert!(!fake.removed());
    }

    #[test]
    fn a_wrong_password_removes_nothing() {
      let fake = Fake::new("wrong-password");
      let result = fake.remove(&fake.plan(), |_| Some("wrong".into()));
      assert_eq!(result, Err(Error::Failed("Admin access denied".into())));
      assert!(!fake.removed());
    }
  }
}
