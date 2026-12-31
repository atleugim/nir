//! Uninstalling: the installed apps, and what goes with the ones picked.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
  Context, Div, Entity, FocusHandle, IntoElement, Render, SharedString, Stateful, Task, Window,
  div, prelude::*, px, uniform_list,
};
use mole::command::{Cancel, Mole};
use mole::uninstall::{self, App, Plan, Target};
use system::administrator::Administrator;
use ui::alert_dialog::{AlertDialog, dialog_card, dialog_layer, over_window};
use ui::button::{Button, ButtonVariant};
use ui::card::banner;
use ui::checkbox::{Mark, checkbox};
use ui::colors::Colors;
use ui::icons::installed_app_icon;
use ui::row::{RowSize, list_row};
use ui::text::{group_label, heading, note, warning};
use ui::text_field::{TextField, TextFieldColors, field_frame};
use ui::tokens::{CONTROL_HEIGHT, ControlSize, RADIUS_SM};

use crate::app_icons::{AppIcons, HasIcons};
use crate::job;
use crate::page::{self, Load, message, page, scroll, short_path};

const LIST_WIDTH: f32 = 280.0;
const ROW_ICON: f32 = 24.0;
const SECTION_ICON: f32 = 32.0;
/// The tallest the list of apps in the dialog gets before it scrolls.
const SUMMARY_HEIGHT: f32 = 260.0;
/// How what can't be used now is drawn.
const BUSY_OPACITY: f32 = 0.5;
/// What a button says while what it works on is being read again.
const REFRESHING: &str = "Refreshing…";
/// What an app is at while the system's dialog is open.
const ASKING: &str = "Waiting for administrator access";
/// How many plans are made at once.
const LOOKS: usize = 3;

/// What a removal tells the screen while it runs. Apps go by their place in it.
enum Event {
  Step(usize, String),
  Ended(usize, Result<Vec<String>, mole::Error>),
}

/// An app picked to go.
struct Pick {
  app: App,
  /// What Mole would do by itself. [`Uninstall::chosen`] has what the person chose. An earlier one
  /// stays on screen while it is made again, but can't be carried out.
  plan: Load<Plan>,
  /// Whether the plan has to be made, or made again.
  stale: bool,
  /// The plan being made.
  looking: Option<Task<()>>,
  /// Stops the plan being made.
  cancel: Cancel,
}

/// How far the removal of one app is.
enum Stage {
  Waiting,
  Working(SharedString),
  /// It went, with what Mole said about it.
  Done(Vec<String>),
  /// What goes with it is no longer what the person saw, so it was left alone.
  Changed,
  Failed(String),
}

/// An app in the removal going on.
struct Item {
  app: App,
  plan: Plan,
  stage: Stage,
}

/// The removal going on. Its dialog stays until all of it ended and the apps were read again.
struct Removal {
  cancel: Cancel,
  items: Vec<Item>,
  /// Whether the apps are being read again, once all else ended.
  refreshing: bool,
  /// Stop, for the keyboard.
  stop: FocusHandle,
  _task: Task<()>,
}

pub(crate) struct Uninstall {
  mole: Mole,
  search: Entity<TextField>,
  apps: Load<Vec<App>>,
  /// Why the last scan failed, when there is an earlier list to keep showing.
  scan_problem: Option<SharedString>,
  /// The apps to remove, in the order they were picked.
  picks: Vec<Pick>,
  /// Whether each of the person's files goes, for all apps: two may share one. It starts as Mole
  /// has it.
  goes: HashMap<PathBuf, bool>,
  /// The last plans of the apps no longer picked, by the app's path. They are shown at once if the
  /// app is picked again.
  seen: HashMap<PathBuf, Plan>,
  asking: bool,
  removal: Option<Removal>,
  /// What the last removal did.
  done: Option<SharedString>,
  /// What the last removal left for the person to look at again.
  reviews: Vec<SharedString>,
  /// What the last removal could not do.
  problems: Vec<SharedString>,
  /// The scan for apps going on. A list from an earlier one stays on screen meanwhile.
  scan: Option<Task<()>>,
  icons: AppIcons,
}

impl HasIcons for Uninstall {
  fn icons(&mut self) -> &mut AppIcons {
    &mut self.icons
  }
}

/// Reads the installed apps, in the order they are shown.
fn list(mole: &Mole) -> Result<Vec<App>, mole::Error> {
  uninstall::list(mole).map(|mut apps| {
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
  })
}

impl Uninstall {
  pub(crate) fn new(mole: Mole, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let search = field(window, cx, |field| field.placeholder("Search apps"));
    cx.observe(&search, |_, _, cx| cx.notify()).detach();
    // Closing the window would stop a removal halfway, with nothing left to tell how it ended.
    let this = cx.entity().downgrade();
    window.on_window_should_close(cx, move |_, cx| {
      this
        .read_with(cx, |this, _| this.removal.is_none())
        .unwrap_or(true)
    });
    let mut this = Self {
      mole,
      search,
      apps: Load::Idle,
      scan_problem: None,
      picks: Vec::new(),
      goes: HashMap::new(),
      seen: HashMap::new(),
      asking: false,
      removal: None,
      done: None,
      reviews: Vec::new(),
      problems: Vec::new(),
      scan: None,
      icons: AppIcons::default(),
    };
    this.scan(cx);
    this
  }

  /// Reads the installed apps: once when nir starts, and again when asked to.
  fn scan(&mut self, cx: &mut Context<Self>) {
    if self.scan.is_some() || self.removal.is_some() {
      return;
    }
    self.asking = false;
    if self.apps.ready().is_none() {
      self.apps = Load::Loading;
    }
    let mole = self.mole.clone();
    let apps = cx.background_executor().spawn(async move { list(&mole) });
    self.scan = Some(cx.spawn(async move |this, cx| {
      let apps = apps.await;
      // The window may have closed meanwhile.
      let _ = this.update(cx, |this, cx| {
        this.scan = None;
        this.take_apps(apps, cx);
      });
    }));
    cx.notify();
  }

  /// Takes the apps just read. The ones picked stay so if they are still there, and their plans
  /// are made again.
  fn take_apps(&mut self, apps: Result<Vec<App>, mole::Error>, cx: &mut Context<Self>) {
    self.scan_problem = None;
    match apps {
      Err(error) if self.apps.ready().is_some() => {
        self.scan_problem = Some(format!("Unable to refresh the list of apps. {error}").into());
      }
      apps => {
        self.apps = Load::from_result(apps);
        self.icons.refresh();
      }
    }
    let apps = self.apps.ready().map(Vec::as_slice).unwrap_or_default();
    self.picks.retain(|pick| {
      let there = apps.iter().any(|app| app.path == pick.app.path);
      if !there {
        pick.cancel.cancel();
      }
      there
    });
    if self.apps.ready().is_some() {
      let there = |path: &Path| apps.iter().any(|app| app.path == path);
      for icon in self.icons.forget(there) {
        cx.drop_image(icon, None);
      }
    }
    // The list asks for the rest, but it says nothing while a search leaves it empty.
    self.show_icons(&[], cx);
    self.look_again(cx);
  }

  fn pick(&mut self, app: App, cx: &mut Context<Self>) {
    if self.removal.is_some() {
      return;
    }
    self.asking = false;
    self.done = None;
    self.reviews.clear();
    self.problems.clear();
    if let Some(ix) = self.picks.iter().position(|pick| pick.app.path == app.path) {
      let pick = self.picks.remove(ix);
      pick.cancel.cancel();
      if let Load::Ready(plan) = pick.plan {
        self.seen.insert(pick.app.path, plan);
      }
    } else {
      let seen = self.seen.remove(&app.path);
      self.picks.push(Pick {
        app,
        plan: seen.map_or(Load::Loading, Load::Ready),
        stale: true,
        looking: None,
        cancel: Cancel::default(),
      });
    }
    self.look(cx);
  }

  /// `plan` with the person's choices.
  fn chosen(&self, plan: &Plan) -> Plan {
    plan.choose(|path| self.goes(path))
  }

  fn goes(&self, path: &Path) -> bool {
    self.goes.get(path).copied().unwrap_or_default()
  }

  /// Marks files of the person to go, or to stay.
  fn mark(&mut self, paths: Vec<PathBuf>, goes: bool, cx: &mut Context<Self>) {
    if self.removal.is_some() {
      return;
    }
    // What was asked about no longer matches what is marked.
    self.asking = false;
    self.goes.extend(paths.into_iter().map(|path| (path, goes)));
    cx.notify();
  }

  /// Whether what is on screen is being read again, and nothing can be removed until it is.
  fn is_checking(&self) -> bool {
    let looking = |pick: &Pick| pick.stale || pick.looking.is_some();
    self.scan.is_some() || self.picks.iter().any(looking)
  }

  /// Makes the plans of all apps picked again.
  fn look_again(&mut self, cx: &mut Context<Self>) {
    self.asking = false;
    for pick in &mut self.picks {
      pick.cancel.cancel();
      pick.looking = None;
      pick.stale = true;
      if pick.plan.ready().is_none() {
        pick.plan = Load::Loading;
      }
    }
    self.look(cx);
  }

  /// Asks what removing the apps picked would do, for the ones it is not known of, a few at once.
  fn look(&mut self, cx: &mut Context<Self>) {
    let busy = self.picks.iter().filter(|pick| pick.looking.is_some());
    let free = LOOKS.saturating_sub(busy.count());
    let next = self.picks.iter_mut().filter(|pick| pick.stale);
    for pick in next.take(free) {
      pick.stale = false;
      pick.cancel = Cancel::default();
      let (mole, app, cancel) = (self.mole.clone(), pick.app.clone(), pick.cancel.clone());
      let path = app.path.clone();
      let plan = cx.background_executor().spawn(async move {
        let target = Target {
          app: &app,
          home: &page::home(),
        };
        uninstall::plan(&mole, target, &cancel)
      });
      pick.looking = Some(cx.spawn(async move |this, cx| {
        let plan = plan.await;
        let _ = this.update(cx, |this, cx| {
          if let Some(pick) = this.picks.iter_mut().find(|pick| pick.app.path == path) {
            pick.looking = None;
            pick.plan = Load::from_result(plan);
            if let Load::Ready(plan) = &pick.plan {
              for (path, goes) in plan.personal() {
                // A choice made before the plan was read again still holds.
                this.goes.entry(path.to_path_buf()).or_insert(goes);
              }
            }
          }
          this.look(cx);
        });
      }));
    }
    cx.notify();
  }

  /// The apps picked with what goes with each, once all is known and up to date.
  fn ready(&self) -> Option<Vec<(App, Plan)>> {
    if self.picks.is_empty() || self.is_checking() {
      return None;
    }
    let ready = |pick: &Pick| Some((pick.app.clone(), self.chosen(pick.plan.ready()?)));
    self.picks.iter().map(ready).collect()
  }

  /// Removes the apps picked one after another, as their plans on screen say.
  fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if !self.asking || self.removal.is_some() {
      return;
    }
    let Some(apps) = self.ready() else {
      return;
    };
    let Some(cancel) = job::begin(cx) else {
      return;
    };
    self.asking = false;
    self.done = None;
    self.reviews.clear();
    self.problems.clear();
    let (events, incoming) = async_channel::unbounded();
    let run = {
      let (mole, apps, cancel) = (self.mole.clone(), apps.clone(), cancel.clone());
      cx.background_executor().spawn(async move {
        remove_all(&mole, &apps, &cancel, &events);
      })
    };
    let mole = self.mole.clone();
    let task = cx.spawn(async move |this, cx| {
      while let Ok(event) = incoming.recv().await {
        let _ = this.update(cx, |this, cx| this.hear(event, cx));
      }
      run.await;
      let _ = this.update(cx, |this, cx| {
        if let Some(removal) = &mut this.removal {
          removal.refreshing = true;
        }
        cx.notify();
      });
      let apps = cx.background_executor().spawn(async move { list(&mole) });
      let apps = apps.await;
      let _ = this.update(cx, |this, cx| this.finish(apps, cx));
    });
    let items = apps.into_iter().map(|(app, plan)| Item {
      app,
      plan,
      stage: Stage::Waiting,
    });
    let stop = cx.focus_handle();
    stop.focus(window, cx);
    self.removal = Some(Removal {
      cancel,
      items: items.collect(),
      refreshing: false,
      stop,
      _task: task,
    });
    cx.notify();
  }

  fn hear(&mut self, event: Event, cx: &mut Context<Self>) {
    let Some(removal) = &mut self.removal else {
      return;
    };
    match event {
      Event::Step(ix, step) => removal.items[ix].stage = Stage::Working(step.into()),
      Event::Ended(ix, result) => {
        removal.items[ix].stage = match result {
          Ok(notes) => Stage::Done(notes),
          Err(error @ mole::Error::Stranded(_)) => Stage::Failed(error.to_string()),
          Err(_) if removal.cancel.is_cancelled() => {
            Stage::Failed("Canceled. Some files may already have been removed.".into())
          }
          Err(mole::Error::Changed) => Stage::Changed,
          Err(error) => Stage::Failed(error.to_string()),
        };
      }
    }
    cx.notify();
  }

  fn stop(&mut self, cx: &mut Context<Self>) {
    if let Some(removal) = &mut self.removal {
      removal.cancel.cancel();
      cx.notify();
    }
  }

  /// Ends the removal, with the apps read after it, and says how it went.
  fn finish(&mut self, apps: Result<Vec<App>, mole::Error>, cx: &mut Context<Self>) {
    let Some(removal) = self.removal.take() else {
      return;
    };
    job::finish(cx);
    let mut done = Vec::new();
    let mut notes = Vec::new();
    let mut changed = Vec::new();
    for item in removal.items {
      let name = &item.app.name;
      match item.stage {
        Stage::Done(said) => {
          notes.extend(said.into_iter().map(|line| format!("{name}: {line}")));
          self.picks.retain(|pick| pick.app.path != item.app.path);
          if let Load::Ready(apps) = &mut self.apps {
            // In case they could not be read again.
            apps.retain(|app| app.path != item.app.path);
          }
          done.push((name.clone(), item.plan.homebrew));
        }
        Stage::Failed(problem) => self
          .problems
          .push(format!("Unable to uninstall {name}. {problem}").into()),
        Stage::Changed => changed.push(name.clone()),
        // It was stopped before its turn, and stays picked.
        Stage::Waiting | Stage::Working(_) => {}
      }
    }
    // An app may share files with another one, which Mole keeps until the other is gone.
    let since = if done.is_empty() {
      "after the preview"
    } else {
      "after other apps were removed"
    };
    self.reviews = changed
      .iter()
      .map(|name| {
        format!(
          "{name} was not uninstalled because its associated files changed {since}. Review the \
           updated list, then select Uninstall."
        )
        .into()
      })
      .collect();
    let mut text = match done.as_slice() {
      [] => None,
      [(name, true)] => Some(format!(
        "{name} was uninstalled by Homebrew, which may also remove dependencies that are no longer \
         needed. The associated files were moved to the Trash."
      )),
      [(name, false)] => Some(format!(
        "{name} was moved to the Trash. Empty the Trash to reclaim the space."
      )),
      _ => {
        let mut text = format!(
          "{} apps were uninstalled. Empty the Trash to reclaim the space.",
          done.len()
        );
        if done.iter().any(|(_, homebrew)| *homebrew) {
          text.push_str(
            " Apps installed with Homebrew were permanently deleted, and Homebrew may also remove \
             dependencies that are no longer needed.",
          );
        }
        Some(text)
      }
    };
    if let Some(text) = &mut text {
      for line in notes {
        text.push_str(&format!("\n{line}"));
      }
    }
    self.done = text.map(Into::into);
    self.take_apps(apps, cx);
  }

  /// The dialog's list of apps, with what goes with each or how far it is.
  fn summary<'a>(
    apps: impl Iterator<Item = (&'a App, &'a Plan, Option<&'a Stage>)>,
    icons: &AppIcons,
    colors: Colors,
  ) -> impl IntoElement {
    div()
      .id("summary")
      .max_h(px(SUMMARY_HEIGHT))
      .overflow_y_scroll()
      .flex()
      .flex_col()
      .gap_3()
      .children(apps.map(|(app, plan, stage)| {
        let state = match stage {
          None => note(app.size.clone(), colors),
          Some(Stage::Waiting) => note("Waiting", colors),
          Some(Stage::Working(_)) => note("In progress", colors),
          Some(Stage::Done(_)) => note("Removed", colors).text_color(colors.status_done),
          Some(Stage::Changed) => note("Review required", colors),
          Some(Stage::Failed(_)) => note("Failed", colors).text_color(colors.status_blocked),
        };
        let about = match stage {
          Some(Stage::Working(step)) => format!("{step}…"),
          Some(Stage::Changed) => "The associated files changed.".to_owned(),
          Some(Stage::Failed(problem)) => problem.clone(),
          _ => describe(plan),
        };
        let text = div()
          .flex_1()
          .min_w_0()
          .flex()
          .flex_col()
          .child(
            div()
              .flex()
              .justify_between()
              .gap_4()
              .child(div().min_w_0().truncate().child(app.name.clone()))
              .child(state.flex_none()),
          )
          .child(note(about, colors));
        div()
          .flex_none()
          .flex()
          .gap_2()
          .child(installed_app_icon(
            icons.get(&app.path),
            SECTION_ICON,
            colors,
          ))
          .child(text)
      }))
  }

  /// The question before removing the apps picked.
  fn question(
    apps: &[(App, Plan)],
    icons: &AppIcons,
    colors: Colors,
    cx: &mut Context<Self>,
  ) -> AlertDialog {
    let title = match apps {
      [(app, _)] => format!("Uninstall {}?", app.name),
      _ => format!("Uninstall {} apps?", apps.len()),
    };
    let summary = apps.iter().map(|(app, plan)| (app, plan, None));
    let mut dialog = AlertDialog::new(
      "confirm-uninstall",
      title,
      "The following items will be moved to the Trash.",
      "Uninstall",
      cx.listener(|this, _, _, cx| {
        this.asking = false;
        cx.notify();
      }),
      cx.listener(|this, _, window, cx| this.remove(window, cx)),
    )
    .content(Self::summary(summary, icons, colors))
    .danger();
    if apps.iter().any(|(_, plan)| plan.homebrew) {
      dialog = dialog.warning(
        "Apps installed with Homebrew will be permanently deleted. They can't be recovered from \
         the Trash. Homebrew may also permanently delete dependencies that are no longer needed.",
      );
    }
    if apps.iter().any(|(_, plan)| plan.open) {
      dialog = dialog.warning("Running apps will be closed. Save your work before continuing.");
    }
    dialog
  }

  /// The dialog while a removal runs. Nothing closes it but the end of the removal.
  fn progress(
    removal: &Removal,
    icons: &AppIcons,
    colors: Colors,
    window: &Window,
    cx: &mut Context<Self>,
  ) -> impl IntoElement {
    let title = match removal.items.as_slice() {
      [item] => format!("Uninstalling {}", item.app.name),
      items => format!("Uninstalling {} apps", items.len()),
    };
    let stopping = removal.cancel.is_cancelled();
    let items = removal.items.iter();
    let items = items.map(|item| (&item.app, &item.plan, Some(&item.stage)));
    let summary = Self::summary(items, icons, colors).into_any_element();
    let ended = |item: &&Item| {
      matches!(
        item.stage,
        Stage::Done(_) | Stage::Changed | Stage::Failed(_)
      )
    };
    // The system's dialog can't be closed for the person, and what runs as the administrator ends
    // by itself.
    let asking = |item: &Item| matches!(&item.stage, Stage::Working(step) if step == ASKING);
    let status = if removal.refreshing {
      "Refreshing the list of apps…".to_owned()
    } else if stopping {
      if removal.items.iter().any(asking) {
        "Stopping. Close the administrator dialog to continue.".to_owned()
      } else {
        "Stopping after the current step…".to_owned()
      }
    } else {
      let ended = removal.items.iter().filter(ended).count();
      format!("{ended} of {} completed", removal.items.len())
    };
    let content = vec![summary, note(status, colors).into_any_element()];
    let stop = Button::new("stop", "Stop", ButtonVariant::Secondary)
      .track_focus(&removal.stop)
      .disabled(stopping || removal.refreshing)
      .on_click(cx.listener(|this, _, _, cx| this.stop(cx)));
    let card = dialog_card(
      title,
      content,
      Vec::new(),
      vec![stop.into_any_element()],
      colors,
    );
    over_window(dialog_layer("removal", card, window))
  }

  /// Reads the icons of `apps`, which are in view, and of the ones picked.
  fn show_icons(&mut self, apps: &[App], cx: &mut Context<Self>) {
    let picked = self.picks.iter().map(|pick| &pick.app);
    let paths = apps.iter().chain(picked).map(|app| app.path.clone());
    self.icons.show(paths, cx);
  }

  fn row(&self, app: App, colors: Colors, cx: &mut Context<Self>) -> Div {
    let picked = self.picks.iter().any(|pick| pick.app.path == app.path);
    let id = SharedString::from(app.path.display().to_string());
    let row = list_row(id, RowSize::Regular, picked, colors)
      .child(checkbox(picked, colors))
      .child(installed_app_icon(
        self.icons.get(&app.path),
        ROW_ICON,
        colors,
      ))
      .child(div().flex_1().min_w_0().truncate().child(app.name.clone()))
      .child(note(app.size.clone(), colors).flex_none())
      .on_click(cx.listener(move |this, _, _, cx| this.pick(app.clone(), cx)));
    // The list has no room between its rows.
    div().w_full().pb_0p5().child(row)
  }

  /// The apps picked, with what goes with each.
  fn details(&self, colors: Colors, cx: &mut Context<Self>) -> Div {
    let done = self.done.clone().map(|done| note(done, colors).flex_none());
    let reviews = self.reviews.iter();
    let reviews = reviews.map(|text| warning(text.clone(), colors).flex_none());
    let problems = self.problems.iter();
    let problems = problems.map(|problem| banner(problem.clone(), colors).flex_none());
    let side = div()
      .flex_1()
      .min_w_0()
      .min_h_0()
      .flex()
      .flex_col()
      .gap_4()
      .children(done)
      .children(reviews)
      .children(problems);
    if self.picks.is_empty() {
      return side.child(message(
        "Select one or more apps to review their associated files.",
        colors,
      ));
    }
    let title = match self.picks.as_slice() {
      [_] => "1 app selected".to_owned(),
      picks => format!("{} apps selected", picks.len()),
    };
    let first = |pick: &Pick| pick.plan.is_loading();
    let label = if self.picks.iter().any(first) {
      "Analyzing…"
    } else if self.is_checking() {
      REFRESHING
    } else {
      "Uninstall"
    };
    let button = Button::new("uninstall", label, ButtonVariant::Primary)
      .sized_for(REFRESHING)
      .disabled(self.ready().is_none() || job::is_running(cx))
      .on_click(cx.listener(|this, _, _, cx| {
        this.asking = true;
        this.done = None;
        this.reviews.clear();
        this.problems.clear();
        cx.notify();
      }));
    let apps = scroll("plans").gap_6().children(
      self
        .picks
        .iter()
        .enumerate()
        .map(|(ix, pick)| self.section(ix, pick, colors, cx)),
    );
    side
      .child(
        div()
          .flex_none()
          .flex()
          .items_center()
          .justify_between()
          .gap_4()
          .min_h(px(CONTROL_HEIGHT))
          .child(heading(title).min_w_0().truncate())
          .child(button),
      )
      .child(apps)
  }

  /// One app picked, with what goes with it.
  fn section(&self, ix: usize, pick: &Pick, colors: Colors, cx: &mut Context<Self>) -> Div {
    let section = div().flex_none().flex().flex_col().gap_4().child(
      div()
        .flex()
        .items_center()
        .gap_2()
        .child(installed_app_icon(
          self.icons.get(&pick.app.path),
          SECTION_ICON,
          colors,
        ))
        .child(heading(pick.app.name.clone()).min_w_0().truncate()),
    );
    match &pick.plan {
      Load::Idle | Load::Loading => section.child(note("Analyzing associated files…", colors)),
      Load::Failed(problem) => section.child(banner(problem.clone(), colors)),
      Load::Ready(plan) => section.child(self.listing(ix, plan, colors, cx)),
    }
  }

  fn listing(&self, app: usize, plan: &Plan, colors: Colors, cx: &mut Context<Self>) -> Div {
    let group = |name: &'static str| {
      div()
        .flex_none()
        .flex()
        .flex_col()
        .child(group_label(name, colors).pb_1())
    };
    let fixed = |name: &'static str, paths: &[PathBuf], goes: bool| {
      (!paths.is_empty()).then(|| {
        group(name).children(paths.iter().map(|path| {
          file_row(goes, short_path(path), colors)
            .opacity(BUSY_OPACITY)
            .into_any_element()
        }))
      })
    };
    let personal: Vec<PathBuf> = plan
      .personal()
      .map(|(path, _)| path.to_path_buf())
      .collect();
    let row =
      |id: usize, paths: Vec<PathBuf>, label: String, cx: &mut Context<Self>| -> Stateful<Div> {
        let mark = Mark::of_all(paths.iter().map(|path| self.goes(path)));
        // With only some marked, a click marks the rest.
        let goes = mark != Mark::On;
        file_row(mark, label, colors)
          .id(SharedString::from(format!("data-{app}-{id}")))
          .cursor_pointer()
          .hover(|row| row.bg(colors.surface_hover))
          .on_click(cx.listener(move |this, _, _, cx| this.mark(paths.clone(), goes, cx)))
      };
    let data = (!personal.is_empty()).then(|| {
      let all = (personal.len() > 1).then(|| row(0, personal.clone(), "Select all".into(), cx));
      let rows: Vec<_> = personal
        .iter()
        .enumerate()
        .map(|(ix, path)| row(ix + 1, vec![path.clone()], short_path(path), cx))
        .collect();
      group("User data")
        .children((!plan.kept.is_empty()).then(|| {
          note(
            "Items not selected by default may be shared with other apps or contain important data.",
            colors,
          )
          .pb_1()
        }))
        .children(all)
        .children(rows)
    });
    div()
      .flex()
      .flex_col()
      .gap_4()
      .children(
        plan
          .warnings
          .iter()
          .map(|text| warning(text.clone(), colors).flex_none()),
      )
      .children(fixed("App and related files", &plan.files, true))
      .children(fixed("System files", &plan.system, true))
      .children(data)
      .children(fixed(
        "System files that will be kept",
        &plan.kept_system,
        false,
      ))
  }
}

/// Removes `apps` one after another. One that fails doesn't keep the others from going; a stop
/// does. The administrator is asked for once at most, and what they allowed ends with this.
fn remove_all(
  mole: &Mole,
  apps: &[(App, Plan)],
  cancel: &Cancel,
  events: &async_channel::Sender<Event>,
) {
  let mut gone = Vec::new();
  let mut access = Access::default();
  for (ix, (app, plan)) in apps.iter().enumerate() {
    if cancel.is_cancelled() {
      return;
    }
    // Nobody listens once the screen is gone; the removal still has to end well.
    let _ = events.try_send(Event::Step(ix, "Verifying".into()));
    let mut administrator = Asking {
      access: &mut access,
      cancel,
      ix,
      events,
    };
    let mut last = String::new();
    let result = uninstall::remove(
      mole,
      Target {
        app,
        home: &page::home(),
      },
      &plan.without(&gone),
      cancel,
      &mut administrator,
      |step| {
        if step != last {
          last = step.to_owned();
          let _ = events.try_send(Event::Step(ix, last.clone()));
        }
      },
    );
    if result.is_ok() {
      // Mole may leave some of it, and says so in its notes.
      let is_gone = |path: &&PathBuf| {
        let about = path.symlink_metadata();
        about.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
      };
      gone.extend(plan.going().filter(is_gone).cloned());
    }
    let _ = events.try_send(Event::Ended(ix, result));
  }
}

/// Whether the person let nir act as the administrator.
#[derive(Default)]
enum Access {
  #[default]
  NotAsked,
  Denied,
  Allowed(Administrator),
}

/// Asks for it when an app first needs it, and tells the screen meanwhile.
struct Asking<'a> {
  access: &'a mut Access,
  cancel: &'a Cancel,
  ix: usize,
  events: &'a async_channel::Sender<Event>,
}

impl uninstall::Administrator for Asking<'_> {
  fn allow(&mut self) -> bool {
    if self.cancel.is_cancelled() {
      return false;
    }
    if matches!(self.access, Access::NotAsked) {
      let _ = self.events.try_send(Event::Step(self.ix, ASKING.into()));
      *self.access = match Administrator::ask() {
        Ok(Some(administrator)) => Access::Allowed(administrator),
        Ok(None) | Err(_) => Access::Denied,
      };
      // The dialog is closed, and Mole may take a while to say what comes next.
      let _ = self
        .events
        .try_send(Event::Step(self.ix, "Uninstalling".into()));
    }
    matches!(self.access, Access::Allowed(_))
  }

  fn run(&mut self, command: &[&str]) -> std::io::Result<(i32, String)> {
    match self.access {
      Access::Allowed(administrator) => administrator.run(command),
      _ => Err(std::io::ErrorKind::PermissionDenied.into()),
    }
  }
}

/// What goes with an app, in a few words.
fn describe(plan: &Plan) -> String {
  let count = |count: usize, one: &str, many: &str| match count {
    0 => None,
    1 => Some(format!("1 {one}")),
    count => Some(format!("{count} {many}")),
  };
  // The first file is the app.
  let related = plan.files.len().saturating_sub(1) + plan.system.len();
  let parts = [
    Some("App".to_owned()),
    count(related, "related file", "related files"),
    count(plan.data.len(), "user data item", "user data items"),
  ];
  parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// A text field in the colors of the screen.
fn field(
  window: &Window,
  cx: &mut Context<Uninstall>,
  with: impl FnOnce(TextField) -> TextField,
) -> Entity<TextField> {
  let colors = Colors::active(cx);
  let family = window.text_style().font_family;
  cx.new(|cx| {
    with(TextField::new(
      "",
      family,
      TextFieldColors {
        text: colors.text,
        selection: colors.selection,
        cursor: colors.text,
      },
      cx,
    ))
  })
}

/// A file with its mark. The path wraps: all of it has to be seen before it goes.
fn file_row(mark: impl Into<Mark>, label: String, colors: Colors) -> Div {
  div()
    .flex()
    .items_center()
    .gap_2()
    .px_2()
    .py_1()
    .rounded(px(RADIUS_SM))
    .child(checkbox(mark, colors))
    .child(note(label, colors).flex_1().min_w_0())
}

impl Render for Uninstall {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let colors = Colors::active(cx);
    let scanning = self.scan.is_some();
    let label = if scanning { REFRESHING } else { "Rescan" };
    let rescan = Button::new("rescan", label, ButtonVariant::Secondary)
      .sized_for(REFRESHING)
      .disabled(scanning)
      .on_click(cx.listener(|this, _, _, cx| this.scan(cx)));
    let actions = vec![rescan.into_any_element()];
    let content = match &self.apps {
      Load::Idle | Load::Loading => message("Loading apps…", colors).into_any_element(),
      Load::Failed(problem) => banner(problem.clone(), colors).into_any_element(),
      Load::Ready(apps) => {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let focused = self.search.read(cx).is_focused(window);
        let shown: Vec<App> = apps
          .iter()
          .filter(|app| app.name.to_lowercase().contains(&query))
          .cloned()
          .collect();
        let rows = uniform_list(
          "apps",
          shown.len(),
          cx.processor(move |this, range: Range<usize>, _, cx| {
            let apps = &shown[range];
            this.show_icons(apps, cx);
            apps
              .iter()
              .map(|app| this.row(app.clone(), colors, cx))
              .collect()
          }),
        );
        let panes = div()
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
              .child(rows.flex_1().min_h_0()),
          )
          .child(self.details(colors, cx));
        let problem = self.scan_problem.clone();
        div()
          .flex_1()
          .min_h_0()
          .flex()
          .flex_col()
          .gap_4()
          .children(problem.map(|problem| banner(problem, colors).flex_none()))
          .child(panes)
          .into_any_element()
      }
    };
    let dialog = if let Some(removal) = &self.removal {
      Some(Self::progress(removal, &self.icons, colors, window, cx).into_any_element())
    } else if self.asking {
      let apps = self.ready();
      apps.map(|apps| Self::question(&apps, &self.icons, colors, cx).into_any_element())
    } else {
      None
    };
    page(
      "Uninstall",
      "Remove apps and their associated files.",
      actions,
      content,
      colors,
    )
    .children(dialog)
  }
}
