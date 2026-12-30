//! Drives the Mole CLI (`mo`): finds it, runs it, and turns what it prints into plain data. Every
//! assumption about Mole's output lives here, checked against fixtures taken from a real `mo`.

pub mod clean;
pub mod command;
pub mod locate;
pub mod optimize;
pub mod purge;
pub mod text;
pub mod uninstall;
pub mod whitelist;

use std::fmt;

/// Why something asked of `mo` has no usable answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
  /// `mo` could not be started or read.
  Io(String),
  /// `mo` ended with a failure. Holds the last thing it said.
  Failed(String),
  /// `mo` ended well but its output lacks what marks a finished preview, so it can't be trusted.
  Unreadable(&'static str),
}

impl fmt::Display for Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Io(message) => write!(f, "Couldn't run mo: {message}"),
      Self::Failed(message) if message.is_empty() => write!(f, "mo ended with an error."),
      Self::Failed(message) => write!(f, "mo ended with an error: {message}"),
      Self::Unreadable(what) => write!(
        f,
        "Couldn't read mo's answer ({what}). Nothing will be removed from this preview."
      ),
    }
  }
}

impl std::error::Error for Error {}
