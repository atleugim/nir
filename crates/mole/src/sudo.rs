//! Standing in for `sudo` while Mole removes an app. Mole finds this one first, and all it asks for
//! goes through nir, which only allows what moving that app to the Trash takes.

use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rustix::fs::{Access as Right, access};
use rustix::process::{getgid, getuid};

use crate::Error;
use crate::command::io as failed;
use crate::uninstall::Administrator;

/// Where Mole keeps an app between its folder and the Trash, out of reach of other programs.
const STAGES: &str = "/Library/MoleTrashStaging";

/// Sends its arguments to nir, and ends as it is told. The first line of the answer is the code.
const SCRIPT: &str = r#"#!/bin/sh
dir=${0%/*}
reply=$(printf '%s\0' "$#" "$@" | /usr/bin/nc -U "$dir/socket") || exit 1
[ -n "$reply" ] || exit 1
code=${reply%%
*}
case "$reply" in *"
"*) printf '%s\n' "${reply#*
}" ;; esac
exit "$code"
"#;

/// What may be done as the administrator for one app.
struct Rules<'a> {
  app: &'a str,
  /// The person's user and group, as `chown` takes them.
  owner: String,
  /// The stage made for the app, once there is one.
  stage: Option<String>,
  /// Whether the stage was given to the person. From then on, what is in it can't be trusted.
  given: bool,
  /// Whether the app was moved to the stage.
  moved: bool,
}

impl Rules<'_> {
  /// The command to run for what Mole asked, or `None` for anything it has no reason to ask.
  fn check<'c>(&self, command: &[&'c str]) -> Option<Vec<&'c str>> {
    let stage = self.stage.as_deref();
    let item = stage.map(|stage| format!("{stage}/item"));
    let item = item.as_deref();
    let is_stage = |path: &str| Some(path) == stage;
    let is_item = |path: &str| Some(path) == item;
    let allowed = match command {
      ["/bin/mkdir", "-p", path]
      | ["/usr/sbin/chown", "0:0", path]
      | ["/bin/chmod", "-N", path]
      | ["/bin/chmod", "711", path] => *path == STAGES,
      ["/usr/bin/mktemp", "-d", path] => {
        stage.is_none() && path.strip_prefix(STAGES) == Some("/item.XXXXXX")
      }
      ["/bin/mv", from, to] => *from == self.app && is_item(to) && !self.given,
      ["/bin/rm", "-rf", path] | ["/bin/chmod", "700", path] => is_stage(path) && !self.given,
      ["/usr/sbin/chown", "-Rhx", owner, path] => {
        *owner == self.owner && is_item(path) && !self.given
      }
      ["/usr/sbin/chown", owner, path] => *owner == self.owner && is_stage(path) && !self.given,
      ["/bin/rmdir", path] => is_stage(path),
      ["du", "-skP", path] | ["rm", path] => *path == self.app,
      _ => false,
    };
    allowed.then(|| {
      let mut command = command.to_vec();
      match command[0] {
        "du" => command[0] = "/usr/bin/du",
        "rm" => command[0] = "/bin/rm",
        _ => {}
      }
      command
    })
  }

  /// Takes note of what a command that went well changed.
  fn done(&mut self, command: &[&str], line: &str) {
    match command {
      ["/usr/bin/mktemp", ..] => {
        let name = line
          .strip_prefix(STAGES)
          .and_then(|rest| rest.strip_prefix("/item."));
        if name.is_some_and(|name| !name.is_empty() && name.chars().all(char::is_alphanumeric)) {
          self.stage = Some(line.to_owned());
        }
      }
      ["/bin/mv", ..] => self.moved = true,
      ["/usr/sbin/chown", owner, _] if *owner == self.owner => self.given = true,
      ["/bin/rm", "-rf", _] | ["/bin/rmdir", _] => {
        self.stage = None;
        self.given = false;
        self.moved = false;
      }
      _ => {}
    }
  }

  /// Where the app is, if it was moved to the stage and never left it.
  fn stranded(&self, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let item = Path::new(self.stage.as_ref().filter(|_| self.moved)?).join("item");
    exists(&item).then_some(item)
  }
}

/// Whether only the administrator can change what `path` leads to: the system owns all the folders
/// over it, and the person can't write in them. Otherwise another program could put something else
/// there between a check and the command. Mole has the same rule.
fn is_protected(path: &Path) -> bool {
  path.is_absolute()
    && path.ancestors().skip(1).all(|folder| {
      let system = folder
        .symlink_metadata()
        .is_ok_and(|about| about.is_dir() && about.uid() == 0 && about.mode() & 0o022 == 0);
      system && access(folder, Right::WRITE_OK).is_err()
    })
}

/// How the person answered during a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
  NotAsked,
  Allowed,
  Denied,
}

/// Answers for one run of Mole.
struct Answers<'a> {
  rules: Rules<'a>,
  /// Mole always asks before Homebrew removes an app, even when nothing needs it. It is told yes,
  /// and gets nothing for it.
  homebrew: bool,
  access: Access,
}

impl Answers<'_> {
  fn answer(&mut self, args: &[&str], administrator: &mut dyn Administrator) -> (i32, String) {
    let yes = |yes: bool| (i32::from(!yes), String::new());
    // The person may have allowed it for an earlier app. One that is not protected gets nothing.
    let protected = || is_protected(Path::new(self.rules.app));
    match args {
      ["-k"] => yes(true),
      ["-n", "true"] | ["-n", "-v"] => yes(self.homebrew || self.access == Access::Allowed),
      ["-v"] => {
        if !self.homebrew && !protected() {
          return yes(false);
        }
        if !self.homebrew && self.access == Access::NotAsked {
          self.access = if administrator.allow() {
            Access::Allowed
          } else {
            Access::Denied
          };
        }
        yes(self.homebrew || self.access == Access::Allowed)
      }
      ["-n", command @ ..] if self.access == Access::Allowed && protected() => {
        let Some(command) = self.rules.check(command) else {
          return yes(false);
        };
        match administrator.run(&command) {
          Ok((code, line)) => {
            if code == 0 {
              self.rules.done(&command, &line);
            }
            (code, line)
          }
          Err(_) => yes(false),
        }
      }
      _ => yes(false),
    }
  }
}

/// What is known after a run of Mole.
pub(crate) struct Left {
  pub(crate) access: Access,
  /// Where the app is, if it left its folder but not the stage.
  pub(crate) stranded: Option<PathBuf>,
}

/// The folder with the stand-in, to go first in the PATH of Mole.
pub(crate) struct Sudo {
  dir: PathBuf,
  listener: UnixListener,
  over: AtomicBool,
}

impl Sudo {
  pub(crate) fn new() -> Result<Self, Error> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("nir-sudo-{}-{count}", std::process::id()));
    // Left by an earlier nir that had the same id.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new()
      .mode(0o700)
      .create(&dir)
      .map_err(failed)?;
    let make = || {
      let program = dir.join("sudo");
      std::fs::write(&program, SCRIPT)?;
      std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))?;
      UnixListener::bind(dir.join("socket"))
    };
    match make() {
      Ok(listener) => Ok(Self {
        dir,
        listener,
        over: AtomicBool::new(false),
      }),
      Err(error) => {
        let _ = std::fs::remove_dir_all(&dir);
        Err(failed(error))
      }
    }
  }

  pub(crate) fn dir(&self) -> &Path {
    &self.dir
  }

  /// Answers what Mole asks for while `run` goes on, and tells how it was left.
  pub(crate) fn during<T>(
    &self,
    app: &str,
    homebrew: bool,
    administrator: &mut dyn Administrator,
    run: impl FnOnce() -> T,
  ) -> Result<(T, Left), Error> {
    let mut answers = Answers {
      rules: Rules {
        app,
        owner: owner(),
        stage: None,
        given: false,
        moved: false,
      },
      homebrew,
      access: Access::NotAsked,
    };
    Ok(std::thread::scope(|scope| {
      let answers = scope.spawn(move || {
        for stream in self.listener.incoming() {
          if self.over.load(Ordering::SeqCst) {
            break;
          }
          // One that can't be read gets no answer, which counts as a no.
          if let Ok(stream) = stream {
            let _ = serve(stream, &mut answers, administrator);
          }
        }
        Left {
          access: answers.access,
          // One that can't be looked at is still there: the stage is closed to the person at first.
          stranded: answers.rules.stranded(|item| {
            let gone = |error: io::Error| error.kind() == io::ErrorKind::NotFound;
            !item.symlink_metadata().is_err_and(gone)
          }),
        }
      });
      // Also when `run` panics, or the thread would never end.
      let over = Over(self);
      let result = run();
      drop(over);
      (result, answers.join().expect("answering does not panic"))
    }))
  }
}

struct Over<'a>(&'a Sudo);

impl Drop for Over<'_> {
  fn drop(&mut self) {
    self.0.over.store(true, Ordering::SeqCst);
    // Wakes the thread up to see it.
    let _ = UnixStream::connect(self.0.dir.join("socket"));
  }
}

impl Drop for Sudo {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.dir);
  }
}

/// Reads one request, as the count of arguments and then each of them, all ended by a zero.
fn serve(
  mut stream: UnixStream,
  answers: &mut Answers,
  administrator: &mut dyn Administrator,
) -> io::Result<()> {
  const LONGEST: usize = 64 * 1024;
  stream.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
  let mut bytes = Vec::new();
  let mut buffer = [0; 4096];
  let args = loop {
    let count = stream.read(&mut buffer)?;
    bytes.extend(&buffer[..count]);
    if count == 0 || bytes.len() > LONGEST {
      return Err(io::ErrorKind::InvalidData.into());
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut parts: Vec<String> = text.split('\0').map(str::to_owned).collect();
    // What comes after the last zero is not whole yet.
    parts.pop();
    if let Some(count) = parts.first().and_then(|count| count.parse::<usize>().ok())
      && parts.len() > count
    {
      break parts[1..=count].to_vec();
    }
  };
  let args: Vec<&str> = args.iter().map(String::as_str).collect();
  let (code, line) = answers.answer(&args, administrator);
  let line = if line.is_empty() {
    line
  } else {
    format!("{line}\n")
  };
  stream.write_all(format!("{code}\n{line}").as_bytes())
}

/// The person's user and group.
fn owner() -> String {
  format!("{}:{}", getuid().as_raw(), getgid().as_raw())
}

#[cfg(test)]
mod tests {
  use super::*;

  const APP: &str = "/Library/Some App.app";

  #[derive(Default)]
  struct Fake {
    refuse: bool,
    asked: usize,
    ran: Vec<String>,
  }

  impl Administrator for Fake {
    fn allow(&mut self) -> bool {
      self.asked += 1;
      !self.refuse
    }

    fn run(&mut self, command: &[&str]) -> io::Result<(i32, String)> {
      self.ran.push(command.join(" "));
      let made = command[0].ends_with("mktemp");
      let line = if made {
        "/Library/MoleTrashStaging/item.aB3"
      } else {
        ""
      };
      Ok((0, line.into()))
    }
  }

  fn answers(homebrew: bool) -> Answers<'static> {
    Answers {
      rules: Rules {
        app: APP,
        owner: "501:20".into(),
        stage: None,
        given: false,
        moved: false,
      },
      homebrew,
      access: Access::NotAsked,
    }
  }

  #[test]
  fn moving_the_app_to_the_trash_is_allowed_after_one_question() {
    let (mut answers, mut fake) = (answers(false), Fake::default());
    let stage = "/Library/MoleTrashStaging/item.aB3";
    let item = &format!("{stage}/item");
    assert_eq!(answers.answer(&["-n", "true"], &mut fake).0, 1);
    for args in [
      &["-k"][..],
      &["-v"],
      &["-v"],
      &["-n", "true"],
      &["-n", "du", "-skP", APP],
      &["-n", "/bin/mkdir", "-p", STAGES],
      &["-n", "/usr/sbin/chown", "0:0", STAGES],
      &["-n", "/bin/chmod", "-N", STAGES],
      &["-n", "/bin/chmod", "711", STAGES],
      &[
        "-n",
        "/usr/bin/mktemp",
        "-d",
        "/Library/MoleTrashStaging/item.XXXXXX",
      ],
      &["-n", "/bin/mv", APP, item],
      &["-n", "/bin/chmod", "700", stage],
      &["-n", "/usr/sbin/chown", "-Rhx", "501:20", item],
      &["-n", "/usr/sbin/chown", "501:20", stage],
      &["-n", "/bin/rmdir", stage],
    ] {
      assert_eq!(answers.answer(args, &mut fake).0, 0, "{args:?}");
    }
    assert_eq!(fake.asked, 1);
    assert_eq!(fake.ran.len(), 11);
  }

  #[test]
  fn anything_else_is_refused() {
    let (mut answers, mut fake) = (answers(false), Fake::default());
    let stage = "/Library/MoleTrashStaging/item.aB3";
    let item = &format!("{stage}/item");
    // Nothing runs before the person allows it.
    assert_eq!(answers.answer(&["-n", "du", "-skP", APP], &mut fake).0, 1);
    answers.answer(&["-v"], &mut fake);
    // Nor in a stage that is not there yet.
    assert_eq!(
      answers
        .answer(&["-n", "/bin/rm", "-rf", stage], &mut fake)
        .0,
      1
    );
    assert!(fake.ran.is_empty());
    let make = [
      "-n",
      "/usr/bin/mktemp",
      "-d",
      "/Library/MoleTrashStaging/item.XXXXXX",
    ];
    assert_eq!(answers.answer(&make, &mut fake).0, 0);
    for args in [
      &["-n", "/bin/sh", "-c", "id"][..],
      &["-n", "/bin/rm", "-rf", "/"],
      &["-n", "/bin/rm", "-rf", APP],
      &[
        "-n",
        "/bin/rm",
        "-rf",
        "/Library/MoleTrashStaging/item.aB3/..",
      ],
      &["-n", "/bin/mv", "/Library/Other.app", item],
      &["-n", "/bin/mv", APP, "/tmp/item"],
      &["-n", "/usr/sbin/chown", "0:0", APP],
      &["-n", "/usr/sbin/chown", "502:20", stage],
      &["-n", "pkill", "-9", "-x", "Finder"],
      &["pkill", "-9", "-x", "Finder"],
      &["launchctl", "unload", "/Library/LaunchDaemons/other.plist"],
      &["-S", "-p", "", "-v"],
      &[],
    ] {
      assert_eq!(answers.answer(args, &mut fake).0, 1, "{args:?}");
    }
    // Once the stage is the person's, another program could have changed what is in it.
    assert_eq!(
      answers
        .answer(&["-n", "/usr/sbin/chown", "501:20", stage], &mut fake)
        .0,
      0
    );
    assert_eq!(
      answers
        .answer(&["-n", "/bin/rm", "-rf", stage], &mut fake)
        .0,
      1
    );
    assert_eq!(fake.ran.len(), 2);
  }

  #[test]
  fn an_app_another_program_could_swap_gets_nothing() {
    // Allowed for an app before it.
    let mut answers = answers(false);
    answers.access = Access::Allowed;
    let mut fake = Fake::default();
    let home = std::env::temp_dir().join("Some App.app");
    for app in ["/Applications/Some App.app", home.to_str().expect("text")] {
      answers.rules.app = app;
      for args in [&["-v"][..], &["-n", "du", "-skP", app], &["-n", "rm", app]] {
        assert_eq!(answers.answer(args, &mut fake).0, 1, "{args:?}");
      }
    }
    assert_eq!((fake.asked, fake.ran.len()), (0, 0));
  }

  #[test]
  fn an_app_left_in_the_stage_is_told() {
    let mut rules = answers(false).rules;
    let stage = "/Library/MoleTrashStaging/item.aB3";
    let item = format!("{stage}/item");
    rules.done(&["/usr/bin/mktemp"], stage);
    assert_eq!(rules.stranded(|_| true), None);
    rules.done(&["/bin/mv", APP, &item], "");
    assert_eq!(rules.stranded(|_| true), Some(item.into()));
    assert_eq!(rules.stranded(|_| false), None);
    rules.done(&["/bin/rmdir", stage], "");
    assert_eq!(rules.stranded(|_| true), None);
  }

  #[test]
  fn a_no_is_not_asked_again() {
    let mut fake = Fake {
      refuse: true,
      ..Fake::default()
    };
    let mut answers = answers(false);
    for _ in 0..3 {
      assert_eq!(answers.answer(&["-v"], &mut fake).0, 1);
    }
    assert_eq!(fake.asked, 1);
    assert_eq!(answers.access, Access::Denied);
  }

  #[test]
  fn homebrew_goes_on_without_a_question_and_without_powers() {
    let (mut answers, mut fake) = (answers(true), Fake::default());
    assert_eq!(answers.answer(&["-n", "true"], &mut fake).0, 0);
    assert_eq!(answers.answer(&["-v"], &mut fake).0, 0);
    assert_eq!(answers.answer(&["-n", "du", "-skP", APP], &mut fake).0, 1);
    assert_eq!((fake.asked, fake.ran.len()), (0, 0));
  }
}
