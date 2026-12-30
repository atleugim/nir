//! A box that marks one of many things in a list.

use gpui::{Div, div, prelude::*, px};

use crate::colors::Colors;
use crate::icons::{ICON_CHECK, ICON_REMOVE, IconSize, small_icon};
use crate::tokens::RADIUS_SM;

/// The side of the box.
const SIZE: f32 = 16.0;

/// What a box says about what it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
  Off,
  /// Only some of the many things it stands for are marked.
  Some,
  On,
}

impl Mark {
  /// The mark of a box that stands for all of `marks`.
  pub fn of_all(marks: impl IntoIterator<Item = bool>) -> Self {
    let (mut on, mut off) = (false, false);
    for mark in marks {
      on |= mark;
      off |= !mark;
    }
    match (on, off) {
      (true, true) => Self::Some,
      (true, false) => Self::On,
      (false, _) => Self::Off,
    }
  }
}

impl From<bool> for Mark {
  fn from(checked: bool) -> Self {
    if checked { Self::On } else { Self::Off }
  }
}

/// The box alone: the row it is in is what gets clicked, so its whole width is the target.
pub fn checkbox(mark: impl Into<Mark>, colors: Colors) -> Div {
  let icon = match mark.into() {
    Mark::Off => None,
    Mark::Some => Some(ICON_REMOVE),
    Mark::On => Some(ICON_CHECK),
  };
  div()
    .flex_none()
    .size(px(SIZE))
    .flex()
    .items_center()
    .justify_center()
    .rounded(px(RADIUS_SM))
    .border_1()
    .map(|frame| {
      if let Some(icon) = icon {
        frame
          .border_color(colors.button_primary)
          .bg(colors.button_primary)
          .child(small_icon(icon, colors.button_primary_text, IconSize::Tiny))
      } else {
        frame
          .border_color(colors.border_input)
          .bg(colors.surface_input)
      }
    })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_box_for_many_tells_some_from_all() {
    assert_eq!(Mark::of_all([true, true]), Mark::On);
    assert_eq!(Mark::of_all([true, false]), Mark::Some);
    assert_eq!(Mark::of_all([false, false]), Mark::Off);
    assert_eq!(Mark::of_all([]), Mark::Off);
  }
}
