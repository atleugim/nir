//! Running `mo` in a terminal nobody sees, for what it only does when a person can answer it.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::Error;
use crate::command::{Cancel, Mole, io, search_path};
use crate::text::plain;

/// Wide and tall enough for `mo` never to shorten a path.
const SIZE: PtySize = PtySize {
  rows: 200,
  cols: 1000,
  pixel_width: 0,
  pixel_height: 0,
};

/// What [`Terminal::read`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Heard {
  More,
  Nothing,
  End,
}

pub(crate) struct Terminal {
  child: Box<dyn Child + Send + Sync>,
  writer: Box<dyn Write + Send>,
  output: Receiver<Vec<u8>>,
  written: Vec<u8>,
  cancel: Cancel,
  _master: Box<dyn MasterPty + Send>,
}

impl Terminal {
  /// Starts `mo` as the leader of its own session, so that a cancel reaches all it started.
  pub(crate) fn open(
    mole: &Mole,
    args: &[&str],
    env: &[(&str, &OsStr)],
    cancel: &Cancel,
  ) -> Result<Self, Error> {
    let pair = native_pty_system()
      .openpty(SIZE)
      .map_err(|error| Error::Io(error.to_string()))?;
    let mut reader = pair
      .master
      .try_clone_reader()
      .map_err(|error| Error::Io(error.to_string()))?;
    let writer = pair
      .master
      .take_writer()
      .map_err(|error| Error::Io(error.to_string()))?;
    // When `mo` ends, the system hangs up on all it left in this terminal, and Mole finishes some
    // work, such as the Dock's, after that. An ignored signal stays ignored in what a program
    // starts. A cancel uses another signal.
    // Without echo, all that is written after a key comes from Mole, so it tells that Mole took it.
    let mut command = CommandBuilder::new("/bin/sh");
    command.args(["-c", r#"trap "" HUP; stty -echo; exec "$0" "$@""#]);
    command.arg(mole.program());
    command.args(args);
    command.env("PATH", search_path(mole.program()));
    command.env("TERM", "xterm-256color");
    for (name, value) in env {
      command.env(name, value);
    }
    let child = cancel.start_with(|| {
      let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| Error::Io(error.to_string()))?;
      let pid = child.process_id();
      Ok((child, pid))
    })?;
    // Only `mo` may hold this end: reading stops when the last one lets go.
    drop(pair.slave);
    let (sender, output) = channel();
    std::thread::spawn(move || {
      let mut buffer = [0; 8192];
      // A terminal whose program ended reports an error, not an end.
      while let Ok(count @ 1..) = reader.read(&mut buffer) {
        if sender.send(buffer[..count].to_vec()).is_err() {
          break;
        }
      }
    });
    Ok(Self {
      child,
      writer,
      output,
      written: Vec::new(),
      cancel: cancel.clone(),
      _master: pair.master,
    })
  }

  /// Waits up to `wait` for `mo` to write something.
  pub(crate) fn read(&mut self, wait: Duration) -> Heard {
    match self.output.recv_timeout(wait) {
      Ok(bytes) => {
        self.written.extend(bytes);
        Heard::More
      }
      Err(RecvTimeoutError::Timeout) => Heard::Nothing,
      Err(RecvTimeoutError::Disconnected) => Heard::End,
    }
  }

  /// How much has been written, to give to [`Terminal::since`] later.
  pub(crate) fn mark(&self) -> usize {
    self.written.len()
  }

  /// What was written after `mark`, without escapes. A line drawn over itself, as a spinner's,
  /// holds only its last state.
  pub(crate) fn since(&self, mark: usize) -> String {
    let text = String::from_utf8_lossy(&self.written[mark..]).replace("\r\n", "\n");
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
      let last = line
        .split('\r')
        .rev()
        .map(plain)
        .find(|state| !state.trim().is_empty());
      match last {
        Some(state) => out.push_str(&state),
        None if line.ends_with('\n') => out.push('\n'),
        None => {}
      }
    }
    out
  }

  pub(crate) fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
    self.writer.write_all(bytes).map_err(io)?;
    self.writer.flush().map_err(io)
  }

  /// Whether `mo` ended well. Call it once [`Terminal::read`] says it ended.
  pub(crate) fn finish(mut self) -> Result<bool, Error> {
    self.cancel.finished();
    Ok(self.child.wait().map_err(io)?.success())
  }
}

/// A `mo` left at a question could still be answered by a key already sent, so none outlives this.
impl Drop for Terminal {
  fn drop(&mut self) {
    if !self.cancel.give_up() {
      return;
    }
    for _ in 0..20 {
      if !matches!(self.child.try_wait(), Ok(None)) {
        return;
      }
      std::thread::sleep(Duration::from_millis(100));
    }
    // It did not stop when asked to.
    if self.child.kill().is_ok() {
      let _ = self.child.wait();
    }
  }
}
