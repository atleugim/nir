//! Uninstalling: the installed apps, and what goes with the one picked.

use gpui::{Context, Entity, IntoElement, Render, Task, Window, div, prelude::*, px};
use mole::command::{Cancel, Mole};
use mole::uninstall::{self, App, Plan};
use ui::button::{Button, ButtonVariant};
use ui::card::banner;
use ui::colors::Colors;
use ui::row::{RowSize, list_row};
use ui::text::{group_label, heading, note};
use ui::text_field::{TextField, TextFieldColors, field_frame};
use ui::tokens::ControlSize;

use crate::page::{self, Load, message, page, scroll, short_path};

const LIST_WIDTH: f32 = 280.0;

pub(crate) struct Uninstall {
  mole: Mole,
  search: Entity<TextField>,
  apps: Load<Vec<App>>,
  picked: Option<App>,
  plan: Load<Plan>,
  /// Stops the plan being made when another app is picked.
  cancel: Cancel,
  listing: Option<Task<()>>,
  planning: Option<Task<()>>,
}

impl Uninstall {
  pub(crate) fn new(mole: Mole, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let colors = Colors::active(cx);
    let family = window.text_style().font_family;
    let search = cx.new(|cx| {
      TextField::new(
        "",
        family,
        TextFieldColors {
          text: colors.text,
          selection: colors.selection,
          cursor: colors.text,
        },
        cx,
      )
    });
    cx.observe(&search, |_, _, cx| cx.notify()).detach();
    Self {
      mole,
      search,
      apps: Load::Idle,
      picked: None,
      plan: Load::Idle,
      cancel: Cancel::default(),
      listing: None,
      planning: None,
    }
  }

  fn list(&mut self, cx: &mut Context<Self>) {
    if self.apps.is_loading() {
      return;
    }
    self.apps = Load::Loading;
    self.picked = None;
    let mole = self.mole.clone();
    let apps = cx.background_executor().spawn(async move {
      uninstall::list(&mole).map(|mut apps| {
        apps.sort_by_key(|app| app.name.to_lowercase());
        apps
      })
    });
    self.listing = Some(cx.spawn(async move |this, cx| {
      let apps = apps.await;
      // The window may have closed meanwhile.
      let _ = this.update(cx, |this, cx| {
        this.apps = Load::from_result(apps);
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn pick(&mut self, app: App, cx: &mut Context<Self>) {
    self.cancel.cancel();
    self.cancel = Cancel::default();
    self.plan = Load::Loading;
    self.picked = Some(app.clone());
    let (mole, cancel) = (self.mole.clone(), self.cancel.clone());
    let plan = cx
      .background_executor()
      .spawn(async move { uninstall::plan(&mole, &app, &page::home(), &cancel) });
    self.planning = Some(cx.spawn(async move |this, cx| {
      let plan = plan.await;
      let _ = this.update(cx, |this, cx| {
        this.plan = Load::from_result(plan);
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn details(&self, colors: Colors) -> gpui::AnyElement {
    let Some(app) = &self.picked else {
      return message("Pick an app to see what would be removed with it.", colors)
        .into_any_element();
    };
    let paths = |name: &'static str, paths: &[std::path::PathBuf]| {
      (!paths.is_empty()).then(|| {
        div()
          .flex_none()
          .flex()
          .flex_col()
          .gap_1()
          .child(group_label(name, colors))
          .children(paths.iter().map(|path| note(short_path(path), colors)))
      })
    };
    let plan = match &self.plan {
      Load::Idle | Load::Loading => {
        message("Checking what this app leaves behind…", colors).into_any_element()
      }
      Load::Failed(problem) => banner(problem.clone(), colors).into_any_element(),
      Load::Ready(plan) => scroll("plan")
        .children(paths("Removed", &plan.files))
        .children(paths("Your data in the app, also removed", &plan.data))
        .children(paths("Kept", &plan.kept))
        .child(note(
          "nir only shows the plan for now. It can't uninstall yet.",
          colors,
        ))
        .into_any_element(),
    };
    div()
      .flex_1()
      .min_w_0()
      .min_h_0()
      .flex()
      .flex_col()
      .gap_4()
      .child(heading(app.name.clone()))
      .child(plan)
      .into_any_element()
  }
}

impl Render for Uninstall {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let colors = Colors::active(cx);
    let mut actions = Vec::new();
    if !self.apps.is_loading() {
      let listed = self.apps.ready().is_some();
      actions.push(
        Button::new(
          "list",
          if listed { "Refresh list" } else { "Show apps" },
          if listed {
            ButtonVariant::Secondary
          } else {
            ButtonVariant::Primary
          },
        )
        .on_click(cx.listener(|this, _, _, cx| this.list(cx)))
        .into_any_element(),
      );
    }
    let content = match &self.apps {
      Load::Idle => message(
        "See your apps, and everything that would go with each one.",
        colors,
      )
      .into_any_element(),
      Load::Loading => message("Reading your apps…", colors).into_any_element(),
      Load::Failed(problem) => banner(problem.clone(), colors).into_any_element(),
      Load::Ready(apps) => {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let focused = self.search.read(cx).is_focused(window);
        let rows = apps
          .iter()
          .enumerate()
          .filter(|(_, app)| app.name.to_lowercase().contains(&query))
          .map(|(ix, app)| {
            let selected = self
              .picked
              .as_ref()
              .is_some_and(|picked| picked.path == app.path);
            let app = app.clone();
            list_row(("app", ix), RowSize::Regular, selected, colors)
              .flex_none()
              .child(div().flex_1().min_w_0().truncate().child(app.name.clone()))
              .child(note(app.size.clone(), colors).flex_none())
              .on_click(cx.listener(move |this, _, _, cx| this.pick(app.clone(), cx)))
          });
        div()
          .flex_1()
          .min_h_0()
          .flex()
          .gap_6()
          .child(
            div()
              .flex_none()
              .w(px(LIST_WIDTH))
              .min_h_0()
              .flex()
              .flex_col()
              .gap_2()
              .child(
                field_frame("search", ControlSize::Base, focused, colors)
                  .flex_none()
                  .child(self.search.clone()),
              )
              .child(scroll("apps").gap_0p5().children(rows)),
          )
          .child(self.details(colors))
          .into_any_element()
      }
    };
    page(
      "Uninstall",
      "Remove an app along with the files it leaves behind.",
      actions,
      content,
      colors,
    )
  }
}
