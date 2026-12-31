//! Projects: the build output and dependencies Mole finds, and moving the ones picked to the Trash.

use std::collections::HashSet;

use gpui::{Context, IntoElement, Render, SharedString, Task, Window, div, prelude::*};
use mole::command::{Cancel, Mole};
use mole::purge::{self, Artifact};
use mole::text::format_size;
use system::trash::Snapshot;
use ui::alert_dialog::AlertDialog;
use ui::button::{Button, ButtonVariant};
use ui::card::banner;
use ui::checkbox::checkbox;
use ui::colors::Colors;
use ui::row::{RowSize, list_row};
use ui::text::note;

use crate::job;
use crate::page::{self, Load, message, page, scroll, short_path};

/// An artifact, and how it was when Mole listed it.
struct Found {
  artifact: Artifact,
  snapshot: Snapshot,
}

pub(crate) struct Projects {
  mole: Mole,
  found: Load<Vec<Found>>,
  /// The rows picked, by their place in `found`.
  picked: HashSet<usize>,
  asking: bool,
  moving: bool,
  report: Option<Result<SharedString, SharedString>>,
  task: Option<Task<()>>,
}

impl Projects {
  pub(crate) fn new(mole: Mole) -> Self {
    Self {
      mole,
      found: Load::Idle,
      picked: HashSet::new(),
      asking: false,
      moving: false,
      report: None,
      task: None,
    }
  }

  fn look(&mut self, cx: &mut Context<Self>) {
    if self.found.is_loading() || self.moving {
      return;
    }
    self.report = None;
    self.search(cx);
  }

  fn search(&mut self, cx: &mut Context<Self>) {
    self.found = Load::Loading;
    self.picked.clear();
    self.asking = false;
    let mole = self.mole.clone();
    let found = cx.background_executor().spawn(async move {
      let home = page::home();
      let artifacts = purge::preview(&mole, &home, &Cancel::default())?;
      let found = artifacts.into_iter().filter_map(|artifact| {
        // One that can't be pinned down can't be removed safely, so it isn't offered.
        let snapshot = Snapshot::take(&artifact.path, &home).ok()?;
        Some(Found { artifact, snapshot })
      });
      Ok::<_, mole::Error>(found.collect())
    });
    self.task = Some(cx.spawn(async move |this, cx| {
      let found = found.await;
      // The window may have closed meanwhile.
      let _ = this.update(cx, |this, cx| {
        this.found = Load::from_result(found);
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn move_picked(&mut self, cx: &mut Context<Self>) {
    let Some(found) = self.found.ready().filter(|_| self.asking) else {
      return;
    };
    let snapshots: Vec<Snapshot> = found
      .iter()
      .enumerate()
      .filter(|(ix, _)| self.picked.contains(ix))
      .map(|(_, found)| found.snapshot.clone())
      .collect();
    let Some(cancel) = job::begin(cx) else {
      return;
    };
    self.asking = false;
    self.moving = true;
    let moved = cx.background_executor().spawn(async move {
      let home = page::home();
      let mut moved = 0;
      let mut problems = Vec::new();
      for snapshot in &snapshots {
        if cancel.is_cancelled() {
          break;
        }
        match snapshot.trash(&home) {
          Ok(()) => moved += 1,
          Err(error) => problems.push(format!("{}: {error}", short_path(snapshot.path()))),
        }
      }
      (moved, problems)
    });
    self.task = Some(cx.spawn(async move |this, cx| {
      let (moved, problems) = moved.await;
      let _ = this.update(cx, |this, cx| {
        this.moving = false;
        job::finish(cx);
        this.report = Some(if problems.is_empty() {
          Ok(
            format!("Folders moved to the Trash: {moved}. Empty the Trash to reclaim the space.")
              .into(),
          )
        } else {
          Err(
            format!(
              "Folders moved to the Trash: {moved}. Unable to move: {}",
              problems.join("; ")
            )
            .into(),
          )
        });
        this.search(cx);
      });
    }));
    cx.notify();
  }

  fn picked_size(&self) -> u64 {
    let found = self.found.ready().map_or(&[][..], Vec::as_slice);
    self
      .picked
      .iter()
      .filter_map(|ix| found.get(*ix)?.artifact.size)
      .sum()
  }
}

/// `count` folders, in words.
fn folders(count: usize) -> String {
  match count {
    1 => "1 folder".into(),
    count => format!("{count} folders"),
  }
}

impl Render for Projects {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let colors = Colors::active(cx);
    let mut actions = Vec::new();
    if !self.found.is_loading() && !self.moving {
      actions.push(
        Button::new(
          "look",
          "Scan",
          if self.picked.is_empty() {
            ButtonVariant::Primary
          } else {
            ButtonVariant::Secondary
          },
        )
        .on_click(cx.listener(|this, _, _, cx| this.look(cx)))
        .into_any_element(),
      );
      if !self.picked.is_empty() && !job::is_running(cx) {
        actions.push(
          Button::new("move", "Move to Trash", ButtonVariant::Primary)
            .on_click(cx.listener(|this, _, _, cx| {
              this.asking = true;
              cx.notify();
            }))
            .into_any_element(),
        );
      }
    }

    let list = match &self.found {
      Load::Idle => message(
        "Scan for dependencies, build output and caches that can be regenerated.",
        colors,
      )
      .into_any_element(),
      Load::Loading => message("Scanning your projects…", colors).into_any_element(),
      Load::Failed(problem) => banner(problem.clone(), colors).into_any_element(),
      Load::Ready(found) if found.is_empty() => {
        message("No removable folders found.", colors).into_any_element()
      }
      Load::Ready(found) => scroll("projects-list")
        .gap_0p5()
        .children(found.iter().enumerate().map(|(ix, found)| {
          let picked = self.picked.contains(&ix);
          let size = found
            .artifact
            .size
            .map_or("Size unavailable".into(), format_size);
          list_row(("artifact", ix), RowSize::Regular, picked, colors)
            .flex_none()
            .child(checkbox(picked, colors))
            .child(
              div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(short_path(&found.artifact.path)),
            )
            .child(note(size, colors).flex_none())
            .on_click(cx.listener(move |this, _, _, cx| {
              if this.moving {
                return;
              }
              // What was asked about no longer matches what is picked.
              this.asking = false;
              if !this.picked.remove(&ix) {
                this.picked.insert(ix);
              }
              cx.notify();
            }))
        }))
        .into_any_element(),
    };
    let summary = (!self.picked.is_empty()).then(|| {
      note(
        format!(
          "Selected: {} · {}",
          self.picked.len(),
          format_size(self.picked_size())
        ),
        colors,
      )
    });
    let content = div()
      .flex_1()
      .min_h_0()
      .flex()
      .flex_col()
      .gap_4()
      .children(self.report.as_ref().map(|report| match report {
        Ok(done) => note(done.clone(), colors),
        Err(problem) => banner(problem.clone(), colors),
      }))
      .when(self.asking, |content| {
        content.child(AlertDialog::new("confirm-projects", format!("Move {} to the Trash?", folders(self.picked.len())), "The affected projects will need to be reinstalled or rebuilt before you use them again.", "Move to Trash",
          cx.listener(|this, _, _, cx| {
            this.asking = false;
            cx.notify();
          }),
          cx.listener(|this, _, _, cx| this.move_picked(cx)),
        ).danger())
      })
      .children(summary)
      .child(list);
    page(
      "Projects",
      "Remove dependencies and build output from inactive projects.",
      actions,
      content,
      colors,
    )
  }
}
