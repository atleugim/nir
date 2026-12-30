//! Running `mo` without a terminal, with its output line by line and a way to stop it.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::Error;
use crate::text::plain;

/// The `mo` on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mole {
  program: PathBuf,
}

/// Stops a run from another thread.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
  cancelled: bool,
  pid: Option<u32>,
}

impl Cancel {
  /// Asks the running `mo` to stop, or keeps one that has not started from starting. Mole handles
  /// the signal itself and leaves nothing half done.
  pub fn cancel(&self) {
    let mut state = self.0.lock().unwrap();
    state.cancelled = true;
    if let Some(pid) = state.pid {
      terminate(pid);
    }
  }

  pub fn is_cancelled(&self) -> bool {
    self.0.lock().unwrap().cancelled
  }

  /// Starts `command` unless already cancelled. Both happen under the lock, so a cancel can't fall
  /// between them.
  fn start(&self, command: &mut Command) -> Result<Child, Error> {
    self.start_with(|| {
      let child = command.spawn().map_err(io)?;
      let pid = child.id();
      Ok((child, Some(pid)))
    })
  }

  /// [`Cancel::start`] for a program started some other way. `spawn` gives it with its id.
  pub(crate) fn start_with<T>(
    &self,
    spawn: impl FnOnce() -> Result<(T, Option<u32>), Error>,
  ) -> Result<T, Error> {
    let mut state = self.0.lock().unwrap();
    if state.cancelled {
      return Err(Error::Failed("stopped".into()));
    }
    let (child, pid) = spawn()?;
    state.pid = pid;
    Ok(child)
  }

  /// Stops a program given up on, if it still runs, without counting it as cancelled. Returns
  /// whether there was one, which is then forgotten and has to be reaped.
  #[cfg(unix)]
  pub(crate) fn give_up(&self) -> bool {
    let pid = self.0.lock().unwrap().pid.take();
    if let Some(pid) = pid {
      terminate(pid);
    }
    pid.is_some()
  }

  /// Forgets a process about to be reaped, whose id the system may give to another one.
  pub(crate) fn finished(&self) {
    self.0.lock().unwrap().pid = None;
  }
}

impl Mole {
  pub fn new(program: PathBuf) -> Self {
    Self { program }
  }

  pub fn program(&self) -> &Path {
    &self.program
  }

  /// Runs `mo` to its end and returns what it printed.
  pub fn run(&self, args: &[&str]) -> Result<String, Error> {
    self.run_with(args, &Cancel::default(), |_| {})
  }

  /// Runs `mo` to its end, giving `on_line` each line as it comes, without escapes.
  pub fn run_with(
    &self,
    args: &[&str],
    cancel: &Cancel,
    mut on_line: impl FnMut(&str),
  ) -> Result<String, Error> {
    let mut command = Command::new(&self.program);
    command
      .args(args)
      .env("PATH", search_path(&self.program))
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped());
    own_group(&mut command);
    let mut child = cancel.start(&mut command)?;
    let stdout = child.stdout.take().expect("stdout is piped above");
    let mut stderr = child.stderr.take().expect("stderr is piped above");
    // Read apart, so a full pipe on one side never holds up the other.
    let errors = std::thread::spawn(move || {
      let mut bytes = Vec::new();
      // What was read before a failure is still worth showing.
      let _ = stderr.read_to_end(&mut bytes);
      plain(&String::from_utf8_lossy(&bytes))
    });

    let mut output = String::new();
    let mut read_error = None;
    for line in BufReader::new(stdout).split(b'\n') {
      match line {
        Ok(line) => {
          let line = plain(&String::from_utf8_lossy(&line));
          on_line(&line);
          output.push_str(&line);
          output.push('\n');
        }
        Err(error) => {
          read_error = Some(io(error));
          break;
        }
      }
    }
    let errors = errors.join().unwrap_or_default();
    cancel.finished();
    let status = child.wait().map_err(io)?;
    if cancel.is_cancelled() {
      return Err(Error::Failed("stopped".into()));
    }
    if let Some(error) = read_error {
      return Err(error);
    }
    if !status.success() {
      let last = |text: &str| {
        text
          .lines()
          .rev()
          .map(str::trim)
          .find(|line| !line.is_empty())
          .map(str::to_owned)
      };
      return Err(Error::Failed(
        last(&errors).or_else(|| last(&output)).unwrap_or_default(),
      ));
    }
    Ok(output)
  }
}

pub(crate) fn io(error: std::io::Error) -> Error {
  Error::Io(error.to_string())
}

/// The PATH `mo` runs with: its own folder first, so it finds the tools installed beside it.
pub(crate) fn search_path(program: &Path) -> std::ffi::OsString {
  let own = program.parent().map(Path::to_path_buf);
  let inherited = std::env::var_os("PATH").unwrap_or_default();
  let folders = own.into_iter().chain(std::env::split_paths(&inherited));
  std::env::join_paths(folders).unwrap_or(inherited)
}

/// Puts `mo` in a process group of its own, so stopping it reaches the tools it started.
#[cfg(unix)]
fn own_group(command: &mut Command) {
  use std::os::unix::process::CommandExt;
  command.process_group(0);
}

#[cfg(windows)]
fn own_group(command: &mut Command) {
  use std::os::windows::process::CommandExt;
  const CREATE_NO_WINDOW: u32 = 0x0800_0000;
  command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(unix)]
fn terminate(pid: u32) {
  // The group, by its negative id. There is nothing to do if it is already gone.
  let _ = Command::new("/bin/kill")
    .args(["-TERM", "--", &format!("-{pid}")])
    .stderr(Stdio::null())
    .status();
}

#[cfg(windows)]
fn terminate(pid: u32) {
  let _ = Command::new("taskkill")
    .args(["/T", "/F", "/PID", &pid.to_string()])
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .status();
}

#[cfg(all(test, unix))]
mod tests {
  use super::*;
  use std::time::{Duration, Instant};

  fn shell() -> Mole {
    Mole::new("/bin/sh".into())
  }

  #[test]
  fn lines_arrive_clean_and_in_order() {
    let mut lines = Vec::new();
    let output = shell()
      .run_with(
        &["-c", "printf '\\033[32mone\\033[0m\\ntwo\\n'"],
        &Cancel::default(),
        |line| lines.push(line.to_owned()),
      )
      .expect("the script succeeds");
    assert_eq!(lines, ["one", "two"]);
    assert_eq!(output, "one\ntwo\n");
  }

  #[test]
  fn a_failure_carries_the_last_error() {
    assert_eq!(
      shell().run(&["-c", "echo out; echo first >&2; echo why >&2; exit 3"]),
      Err(Error::Failed("why".into()))
    );
  }

  #[test]
  fn cancelling_stops_the_program_and_its_children() {
    let cancel = Cancel::default();
    let other = cancel.clone();
    let start = Instant::now();
    let result = shell().run_with(&["-c", "echo go; sleep 30"], &cancel, move |_| {
      other.cancel()
    });
    assert_eq!(result, Err(Error::Failed("stopped".into())));
    assert!(start.elapsed() < Duration::from_secs(5));
  }

  #[test]
  fn a_run_cancelled_before_it_starts_never_starts() {
    let cancel = Cancel::default();
    cancel.cancel();
    let result = shell().run_with(&["-c", "echo ran"], &cancel, |_| panic!("it ran"));
    assert!(result.is_err());
  }
}
