//! The question before a change that matters, over the whole window until it is answered.

use std::rc::Rc;

use gpui::{
  AnyElement, App, ClickEvent, Div, ElementId, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
  RenderOnce, SharedString, Stateful, Window, anchored, deferred, div, point, prelude::*, px,
};

use crate::button::{Button, ButtonVariant};
use crate::colors::{Colors, dim_overlay};
use crate::text::warning;
use crate::tokens::{RADIUS_XL, TEXT_BASE, TEXT_LG};

const WIDTH: f32 = 480.0;
/// How dark what is behind the dialog gets.
const DIM: f32 = 0.5;
/// Over menus and tips.
const PRIORITY: usize = 2;

/// What covers the window behind a dialog, with `card` in its middle. Nothing behind it can be
/// clicked. The caller adds the keys it answers to.
pub fn dialog_layer(id: impl Into<ElementId>, card: Div, window: &Window) -> Stateful<Div> {
  let size = window.viewport_size();
  div()
    .id(id)
    .w(size.width)
    .h(size.height)
    .occlude()
    .flex()
    .items_center()
    .justify_center()
    .p_6()
    .bg(dim_overlay(DIM))
    .child(card)
}

/// Draws a [`dialog_layer`] over everything else in the window.
pub fn over_window(layer: Stateful<Div>) -> impl IntoElement {
  deferred(anchored().position(point(px(0.0), px(0.0))).child(layer)).with_priority(PRIORITY)
}

/// The card of a dialog: its title, what the caller adds, and its warnings and buttons at the end. In
/// a window too short for it, what the caller adds scrolls and the rest stays in view.
pub fn dialog_card(
  title: impl Into<SharedString>,
  content: Vec<AnyElement>,
  warnings: Vec<SharedString>,
  buttons: Vec<AnyElement>,
  colors: Colors,
) -> Div {
  div()
    .w(px(WIDTH))
    .max_w_full()
    .max_h_full()
    .flex()
    .flex_col()
    .gap_4()
    .p_6()
    .rounded(px(RADIUS_XL))
    .border_1()
    .border_color(colors.border_input)
    .bg(colors.surface_raised)
    .shadow_lg()
    .text_color(colors.text)
    .text_size(px(TEXT_BASE))
    .child(
      div()
        .flex_none()
        .text_size(px(TEXT_LG))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title.into()),
    )
    .child(
      div()
        .id("content")
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_4()
        .children(
          content
            .into_iter()
            .map(|part| div().flex_none().child(part)),
        ),
    )
    .children(
      warnings
        .into_iter()
        .map(|text| warning(text, colors).flex_none()),
    )
    .child(
      div()
        .flex_none()
        .flex()
        .justify_end()
        .gap_2()
        .pt_2()
        .children(buttons),
    )
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A dialog that asks before going on. The keyboard starts on Cancel and stays inside, and Escape
/// cancels. A click outside does nothing, so an answer is always meant.
///
/// It holds no state of the caller: draw it while the question stands.
#[derive(IntoElement)]
pub struct AlertDialog {
  id: ElementId,
  title: SharedString,
  description: SharedString,
  content: Option<AnyElement>,
  warnings: Vec<SharedString>,
  action: SharedString,
  variant: ButtonVariant,
  on_cancel: ClickHandler,
  on_confirm: ClickHandler,
}

impl AlertDialog {
  pub fn new(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    action: impl Into<SharedString>,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
  ) -> Self {
    Self {
      id: id.into(),
      title: title.into(),
      description: description.into(),
      content: None,
      warnings: Vec::new(),
      action: action.into(),
      variant: ButtonVariant::Primary,
      on_cancel: Rc::new(on_cancel),
      on_confirm: Rc::new(on_confirm),
    }
  }

  /// Marks the action as one that removes something.
  pub fn danger(mut self) -> Self {
    self.variant = ButtonVariant::Danger;
    self
  }

  /// Adds what the question is about, under the description.
  pub fn content(mut self, content: impl IntoElement) -> Self {
    self.content = Some(content.into_any_element());
    self
  }

  /// Adds something to know before answering, on its own over the buttons.
  pub fn warning(mut self, text: impl Into<SharedString>) -> Self {
    self.warnings.push(text.into());
    self
  }
}

/// The dialog's buttons, for the keyboard.
struct Handles {
  cancel: FocusHandle,
  confirm: FocusHandle,
}

impl RenderOnce for AlertDialog {
  fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let colors = Colors::active(cx);
    // Made again each time the dialog opens, so each time the keyboard starts on Cancel.
    let handles = window.use_keyed_state((self.id.clone(), "focus"), cx, |window, cx| {
      let handles = Handles {
        cancel: cx.focus_handle(),
        confirm: cx.focus_handle(),
      };
      handles.cancel.focus(window, cx);
      handles
    });
    let (cancel, confirm) = {
      let handles = handles.read(cx);
      (handles.cancel.clone(), handles.confirm.clone())
    };
    let on_key = {
      let (cancel, confirm, on_cancel) = (cancel.clone(), confirm.clone(), self.on_cancel.clone());
      move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
        match event.keystroke.key.as_str() {
          "escape" => on_cancel(&ClickEvent::default(), window, cx),
          "tab" if cancel.is_focused(window) => confirm.focus(window, cx),
          "tab" => cancel.focus(window, cx),
          _ => return,
        }
        cx.stop_propagation();
      }
    };
    let (on_cancel, on_confirm) = (self.on_cancel, self.on_confirm);
    let mut content = vec![
      div()
        .text_color(colors.text_secondary)
        .child(self.description)
        .into_any_element(),
    ];
    content.extend(self.content);
    let buttons = vec![
      Button::new("cancel", "Cancel", ButtonVariant::Secondary)
        .track_focus(&cancel)
        .on_click(move |event, window, cx| on_cancel(event, window, cx))
        .into_any_element(),
      Button::new("confirm", self.action, self.variant)
        .track_focus(&confirm)
        .on_click(move |event, window, cx| on_confirm(event, window, cx))
        .into_any_element(),
    ];
    let card = dialog_card(self.title, content, self.warnings, buttons, colors);
    over_window(dialog_layer(self.id, card, window).on_key_down(on_key))
  }
}
