//! The icons of apps, read in the background as they come into view, and kept while nir runs.

use std::collections::{HashMap, HashSet};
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

#[derive(Default)]
pub(crate) struct AppIcons {
  /// The ones read, by the app's path. `None` for an app that has none.
  known: HashMap<PathBuf, Option<Arc<RenderImage>>>,
  /// The ones known that may have changed. They are shown until they are read again.
  stale: HashSet<PathBuf>,
  wanted: Vec<PathBuf>,
  reading: Option<Task<()>>,
}

impl AppIcons {
  pub(crate) fn get(&self, path: &Path) -> Option<Arc<RenderImage>> {
    self.known.get(path).cloned().flatten()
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
        let Ok(Some(batch)) = this.update(cx, |this, _| this.icons().next()) else {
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
          for replaced in this.icons().take(read) {
            cx.drop_image(replaced, None);
          }
          cx.notify();
        });
      }
    }));
  }

  fn next(&mut self) -> Option<Vec<PathBuf>> {
    self.skip_known();
    if self.wanted.is_empty() {
      self.reading = None;
      return None;
    }
    let count = self.wanted.len().min(BATCH);
    Some(self.wanted.drain(..count).collect())
  }

  fn skip_known(&mut self) {
    let (known, stale) = (&self.known, &self.stale);
    self
      .wanted
      .retain(|path| !known.contains_key(path) || stale.contains(path));
  }

  /// Takes the icons just read, and gives back the ones they replace.
  fn take(&mut self, read: Vec<(PathBuf, Option<Arc<RenderImage>>)>) -> Vec<Arc<RenderImage>> {
    let mut replaced = Vec::new();
    for (path, icon) in read {
      self.stale.remove(&path);
      let pixels = |icon: &Option<Arc<RenderImage>>| {
        let icon = icon.as_ref()?;
        icon.as_bytes(0).map(<[u8]>::to_vec)
      };
      if let Some(known) = self.known.get(&path)
        && pixels(known) == pixels(&icon)
      {
        continue;
      }
      replaced.extend(self.known.insert(path, icon).flatten());
    }
    replaced
  }

  /// Has all icons read again when they are next in view.
  pub(crate) fn refresh(&mut self) {
    self.stale = self.known.keys().cloned().collect();
  }

  /// Forgets the icons of apps that `stays` says are gone, and gives them back.
  pub(crate) fn forget(&mut self, stays: impl Fn(&Path) -> bool) -> Vec<Arc<RenderImage>> {
    let gone = self.known.extract_if(|path, _| !stays(path));
    gone.filter_map(|(_, icon)| icon).collect()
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
        .take(vec![(path("a"), icon(1)), (path("none"), None)])
        .is_empty()
    );
    icons.wanted = vec![path("a"), path("b"), path("none")];
    assert_eq!(icons.next(), Some(vec![path("b")]));
    assert_eq!(icons.next(), None);
  }

  #[test]
  fn a_refresh_reads_again_and_keeps_what_did_not_change() {
    let mut icons = AppIcons::default();
    icons.take(vec![(path("same"), icon(1)), (path("new"), icon(1))]);
    let (same, old) = (icons.get(&path("same")), icons.get(&path("new")));
    icons.refresh();
    assert_eq!(icons.get(&path("new")), old);
    icons.wanted = vec![path("same"), path("new")];
    let batch = icons.next().expect("both are read again");
    assert_eq!(batch.len(), 2);
    let replaced = icons.take(vec![(path("same"), icon(1)), (path("new"), icon(2))]);
    assert_eq!(replaced, Vec::from_iter(old));
    assert_eq!(icons.get(&path("same")), same);
    icons.wanted = batch;
    assert_eq!(icons.next(), None);
  }

  #[test]
  fn an_app_that_is_gone_is_forgotten() {
    let mut icons = AppIcons::default();
    icons.take(vec![(path("stays"), icon(1)), (path("goes"), icon(2))]);
    let goes = icons.get(&path("goes"));
    assert_eq!(
      icons.forget(|path| path != Path::new("goes")),
      Vec::from_iter(goes)
    );
    assert!(icons.get(&path("goes")).is_none());
    assert!(icons.get(&path("stays")).is_some());
  }
}
