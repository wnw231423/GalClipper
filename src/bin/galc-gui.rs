#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod galc_gui;

use galc_gui::app::GalClipperApp;
use galc_gui::text_input::{
    Backspace, Copy, Cut, Delete, End, Home, Left, Paste, Right, SelectAll, SelectLeft,
    SelectRight, Submit,
};
use gpui::{
    App, Application, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, actions,
    prelude::*, px, size,
};

actions!(galc_gui, [Quit]);

fn main() {
    Application::new().run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("backspace", Backspace, Some("GalcTextInput")),
            KeyBinding::new("delete", Delete, Some("GalcTextInput")),
            KeyBinding::new("left", Left, Some("GalcTextInput")),
            KeyBinding::new("right", Right, Some("GalcTextInput")),
            KeyBinding::new("shift-left", SelectLeft, Some("GalcTextInput")),
            KeyBinding::new("shift-right", SelectRight, Some("GalcTextInput")),
            KeyBinding::new("ctrl-a", SelectAll, Some("GalcTextInput")),
            KeyBinding::new("ctrl-c", Copy, Some("GalcTextInput")),
            KeyBinding::new("ctrl-v", Paste, Some("GalcTextInput")),
            KeyBinding::new("ctrl-x", Cut, Some("GalcTextInput")),
            KeyBinding::new("home", Home, Some("GalcTextInput")),
            KeyBinding::new("end", End, Some("GalcTextInput")),
            KeyBinding::new("enter", Submit, Some("GalcTextInput")),
            KeyBinding::new("ctrl-q", Quit, None),
        ]);

        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("GalClipper".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: true,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| GalClipperApp::new(window, cx)),
        )
        .expect("无法创建 GalClipper 主窗口");

        cx.activate(true);
    });
}
