//! Uninstalling: the installed apps, and what goes with the one picked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use gpui::{
  AnyElement, Context, Div, Entity, IntoElement, Render, SharedString, Stateful, Subscription,
  Task, Window, div, prelude::*, px,
};
use mole::command::{Cancel, Mole};
use mole::uninstall::{self, App, Plan, Target};
use ui::button::{Button, ButtonVariant};
use ui::card::banner;
use ui::checkbox::{Mark, checkbox};
use ui::colors::Colors;
use ui::row::{RowSize, list_row};
use ui::text::{group_label, heading, note, warning};
use ui::text_field::{FieldEvent, TextField, TextFieldColors, field_frame};
use ui::tokens::{CONTROL_HEIGHT, ControlSize, RADIUS_SM};

use crate::job;
use crate::page::{self, Load, confirm, message, page, scroll, short_path};

const LIST_WIDTH: f32 = 280.0;
const PASSWORD_WIDTH: f32 = 220.0;
/// How what is about to be replaced, or can't be used now, is drawn.
const BUSY_OPACITY: f32 = 0.5;

/// What a removal tells the screen while it runs.
enum Event {
  Step(String),
  /// It needs the administrator password. Dropping the sender stops the removal.
  Password {
    again: bool,
    reply: mpsc::Sender<String>,
  },
}

/// The question for the administrator password.
struct Password {
  field: Entity<TextField>,
  again: bool,
  reply: mpsc::Sender<String>,
  _events: Subscription,
}

/// The removal going on.
struct Removal {
  cancel: Cancel,
  step: SharedString,
  password: Option<Password>,
  _task: Task<()>,
}

pub(crate) struct Uninstall {
  mole: Mole,
  search: Entity<TextField>,
  apps: Load<Vec<App>>,
  /// Why the last scan failed, when there is an earlier list to keep showing.
  scan_problem: Option<SharedString>,
  picked: Option<App>,
  /// What Mole would do by itself. [`Uninstall::chosen`] has what the person chose.
  plan: Load<Plan>,
  /// Whether each of the person's files in the app picked goes. It starts as Mole has it.
  goes: HashMap<PathBuf, bool>,
  asking: bool,
  removal: Option<Removal>,
  /// How the last removal ended.
  result: Option<Result<SharedString, SharedString>>,
  /// Stops the plan being made when another app is picked.
  cancel: Cancel,
  /// The scan for apps going on. A list from an earlier one stays on screen meanwhile.
  scan: Option<Task<()>>,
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
      .placeholder("Search apps")
    });
    cx.observe(&search, |_, _, cx| cx.notify()).detach();
    let mut this = Self {
      mole,
      search,
      apps: Load::Idle,
      scan_problem: None,
      picked: None,
      plan: Load::Idle,
      goes: HashMap::new(),
      asking: false,
      removal: None,
      result: None,
      cancel: Cancel::default(),
      scan: None,
      planning: None,
    };
    this.scan(cx);
    this
  }

  /// Reads the installed apps: once when nir starts, and again when asked to.
  fn scan(&mut self, cx: &mut Context<Self>) {
    if self.scan.is_some() || self.removal.is_some() {
      return;
    }
    if self.apps.ready().is_none() {
      self.apps = Load::Loading;
    }
    let mole = self.mole.clone();
    let apps = cx.background_executor().spawn(async move {
      uninstall::list(&mole).map(|mut apps| {
        apps.sort_by_key(|app| app.name.to_lowercase());
        apps
      })
    });
    self.scan = Some(cx.spawn(async move |this, cx| {
      let apps = apps.await;
      // The window may have closed meanwhile.
      let _ = this.update(cx, |this, cx| {
        this.scan = None;
        this.scan_problem = None;
        match apps {
          Err(error) if this.apps.ready().is_some() => {
            this.scan_problem = Some(format!("Couldn't rescan. {error}").into());
          }
          apps => this.apps = Load::from_result(apps),
        }
        let gone = this.removal.is_none()
          && this.picked.as_ref().is_some_and(|picked| {
            let apps = this.apps.ready();
            !apps.is_some_and(|apps| apps.iter().any(|app| app.path == picked.path))
          });
        if gone {
          this.cancel.cancel();
          this.picked = None;
          this.asking = false;
        }
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn pick(&mut self, app: App, cx: &mut Context<Self>) {
    if self.removal.is_some() {
      return;
    }
    self.result = None;
    self.picked = Some(app);
    self.plan = Load::Idle;
    self.goes.clear();
    self.look(cx);
  }

  /// The plan on screen, with the person's choices.
  fn chosen(&self) -> Option<Plan> {
    let goes = |path: &Path| self.goes.get(path).copied().unwrap_or_default();
    self.plan.ready().map(|plan| plan.choose(goes))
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

  /// Asks what removing the app picked would do.
  fn look(&mut self, cx: &mut Context<Self>) {
    let Some(app) = self.picked.clone() else {
      return;
    };
    self.cancel.cancel();
    self.cancel = Cancel::default();
    self.asking = false;
    self.plan = Load::Loading;
    let (mole, cancel) = (self.mole.clone(), self.cancel.clone());
    let plan = cx.background_executor().spawn(async move {
      let target = Target {
        app: &app,
        home: &page::home(),
      };
      uninstall::plan(&mole, target, &cancel)
    });
    self.planning = Some(cx.spawn(async move |this, cx| {
      let plan = plan.await;
      let _ = this.update(cx, |this, cx| {
        this.plan = Load::from_result(plan);
        if let Load::Ready(plan) = &this.plan {
          for (path, goes) in plan.personal() {
            // A choice made before the plan was read again still holds.
            this.goes.entry(path.to_path_buf()).or_insert(goes);
          }
        }
        cx.notify();
      });
    }));
    cx.notify();
  }

  /// Removes the app picked, as the plan on screen says.
  fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let (Some(app), Some(plan)) = (self.picked.clone(), self.chosen()) else {
      return;
    };
    if !self.asking || self.removal.is_some() {
      return;
    }
    let Some(cancel) = job::begin(cx) else {
      return;
    };
    self.asking = false;
    self.result = None;
    let homebrew = plan.homebrew;
    let (events, incoming) = async_channel::unbounded();
    let run = {
      let (mole, app, cancel) = (self.mole.clone(), app.clone(), cancel.clone());
      cx.background_executor().spawn(async move {
        let mut last = String::new();
        uninstall::remove(
          &mole,
          Target {
            app: &app,
            home: &page::home(),
          },
          &plan,
          &cancel,
          |again| {
            let (reply, answer) = mpsc::channel();
            events.try_send(Event::Password { again, reply }).ok()?;
            answer.recv().ok()
          },
          |step| {
            if step != last {
              last = step.to_owned();
              // Nobody listens once the screen is gone; the removal still has to end well.
              let _ = events.try_send(Event::Step(last.clone()));
            }
          },
        )
      })
    };
    let task = cx.spawn_in(window, async move |this, cx| {
      while let Ok(event) = incoming.recv().await {
        let _ = this.update_in(cx, |this, window, cx| this.hear(event, window, cx));
      }
      let result = run.await;
      let _ = this.update(cx, |this, cx| this.finish(app, homebrew, result, cx));
    });
    self.removal = Some(Removal {
      cancel,
      step: "Checking the app again".into(),
      password: None,
      _task: task,
    });
    cx.notify();
  }

  fn hear(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
    let Some(removal) = &mut self.removal else {
      return;
    };
    match event {
      Event::Step(step) => removal.step = step.into(),
      Event::Password { again, reply } => {
        let colors = Colors::active(cx);
        let family = window.text_style().font_family;
        let field = cx.new(|cx| {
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
          .hidden()
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        let events = cx.subscribe(&field, |this, _, event, cx| match event {
          FieldEvent::Submit(_) => this.send_password(cx),
          FieldEvent::Cancel => this.stop(cx),
        });
        removal.password = Some(Password {
          field,
          again,
          reply,
          _events: events,
        });
      }
    }
    cx.notify();
  }

  fn send_password(&mut self, cx: &mut Context<Self>) {
    let Some(removal) = &mut self.removal else {
      return;
    };
    if let Some(password) = removal.password.take() {
      let text = password.field.read(cx).text().to_owned();
      if text.is_empty() {
        removal.password = Some(password);
        return;
      }
      // The removal may have ended meanwhile, and then says why by itself.
      let _ = password.reply.send(text);
      removal.step = "Checking the password".into();
    }
    cx.notify();
  }

  fn stop(&mut self, cx: &mut Context<Self>) {
    if let Some(removal) = &mut self.removal {
      removal.cancel.cancel();
      removal.password = None;
      removal.step = "Stopping".into();
      cx.notify();
    }
  }

  fn finish(
    &mut self,
    app: App,
    homebrew: bool,
    result: Result<Vec<String>, mole::Error>,
    cx: &mut Context<Self>,
  ) {
    let stopped = self
      .removal
      .take()
      .is_some_and(|removal| removal.cancel.is_cancelled());
    job::finish(cx);
    match result {
      Ok(notes) => {
        let mut text = if homebrew {
          format!(
            "Homebrew deleted {}. Its other files are in the Trash.",
            app.name
          )
        } else {
          format!("{} is in the Trash. Empty it to free the space.", app.name)
        };
        for line in notes {
          text.push_str(&format!("\n{line}"));
        }
        self.result = Some(Ok(text.into()));
        self.picked = None;
        self.plan = Load::Idle;
        if let Load::Ready(apps) = &mut self.apps {
          apps.retain(|other| other.path != app.path);
        }
        // A scan that began before the app went would bring it back.
        if self.scan.take().is_some() {
          self.scan(cx);
        }
      }
      Err(error) => {
        self.result = Some(Err(if stopped {
          "Stopped. If the removal had started, part of the app may already be gone.".into()
        } else {
          error.to_string().into()
        }));
        // What is on screen may no longer be true.
        self.look(cx);
      }
    }
    cx.notify();
  }

  /// What is shown while a removal runs.
  fn progress(
    removal: &Removal,
    colors: Colors,
    window: &Window,
    cx: &mut Context<Self>,
  ) -> AnyElement {
    let Some(password) = &removal.password else {
      return note(format!("{}…", removal.step), colors).into_any_element();
    };
    let focused = password.field.read(cx).is_focused(window);
    div()
      .flex_none()
      .flex()
      .flex_col()
      .gap_2()
      .child(if password.again {
        warning("That password didn't work. Try again.", colors)
      } else {
        note(
          "Removing this app needs your administrator password. nir doesn't save it.",
          colors,
        )
      })
      .child(
        div()
          .flex()
          .gap_2()
          .child(
            field_frame("password", ControlSize::Base, focused, colors)
              .w(px(PASSWORD_WIDTH))
              .child(password.field.clone()),
          )
          .child(
            Button::new("send-password", "Continue", ButtonVariant::Primary)
              .on_click(cx.listener(|this, _, _, cx| this.send_password(cx))),
          ),
      )
      .into_any_element()
  }

  fn details(&self, colors: Colors, window: &Window, cx: &mut Context<Self>) -> AnyElement {
    let result = self.result.as_ref().map(|result| match result {
      Ok(done) => note(done.clone(), colors).into_any_element(),
      Err(problem) => banner(problem.clone(), colors).into_any_element(),
    });
    let Some(app) = &self.picked else {
      return div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_4()
        .children(result)
        .child(message(
          "Pick an app to see what would be removed with it.",
          colors,
        ))
        .into_any_element();
    };
    let idle = self.removal.is_none();
    let ready = self.plan.ready();
    let action = if !idle {
      Some(
        Button::new("stop", "Stop", ButtonVariant::Secondary)
          .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
      )
    } else if ready.is_some() && !self.asking && !job::is_running(cx) {
      Some(
        Button::new("uninstall", "Uninstall…", ButtonVariant::Primary).on_click(cx.listener(
          |this, _, _, cx| {
            this.asking = true;
            this.result = None;
            cx.notify();
          },
        )),
      )
    } else {
      None
    };
    let question = ready.filter(|_| self.asking).map(|plan| {
      let mut text = if plan.homebrew {
        format!(
          "Homebrew deletes {} for good: you can't get it back from the Trash. The other files \
           marked go to the Trash.",
          app.name
        )
      } else {
        format!("{} and everything marked go to the Trash.", app.name)
      };
      if plan.open {
        text.push_str(" The app is open and will be closed: save your work in it first.");
      }
      confirm(
        text,
        "Uninstall now",
        cx.listener(|this, _, _, cx| {
          this.asking = false;
          cx.notify();
        }),
        cx.listener(|this, _, window, cx| this.remove(window, cx)),
        colors,
      )
    });
    let progress = self
      .removal
      .as_ref()
      .map(|removal| Self::progress(removal, colors, window, cx));
    let plan = match &self.plan {
      Load::Idle | Load::Loading => {
        message("Checking what this app leaves behind…", colors).into_any_element()
      }
      Load::Failed(problem) => banner(problem.clone(), colors).into_any_element(),
      Load::Ready(plan) => self.listing(plan, colors, cx).into_any_element(),
    };
    div()
      .flex_1()
      .min_w_0()
      .min_h_0()
      .flex()
      .flex_col()
      .gap_4()
      .child(
        div()
          .flex_none()
          .flex()
          .items_center()
          .justify_between()
          .gap_4()
          // As tall as its button, which comes and goes.
          .min_h(px(CONTROL_HEIGHT))
          .child(heading(app.name.clone()).min_w_0().truncate())
          .children(action),
      )
      .children(result)
      .children(question)
      .children(progress)
      .child(plan)
      .into_any_element()
  }

  fn listing(&self, plan: &Plan, colors: Colors, cx: &mut Context<Self>) -> Stateful<Div> {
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
    let marked = |path: &Path| self.goes.get(path).copied().unwrap_or_default();
    let personal: Vec<PathBuf> = plan
      .personal()
      .map(|(path, _)| path.to_path_buf())
      .collect();
    let locked = self.removal.is_some();
    let row = |id: usize, paths: Vec<PathBuf>, label: String, cx: &mut Context<Self>| {
      let mark = Mark::of_all(paths.iter().map(|path| marked(path)));
      // With only some marked, a click marks the rest.
      let goes = mark != Mark::On;
      let row = file_row(mark, label, colors).id(("data", id));
      if locked {
        row.opacity(BUSY_OPACITY)
      } else {
        row
          .cursor_pointer()
          .hover(|row| row.bg(colors.surface_hover))
          .on_click(cx.listener(move |this, _, _, cx| this.mark(paths.clone(), goes, cx)))
      }
    };
    let data = (!personal.is_empty()).then(|| {
      let all = (personal.len() > 1).then(|| row(0, personal.clone(), "All of it".into(), cx));
      let rows: Vec<_> = personal
        .iter()
        .enumerate()
        .map(|(ix, path)| row(ix + 1, vec![path.clone()], short_path(path), cx))
        .collect();
      group("Your data in the app")
        .children((!plan.kept.is_empty()).then(|| {
          note(
            "What starts unmarked may belong to other apps too, or hold things you'd miss.",
            colors,
          )
          .pb_1()
        }))
        .children(all)
        .children(rows)
    });
    scroll("plan")
      .children(
        plan
          .warnings
          .iter()
          .map(|text| warning(text.clone(), colors).flex_none()),
      )
      .children(fixed("Goes with the app", &plan.files, true))
      .children(fixed(
        "Goes with the app, from the system",
        &plan.system,
        true,
      ))
      .children(data)
      .children(fixed(
        "Stays: system files mo never removes",
        &plan.kept_system,
        false,
      ))
  }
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
    let rescan = Button::new("rescan", "Rescan", ButtonVariant::Secondary);
    // It keeps its place while it can't be used.
    let rescan = if scanning || self.removal.is_some() {
      div().opacity(BUSY_OPACITY).child(rescan)
    } else {
      div().child(rescan.on_click(cx.listener(|this, _, _, cx| this.scan(cx))))
    };
    let actions = vec![
      div()
        .flex()
        .items_center()
        .gap_3()
        .children((scanning && self.apps.ready().is_some()).then(|| note("Scanning…", colors)))
        .child(rescan)
        .into_any_element(),
    ];
    let content = match &self.apps {
      Load::Idle | Load::Loading => message("Reading your apps…", colors).into_any_element(),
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
              .child(scroll("apps").gap_0p5().children(rows)),
          )
          .child(self.details(colors, window, cx));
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
    page(
      "Uninstall",
      "Remove an app along with the files it leaves behind.",
      actions,
      content,
      colors,
    )
  }
}
