//! The icons the window serves, all from `ui`.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub(crate) struct Assets;

impl AssetSource for Assets {
  fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
    let bytes = ui::icons::solar(path).or_else(|| ui::logos::logo(path));
    Ok(bytes.map(Cow::Borrowed))
  }

  fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
    Ok(Vec::new())
  }
}
