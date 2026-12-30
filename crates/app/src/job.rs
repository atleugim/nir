//! Work that changes the machine: one at a time in the whole app, and stopped when nir quits.

use gpui::{App, Global};
use mole::command::Cancel;

/// The change being made now, if any.
#[derive(Default)]
struct Running(Option<Cancel>);

impl Global for Running {}

/// Sets up the record of what is running. Quitting stops it: a cleanup must not go on with no
/// window to show it.
pub(crate) fn install(cx: &mut App) {
  cx.set_global(Running::default());
  cx.on_app_quit(|cx| {
    if let Some(cancel) = &cx.global::<Running>().0 {
      cancel.cancel();
    }
    async {}
  })
  .detach();
}

/// Whether something is changing the machine now, and nothing else may start.
pub(crate) fn is_running(cx: &App) -> bool {
  cx.global::<Running>().0.is_some()
}

/// Takes the only place for work that changes the machine. `None` while something else has it. The
/// caller gives it back with [`finish`].
pub(crate) fn begin(cx: &mut App) -> Option<Cancel> {
  if is_running(cx) {
    return None;
  }
  let cancel = Cancel::default();
  cx.set_global(Running(Some(cancel.clone())));
  cx.refresh_windows();
  Some(cancel)
}

pub(crate) fn finish(cx: &mut App) {
  cx.set_global(Running(None));
  cx.refresh_windows();
}
