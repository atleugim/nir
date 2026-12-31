//! The `nir` binary: opens the window and wires the app together.

// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_icons;
mod assets;
mod clean;
mod job;
mod optimize;
mod page;
mod projects;
mod shell;
mod uninstall;

use gpui::{
  App, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowAppearance, WindowBounds,
  WindowOptions, actions, point, prelude::*, px, size,
};
use theme::Appearance;
use ui::tokens::{TRAFFIC_LIGHTS_LEFT, TRAFFIC_LIGHTS_TOP};

use shell::Shell;

const APP_ID: &str = "dev.nir.app";
const WINDOW_WIDTH: f32 = 980.0;
const WINDOW_HEIGHT: f32 = 680.0;
/// The smallest the window gets: the warnings of a dialog have to fit in it.
const WINDOW_MIN_WIDTH: f32 = 720.0;
const WINDOW_MIN_HEIGHT: f32 = 480.0;

actions!(nir, [Quit]);

fn main() {
  ui::motion::check_reduce_motion();
  let app = gpui_platform::application().with_assets(assets::Assets);
  app.run(|cx: &mut App| {
    cx.set_app_identity(APP_ID, "nir");
    cx.on_action(|_: &Quit, cx| cx.quit());
    let quit = if cfg!(target_os = "macos") {
      "cmd-q"
    } else {
      "ctrl-q"
    };
    cx.bind_keys([KeyBinding::new(quit, Quit, None)]);
    cx.set_menus(vec![Menu {
      name: "nir".into(),
      disabled: false,
      items: vec![MenuItem::action("Quit nir", Quit)],
    }]);
    job::install(cx);
    // The theme is in place before any window exists, so the first frame already draws with it.
    install_theme(cx.window_appearance(), cx);
    cx.on_window_closed(|cx, _| {
      if cx.windows().is_empty() {
        cx.quit();
      }
    })
    .detach();

    let bounds = Bounds::centered(None, size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)), cx);
    let options = WindowOptions {
      window_min_size: Some(size(px(WINDOW_MIN_WIDTH), px(WINDOW_MIN_HEIGHT))),
      window_bounds: Some(WindowBounds::Windowed(bounds)),
      titlebar: Some(TitlebarOptions {
        title: Some("nir".into()),
        // Windows keeps its native title bar: drawing our own needs the caption buttons too.
        appears_transparent: cfg!(target_os = "macos"),
        traffic_light_position: Some(point(px(TRAFFIC_LIGHTS_LEFT), px(TRAFFIC_LIGHTS_TOP))),
      }),
      ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| cx.new(|cx| Shell::new(window, cx)));
    // Detached: nothing owns the app's first window.
    cx.spawn(async move |_| {
      opened.await.expect("open the window");
    })
    .detach();
    cx.activate(true);
  });
}

/// Draws every window with the built-in theme for `appearance`.
fn install_theme(appearance: WindowAppearance, cx: &mut App) {
  let appearance = match appearance {
    WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
    WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
  };
  ui::colors::install(&theme::default_theme(appearance).theme.ui, cx);
}
