//! Optimizing: Mole's maintenance tasks, what each would do, and running them.

use gpui::{Context, IntoElement, Render, SharedString, Task as Work, Window, div, prelude::*};
use mole::command::{Cancel, Mole};
use mole::optimize::{self, Task};
use ui::alert_dialog::AlertDialog;
use ui::button::{Button, ButtonVariant};
use ui::card::{banner, card_row};
use ui::colors::Colors;
use ui::text::note;

use crate::clean::edges;
use crate::job;
use crate::page::{Load, message, page, scroll};

pub(crate) struct Optimize {
  mole: Mole,
  tasks: Load<Vec<Task>>,
  /// Whether `tasks` tells what was done, not what would be.
  done: bool,
  asking: bool,
  cancel: Option<Cancel>,
  work: Option<Work<()>>,
}

impl Optimize {
  pub(crate) fn new(mole: Mole) -> Self {
    Self {
      mole,
      tasks: Load::Idle,
      done: false,
      asking: false,
      cancel: None,
      work: None,
    }
  }

  fn look(&mut self, cx: &mut Context<Self>) {
    if self.tasks.is_loading() {
      return;
    }
    self.done = false;
    self.asking = false;
    let mole = self.mole.clone();
    self.wait_for(
      async move { optimize::preview(&mole, &Cancel::default()) },
      cx,
    );
  }

  fn run(&mut self, cx: &mut Context<Self>) {
    if !self.asking || self.tasks.ready().is_none() {
      return;
    }
    let Some(cancel) = job::begin(cx) else {
      return;
    };
    self.asking = false;
    self.done = true;
    self.cancel = Some(cancel.clone());
    let mole = self.mole.clone();
    self.wait_for(
      async move { optimize::run(&mole, &cancel, |_| {}).map(|output| optimize::parse(&output)) },
      cx,
    );
  }

  fn wait_for(
    &mut self,
    tasks: impl Future<Output = Result<Vec<Task>, mole::Error>> + Send + 'static,
    cx: &mut Context<Self>,
  ) {
    self.tasks = Load::Loading;
    let tasks = cx.background_executor().spawn(tasks);
    self.work = Some(cx.spawn(async move |this, cx| {
      let tasks = tasks.await;
      // The window may have closed meanwhile.
      let _ = this.update(cx, |this, cx| {
        this.tasks = Load::from_result(tasks);
        if this.cancel.take().is_some() {
          job::finish(cx);
        }
        cx.notify();
      });
    }));
    cx.notify();
  }
}

impl Render for Optimize {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let colors = Colors::active(cx);
    let mut actions = Vec::new();
    if self.cancel.is_some() {
      actions.push(
        Button::new("stop", "Stop", ButtonVariant::Secondary)
          .on_click(cx.listener(|this, _, _, _| {
            if let Some(cancel) = &this.cancel {
              cancel.cancel();
            }
          }))
          .into_any_element(),
      );
    } else if !self.tasks.is_loading() {
      let ready = self.tasks.ready().is_some() && !self.done;
      actions.push(
        Button::new(
          "look",
          "Preview",
          if ready {
            ButtonVariant::Secondary
          } else {
            ButtonVariant::Primary
          },
        )
        .on_click(cx.listener(|this, _, _, cx| this.look(cx)))
        .into_any_element(),
      );
      if ready && !job::is_running(cx) {
        actions.push(
          Button::new("optimize", "Optimize", ButtonVariant::Primary)
            .on_click(cx.listener(|this, _, _, cx| {
              this.asking = true;
              cx.notify();
            }))
            .into_any_element(),
        );
      }
    }

    let content = match &self.tasks {
      Load::Idle => message(
        "Run a preview to review each task before making changes.",
        colors,
      )
      .into_any_element(),
      Load::Loading if self.done => message(
        "Optimizing… Your administrator password may be requested in a separate window.",
        colors,
      )
      .into_any_element(),
      Load::Loading => message("Preparing the preview…", colors).into_any_element(),
      Load::Failed(problem) => banner(problem.clone(), colors).into_any_element(),
      Load::Ready(tasks) => {
        let last = tasks.len().saturating_sub(1);
        div()
          .flex_1()
          .min_h_0()
          .flex()
          .flex_col()
          .gap_4()
          .when(self.asking, |content| {
            content.child(AlertDialog::new(
              "confirm-optimize",
              "Run all optimization tasks?",
              "Some tasks may restart system services or require your administrator password.",
              "Optimize",
              cx.listener(|this, _, _, cx| {
                this.asking = false;
                cx.notify();
              }),
              cx.listener(|this, _, _, cx| this.run(cx)),
            ))
          })
          .child(note(
            if self.done {
              "Results"
            } else {
              "Preview · No changes made"
            },
            colors,
          ))
          .child(
            scroll("optimize-list")
              .gap_0()
              .children(tasks.iter().enumerate().map(|(ix, task)| {
                card_row(edges(ix, last), colors).child(
                  div()
                    .px_2()
                    .py_1()
                    .child(SharedString::from(task.name.clone()))
                    .children(task.notes.iter().map(|text| note(text.clone(), colors))),
                )
              })),
          )
          .into_any_element()
      }
    };
    page(
      "Optimize",
      "Run system maintenance tasks.",
      actions,
      content,
      colors,
    )
  }
}
