#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod term;
#[cfg(windows)]
mod watchdog;

use app::Gui;
use gpui_kit::*;

fn main() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::LibraryLoader::{
            SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        };
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    }

    let demo = std::env::args().any(|arg| arg == "--demo");
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::sync_base(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-k", app::Palette, Some("Orchestre")),
                KeyBinding::new("ctrl-,", app::SettingsPane, Some("Orchestre")),
                KeyBinding::new("ctrl-`", app::ToggleTerminal, Some("Orchestre")),
                KeyBinding::new("escape", app::CancelTurn, Some("Orchestre")),
                KeyBinding::new("ctrl-shift-r", app::RejectTurn, Some("Orchestre")),
                KeyBinding::new("ctrl-shift-b", app::RaiseBudget, Some("Orchestre")),
            ]);
            let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Orchestre".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Gui::new(demo, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
