//! Cleaning: what Mole would remove, and removing it.

use gpui::{Context, IntoElement, Render, SharedString, Task, Window, div, prelude::*};
use mole::clean::{self, ItemKind, Preview};
use mole::command::{Cancel, Mole};
use ui::button::{Button, ButtonVariant};
use ui::card::{CardEdge, CardEdges, banner, card_row, log_box};
use ui::colors::Colors;
use ui::row::setting_row;
use ui::text::{group_label, note};

use crate::job;
use crate::page::{self, Load, confirm, message, page, scroll};

/// How many of the last lines of a run are shown.
const LOG_LINES: usize = 200;

pub(crate) struct Clean {
  mole: Mole,
  preview: Load<Preview>,
  asking: bool,
  /// The run going on, to stop it.
  cancel: Option<Cancel>,
  log: Vec<String>,
  result: Option<Result<SharedString, SharedString>>,
  task: Option<Task<()>>,
}

impl Clean {
  pub(crate) fn new(mole: Mole) -> Self {
    Self {
      mole,
      preview: Load::Idle,
      asking: false,
      cancel: None,
      log: Vec::new(),
      result: None,
      task: None,
    }
  }

  fn look(&mut self, cx: &mut Context<Self>) {
    if self.preview.is_loading() || self.cancel.is_some() {
      return;
    }
    self.preview = Load::Loading;
    self.asking = false;
    self.result = None;
    self.log.clear();
    let mole = self.mole.clone();
    let preview = cx
      .background_executor()
      .spawn(async move { clean::preview(&mole, &page::home(), &Cancel::default()) });
    self.task = Some(cx.spawn(async move |this, cx| {
      let preview = preview.await;
      // The window may have closed meanwhile.
      let _ = this.update(cx, |this, cx| {
        this.preview = Load::from_result(preview);
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn run(&mut self, cx: &mut Context<Self>) {
    let previewed = self.preview.ready().is_some_and(Preview::has_work);
    if !self.asking || !previewed {
      return;
    }
    let Some(cancel) = job::begin(cx) else {
      return;
    };
    self.asking = false;
    // What was seen is spent: another run needs another preview.
    self.preview = Load::Idle;
    self.log.clear();
    self.cancel = Some(cancel.clone());
    let mole = self.mole.clone();
    let (lines, incoming) = async_channel::unbounded();
    let run = cx.background_executor().spawn(async move {
      clean::run(&mole, &cancel, |line| {
        // Nobody listens once the screen is gone; the run still has to end well.
        let _ = lines.try_send(line.to_owned());
      })
    });
    self.task = Some(cx.spawn(async move |this, cx| {
      while let Ok(line) = incoming.recv().await {
        let _ = this.update(cx, |this, cx| {
          if !line.trim().is_empty() {
            this.log.push(line);
            let extra = this.log.len().saturating_sub(LOG_LINES);
            this.log.drain(..extra);
            cx.notify();
          }
        });
      }
      let result = run.await;
      let _ = this.update(cx, |this, cx| {
        this.cancel = None;
        this.result = Some(match result {
          Ok(_) => Ok("Cleanup finished. Details from mo are below.".into()),
          Err(error) => Err(error.to_string().into()),
        });
        job::finish(cx);
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn listing(preview: &Preview, colors: Colors) -> impl IntoElement {
    scroll("clean-list").children(preview.sections.iter().map(|section| {
      let last = section.items.len().saturating_sub(1);
      div()
        .flex_none()
        .flex()
        .flex_col()
        .child(group_label(section.name.clone(), colors).pb_2())
        .children(section.items.iter().enumerate().map(|(ix, item)| {
          let name = match item.kind {
            ItemKind::Removed => div().child(item.name.clone()),
            ItemKind::Review | ItemKind::Note => {
              div().text_color(colors.text_muted).child(item.name.clone())
            }
          };
          let detail: SharedString = match item.kind {
            ItemKind::Review => format!("Kept · {}", item.detail).into(),
            ItemKind::Removed if item.detail == "would clean" => "Size not measured".into(),
            ItemKind::Removed | ItemKind::Note => item.detail.clone().into(),
          };
          card_row(edges(ix, last), colors)
            .child(setting_row(name, note(detail, colors).truncate()))
        }))
    }))
  }
}

/// The edges of row `ix` in a card whose last row is `last`.
pub(crate) fn edges(ix: usize, last: usize) -> CardEdges {
  let edge = |outer| {
    if outer {
      CardEdge::Outer
    } else {
      CardEdge::Divider
    }
  };
  CardEdges {
    top: edge(ix == 0),
    bottom: edge(ix == last),
  }
}

impl Render for Clean {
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
    } else if !self.preview.is_loading() {
      let ready = self.preview.ready().is_some_and(Preview::has_work);
      let looked = self.preview.ready().is_some();
      actions.push(
        Button::new(
          "look",
          if looked { "Scan again" } else { "Scan" },
          if ready {
            ButtonVariant::Secondary
          } else {
            ButtonVariant::Primary
          },
        )
        .on_click(cx.listener(|this, _, _, cx| this.look(cx)))
        .into_any_element(),
      );
      if ready && !self.asking && !job::is_running(cx) {
        actions.push(
          Button::new("clean", "Clean…", ButtonVariant::Primary)
            .on_click(cx.listener(|this, _, _, cx| {
              this.asking = true;
              cx.notify();
            }))
            .into_any_element(),
        );
      }
    }

    let content = if self.cancel.is_some() || self.result.is_some() {
      let result = self.result.as_ref().map(|result| match result {
        Ok(done) => note(done.clone(), colors),
        Err(problem) => banner(problem.clone(), colors),
      });
      div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_4()
        .children(result)
        .child(scroll("clean-log").child(log_box(&self.log, colors)))
        .into_any_element()
    } else {
      match &self.preview {
        Load::Idle => message(
          "Scan first to see what would be removed. Nothing is removed yet.",
          colors,
        )
        .into_any_element(),
        Load::Loading => {
          message("Scanning. This can take half a minute…", colors).into_any_element()
        }
        Load::Failed(problem) => banner(problem.clone(), colors).into_any_element(),
        Load::Ready(preview) if preview.sections.is_empty() => {
          message("Nothing to clean.", colors).into_any_element()
        }
        Load::Ready(preview) => div()
          .flex_1()
          .min_h_0()
          .flex()
          .flex_col()
          .gap_4()
          .when(self.asking, |content| {
            content.child(confirm(
              "Everything listed is removed permanently, except what is marked as kept. On a Mac \
               this also empties the Trash if mo has access to it.",
              "Clean now",
              cx.listener(|this, _, _, cx| {
                this.asking = false;
                cx.notify();
              }),
              cx.listener(|this, _, _, cx| this.run(cx)),
              colors,
            ))
          })
          .children(
            preview
              .total
              .as_ref()
              .map(|total| note(format!("Can be freed: {total}"), colors)),
          )
          .child(Self::listing(preview, colors))
          .into_any_element(),
      }
    };
    page(
      "Clean",
      "Caches, logs and leftovers from apps and developer tools.",
      actions,
      content,
      colors,
    )
  }
}
