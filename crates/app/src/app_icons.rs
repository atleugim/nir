//! The icons of apps, read in the background as they come into view, and kept while nir runs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{Context, RenderImage, Task};
use image::{Frame, RgbaImage};

/// The pixels on each side of an icon: enough for the largest one shown, on a Retina display.
const SIDE: usize = 64;
const BATCH: usize = 8;

pub(crate) trait HasIcons: Sized + 'static {
  fn icons(&mut self) -> &mut AppIcons;
}

struct Known {
  /// `None` for an app that has none.
  icon: Option<Arc<RenderImage>>,
  /// The [`AppIcons::round`] it was read in. One from an earlier round may have changed.
  round: usize,
}

#[derive(Default)]
pub(crate) struct AppIcons {
  /// By the app's path.
  known: HashMap<PathBuf, Known>,
  /// Goes up with each refresh.
  round: usize,
  wanted: Vec<PathBuf>,
  reading: Option<Task<()>>,
}

impl AppIcons {
  pub(crate) fn get(&self, path: &Path) -> Option<Arc<RenderImage>> {
    self.known.get(path)?.icon.clone()
  }

  /// Reads the icons of the apps in view that are not known yet. What was wanted before and is no
  /// longer in view is left for when it is again.
  pub(crate) fn show<T: HasIcons>(
    &mut self,
    paths: impl Iterator<Item = PathBuf>,
    cx: &mut Context<T>,
  ) {
    self.wanted = paths.collect();
    self.skip_known();
    if self.wanted.is_empty() || self.reading.is_some() {
      return;
    }
    self.reading = Some(cx.spawn(async move |this, cx| {
      loop {
        // Fails when the window is gone.
        let Ok(Some((round, batch))) = this.update(cx, |this, _| this.icons().next()) else {
          return;
        };
        let read = cx.background_executor().spawn(async move {
          let read = |path: PathBuf| {
            let icon = read(&path);
            (path, icon)
          };
          batch.into_iter().map(read).collect::<Vec<_>>()
        });
        let read = read.await;
        let _ = this.update(cx, |this, cx| {
          for replaced in this.icons().take(round, read) {
            cx.drop_image(replaced, None);
          }
          cx.notify();
        });
      }
    }));
  }

  fn next(&mut self) -> Option<(usize, Vec<PathBuf>)> {
    self.skip_known();
    if self.wanted.is_empty() {
      self.reading = None;
      return None;
    }
    let count = self.wanted.len().min(BATCH);
    Some((self.round, self.wanted.drain(..count).collect()))
  }

  fn skip_known(&mut self) {
    let is_new = |known: &Known| known.round == self.round;
    self
      .wanted
      .retain(|path| !self.known.get(path).is_some_and(is_new));
  }

  /// Takes the icons read in `round`, and gives back the ones they replace.
  fn take(
    &mut self,
    round: usize,
    read: Vec<(PathBuf, Option<Arc<RenderImage>>)>,
  ) -> Vec<Arc<RenderImage>> {
    let pixels = |icon: &Option<Arc<RenderImage>>| {
      let icon = icon.as_ref()?;
      icon.as_bytes(0).map(<[u8]>::to_vec)
    };
    let mut replaced = Vec::new();
    for (path, icon) in read {
      match self.known.get_mut(&path) {
        Some(known) if pixels(&known.icon) == pixels(&icon) => known.round = round,
        _ => {
          let known = self.known.insert(path, Known { icon, round });
          replaced.extend(known.and_then(|known| known.icon));
        }
      }
    }
    replaced
  }

  /// Has all icons read again when they are next in view, also the ones being read now. The ones
  /// known are shown until then.
  pub(crate) fn refresh(&mut self) {
    self.round += 1;
  }

  /// Forgets the icons of apps that `stays` says are gone, and gives them back.
  pub(crate) fn forget(&mut self, stays: impl Fn(&Path) -> bool) -> Vec<Arc<RenderImage>> {
    let gone = self.known.extract_if(|path, _| !stays(path));
    gone.filter_map(|(_, known)| known.icon).collect()
  }
}

fn read(path: &Path) -> Option<Arc<RenderImage>> {
  let pixels = system::icon::of_app(path, SIDE)?;
  let side = u32::try_from(SIDE).ok()?;
  // GPUI takes the same order of colors the system crate gives, whatever the type's name says.
  let pixels = RgbaImage::from_raw(side, side, pixels)?;
  Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn icon(shade: u8) -> Option<Arc<RenderImage>> {
    let pixels = RgbaImage::from_pixel(1, 1, image::Rgba([shade; 4]));
    Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
  }

  fn path(name: &str) -> PathBuf {
    name.into()
  }

  #[test]
  fn only_what_is_not_known_is_read() {
    let mut icons = AppIcons::default();
    assert!(
      icons
        .take(0, vec![(path("a"), icon(1)), (path("none"), None)])
        .is_empty()
    );
    icons.wanted = vec![path("a"), path("b"), path("none")];
    assert_eq!(icons.next(), Some((0, vec![path("b")])));
    assert_eq!(icons.next(), None);
  }

  #[test]
  fn a_refresh_reads_again_and_keeps_what_did_not_change() {
    let mut icons = AppIcons::default();
    icons.take(0, vec![(path("same"), icon(1)), (path("new"), icon(1))]);
    let (same, old) = (icons.get(&path("same")), icons.get(&path("new")));
    icons.refresh();
    assert_eq!(icons.get(&path("new")), old);
    icons.wanted = vec![path("same"), path("new")];
    let (round, batch) = icons.next().expect("both are read again");
    assert_eq!(batch.len(), 2);
    let replaced = icons.take(round, vec![(path("same"), icon(1)), (path("new"), icon(2))]);
    assert_eq!(replaced, Vec::from_iter(old));
    assert_eq!(icons.get(&path("same")), same);
    icons.wanted = batch;
    assert_eq!(icons.next(), None);
  }

  #[test]
  fn what_was_being_read_during_a_refresh_is_read_again() {
    let mut icons = AppIcons::default();
    icons.take(0, vec![(path("known"), icon(1))]);
    icons.refresh();
    let both = vec![path("known"), path("new")];
    icons.wanted = both.clone();
    let (round, _) = icons.next().expect("both are read");
    icons.refresh();
    icons.take(
      round,
      vec![(path("known"), icon(1)), (path("new"), icon(1))],
    );
    icons.wanted = both.clone();
    assert_eq!(icons.next(), Some((round + 1, both)));
  }

  #[test]
  fn an_app_that_is_gone_is_forgotten() {
    let mut icons = AppIcons::default();
    icons.take(0, vec![(path("stays"), icon(1)), (path("goes"), icon(2))]);
    let goes = icons.get(&path("goes"));
    assert_eq!(
      icons.forget(|path| path != Path::new("goes")),
      Vec::from_iter(goes)
    );
    assert!(icons.get(&path("goes")).is_none());
    assert!(icons.get(&path("stays")).is_some());
  }
}
