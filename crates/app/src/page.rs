//! What every screen shares: its frame, the state of what it loads, and the question before a
//! change.

use std::path::{Path, PathBuf};

use gpui::{AnyElement, App, ClickEvent, Div, SharedString, Stateful, Window, div, prelude::*, px};
use ui::button::{Button, ButtonVariant};
use ui::colors::Colors;
use ui::text::{body, empty_state, title, warning};
use ui::tokens::TITLEBAR_HEIGHT;

/// Something a screen asks for and waits on.
pub(crate) enum Load<T> {
  Idle,
  Loading,
  Ready(T),
  Failed(SharedString),
}

impl<T> Load<T> {
  pub(crate) fn from_result<E: std::fmt::Display>(result: Result<T, E>) -> Self {
    match result {
      Ok(value) => Self::Ready(value),
      Err(error) => Self::Failed(error.to_string().into()),
    }
  }

  pub(crate) fn is_loading(&self) -> bool {
    matches!(self, Self::Loading)
  }

  pub(crate) fn ready(&self) -> Option<&T> {
    match self {
      Self::Ready(value) => Some(value),
      _ => None,
    }
  }
}

/// A screen: its name and what it is for, its buttons, and what it shows.
pub(crate) fn page(
  name: &'static str,
  about: &'static str,
  actions: Vec<AnyElement>,
  content: impl IntoElement,
  colors: Colors,
) -> Div {
  div()
    .size_full()
    .min_h_0()
    .flex()
    .flex_col()
    .gap_4()
    .px_6()
    .pb_6()
    .pt(px(TITLEBAR_HEIGHT))
    .child(
      div()
        .flex_none()
        .flex()
        .items_end()
        .justify_between()
        .gap_6()
        .child(
          div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(title(name))
            .child(body(about, colors)),
        )
        .child(div().flex_none().flex().gap_2().children(actions)),
    )
    .child(content)
}

/// The part of a screen that scrolls.
pub(crate) fn scroll(id: &'static str) -> Stateful<Div> {
  div()
    .id(id)
    .flex_1()
    .min_h_0()
    .overflow_y_scroll()
    .flex()
    .flex_col()
    .gap_4()
}

/// One sentence in place of a screen's content.
pub(crate) fn message(text: impl Into<SharedString>, colors: Colors) -> Div {
  let text: SharedString = text.into();
  empty_state(div().max_w(px(460.0)).text_center().child(text), colors)
}

/// The question before a change: what will happen, a way out and the change itself.
pub(crate) fn confirm(
  question: impl Into<SharedString>,
  action: &'static str,
  on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
  on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
  colors: Colors,
) -> Div {
  div()
    .flex_none()
    .flex()
    .items_center()
    .justify_between()
    .gap_4()
    .child(warning(question, colors).min_w_0())
    .child(
      div()
        .flex_none()
        .flex()
        .gap_2()
        .child(Button::new("confirm-no", "Cancel", ButtonVariant::Secondary).on_click(on_cancel))
        .child(Button::new("confirm-yes", action, ButtonVariant::Primary).on_click(on_confirm)),
    )
}

/// The person's home folder.
pub(crate) fn home() -> PathBuf {
  let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
  std::env::var_os(name)
    .map(PathBuf::from)
    .unwrap_or_default()
}

/// `path` with the home folder as `~`.
pub(crate) fn short_path(path: &Path) -> String {
  match path.strip_prefix(home()) {
    Ok(rest) => Path::new("~").join(rest).display().to_string(),
    Err(_) => path.display().to_string(),
  }
}
