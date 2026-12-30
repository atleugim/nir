//! A box that marks one of many things in a list.

use gpui::{Div, div, prelude::*, px};

use crate::colors::Colors;
use crate::icons::{ICON_CHECK, IconSize, small_icon};
use crate::tokens::RADIUS_SM;

/// The side of the box.
const SIZE: f32 = 16.0;

/// The box alone: the row it is in is what gets clicked, so its whole width is the target.
pub fn checkbox(checked: bool, colors: Colors) -> Div {
  div()
    .flex_none()
    .size(px(SIZE))
    .flex()
    .items_center()
    .justify_center()
    .rounded(px(RADIUS_SM))
    .border_1()
    .map(|frame| {
      if checked {
        frame
          .border_color(colors.button_primary)
          .bg(colors.button_primary)
          .child(small_icon(
            ICON_CHECK,
            colors.button_primary_text,
            IconSize::Tiny,
          ))
      } else {
        frame
          .border_color(colors.border_input)
          .bg(colors.surface_input)
      }
    })
}
