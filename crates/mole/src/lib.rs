//! Drives the Mole CLI (`mo`): finds it, runs it, and turns what it prints into plain data. Every
//! assumption about Mole's output lives here, checked against fixtures taken from a real `mo`.

pub mod clean;
pub mod command;
#[cfg(unix)]
mod homebrew;
pub mod locate;
pub mod optimize;
pub mod purge;
#[cfg(unix)]
mod sudo;
#[cfg(unix)]
mod terminal;
pub mod text;
pub mod uninstall;
pub mod whitelist;

use std::fmt;
use std::path::PathBuf;

/// Why something asked of `mo` has no usable answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
  /// `mo` could not be started or read.
  Io(String),
  /// `mo` ended with a failure. Holds the last thing it said.
  Failed(String),
  /// `mo` ended well but its output lacks what marks a finished preview, so it can't be trusted.
  Unreadable(&'static str),
  /// What `mo` is about to do is not what was shown, so it was told not to.
  Changed,
  /// The person did not let it act as the administrator.
  Denied,
  /// Homebrew would act as the administrator by itself, which nir can't do for it.
  Homebrew,
  /// The app left its folder but did not get to the Trash. Holds where it is.
  Stranded(PathBuf),
}

impl fmt::Display for Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Io(message) => write!(f, "Unable to run Mole: {message}"),
      Self::Failed(message) if message.is_empty() => write!(f, "Mole reported an error."),
      Self::Failed(message) => write!(f, "Mole reported an error: {message}"),
      Self::Changed => write!(
        f,
        "The associated files changed after the preview. Nothing was removed. Review the updated list."
      ),
      Self::Denied => write!(
        f,
        "Administrator access was not granted. The app was not removed."
      ),
      Self::Homebrew => write!(
        f,
        "Homebrew requires administrator access to uninstall this app, which nir does not support \
         yet."
      ),
      Self::Stranded(path) => write!(
        f,
        "The app could not be moved to the Trash. It was kept at {}.",
        path.display()
      ),
      Self::Unreadable(what) => write!(
        f,
        "Unable to read the response from Mole ({what}). Removal is disabled."
      ),
    }
  }
}

impl std::error::Error for Error {}
