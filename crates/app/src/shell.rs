//! The window: the list of screens on the left and the one picked beside it.

use gpui::{
  AnyElement, Context, Entity, FocusHandle, IntoElement, Render, Subscription, Task, Window, div,
  prelude::*, px,
};
use mole::command::Mole;
use mole::locate::{self, Found, MINIMUM};
use ui::button::{Button, ButtonVariant};
use ui::colors::Colors;
use ui::icons::{self, IconSize, icon};
use ui::row::focusable_row;
use ui::text::group_label;
use ui::tokens::{TEXT_BASE, TITLEBAR_HEIGHT};

use crate::clean::Clean;
use crate::optimize::Optimize;
use crate::page::{self, message};
use crate::projects::Projects;
use crate::uninstall::Uninstall;

const SIDEBAR_WIDTH: f32 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
  Clean,
  Optimize,
  Uninstall,
  Projects,
}

impl Screen {
  const ALL: [Self; 4] = [Self::Clean, Self::Optimize, Self::Uninstall, Self::Projects];

  fn name(self) -> &'static str {
    match self {
      Self::Clean => "Clean",
      Self::Optimize => "Optimize",
      Self::Uninstall => "Uninstall",
      Self::Projects => "Projects",
    }
  }

  fn icon(self) -> &'static str {
    match self {
      Self::Clean => icons::ICON_DONE,
      Self::Optimize => icons::ICON_UPDATES,
      Self::Uninstall => icons::ICON_CLOSE,
      Self::Projects => icons::ICON_FOLDER,
    }
  }
}

/// The screens, which exist only once there is a `mo` for them to use.
struct Screens {
  clean: Entity<Clean>,
  optimize: Entity<Optimize>,
  uninstall: Entity<Uninstall>,
  projects: Entity<Projects>,
}

enum Engine {
  Looking,
  Ready(Screens),
  /// What is wrong and how to fix it.
  Unusable(String),
}

pub(crate) struct Shell {
  screen: Screen,
  engine: Engine,
  rows: [FocusHandle; Screen::ALL.len()],
  looking: Option<Task<()>>,
  _appearance: Subscription,
}

impl Shell {
  pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    let appearance = cx.observe_window_appearance(window, |_, window, cx| {
      crate::install_theme(window.appearance(), cx);
      cx.refresh_windows();
    });
    let mut shell = Self {
      screen: Screen::Clean,
      engine: Engine::Looking,
      rows: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
      looking: None,
      _appearance: appearance,
    };
    shell.look_for_mole(window, cx);
    shell
  }

  fn look_for_mole(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.engine = Engine::Looking;
    let found = cx.background_executor().spawn(async { locate::find() });
    self.looking = Some(cx.spawn_in(window, async move |this, cx| {
      let found = found.await;
      // The window may have closed meanwhile.
      let _ = this.update_in(cx, |this, window, cx| {
        this.engine = match found {
          Found::Ready(mole) => Engine::Ready(Screens::new(mole, window, cx)),
          Found::TooOld(version) => Engine::Unusable(format!(
            "You have mo {version}, and nir needs {MINIMUM} or later. Update it with \
             `mo update`, then try again."
          )),
          Found::Missing => Engine::Unusable(format!(
            "nir cleans with the mo CLI and couldn't find it. Install it with `{}`, then try \
             again.",
            if cfg!(windows) {
              "scoop install mole"
            } else {
              "brew install mole"
            }
          )),
        };
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
    let colors = Colors::active(cx);
    div()
      .flex_none()
      .w(px(SIDEBAR_WIDTH))
      .h_full()
      .flex()
      .flex_col()
      .gap_0p5()
      .px_2()
      .pt(px(TITLEBAR_HEIGHT))
      .bg(colors.surface_sunken)
      .child(group_label("Maintenance", colors).px_2().pb_1())
      .children(Screen::ALL.iter().zip(&self.rows).map(|(screen, handle)| {
        let screen = *screen;
        let selected = screen == self.screen;
        let color = if selected {
          colors.text
        } else {
          colors.text_secondary
        };
        focusable_row(screen.name(), handle, selected, colors, window)
          .text_color(color)
          .child(icon(screen.icon(), color, IconSize::Base))
          .child(screen.name())
          .on_click(cx.listener(move |this, _, _, cx| {
            this.screen = screen;
            cx.notify();
          }))
      }))
  }

  fn content(&self, cx: &mut Context<Self>) -> AnyElement {
    let colors = Colors::active(cx);
    match &self.engine {
      Engine::Looking => message("Looking for mo…", colors).into_any_element(),
      Engine::Unusable(problem) => page::page(
        "mo is needed",
        "nir is the interface. The Mole CLI does the cleaning.",
        vec![
          Button::new("retry", "Try again", ButtonVariant::Primary)
            .on_click(cx.listener(|this, _, window, cx| this.look_for_mole(window, cx)))
            .into_any_element(),
        ],
        message(problem.clone(), colors),
        colors,
      )
      .into_any_element(),
      Engine::Ready(screens) => match self.screen {
        Screen::Clean => screens.clean.clone().into_any_element(),
        Screen::Optimize => screens.optimize.clone().into_any_element(),
        Screen::Uninstall => screens.uninstall.clone().into_any_element(),
        Screen::Projects => screens.projects.clone().into_any_element(),
      },
    }
  }
}

impl Screens {
  fn new(mole: Mole, window: &mut Window, cx: &mut Context<Shell>) -> Self {
    Self {
      clean: cx.new(|_| Clean::new(mole.clone())),
      optimize: cx.new(|_| Optimize::new(mole.clone())),
      uninstall: cx.new(|cx| Uninstall::new(mole.clone(), window, cx)),
      projects: cx.new(|_| Projects::new(mole)),
    }
  }
}

impl Render for Shell {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let colors = Colors::active(cx);
    div()
      .size_full()
      .flex()
      .bg(colors.surface)
      .text_color(colors.text)
      .text_size(px(TEXT_BASE))
      .child(self.sidebar(window, cx))
      .child(
        div()
          .flex_1()
          .min_w_0()
          .h_full()
          .flex()
          .flex_col()
          .child(self.content(cx)),
      )
  }
}
