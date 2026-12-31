//! What nir does on the machine itself, without Mole.

#[cfg(target_os = "macos")]
pub mod administrator;
pub mod icon;
pub mod trash;

/// Only macOS needs it so far.
#[cfg(not(target_os = "macos"))]
pub mod administrator {
  use std::io;

  pub struct Administrator(());

  impl Administrator {
    pub fn ask() -> io::Result<Option<Self>> {
      Err(io::ErrorKind::Unsupported.into())
    }

    pub fn run(&mut self, _: &[&str]) -> io::Result<(i32, String)> {
      Err(io::ErrorKind::Unsupported.into())
    }
  }
}
