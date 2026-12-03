use gpui::{
    AnyElement, Hsla, SharedString, Stateful, Styled, div, prelude::*, px, rgb, rgba,
};

pub const BG_APP: u32 = 0x12141a;
pub const BG_SIDEBAR: u32 = 0x181b23;
pub const BG_SURFACE: u32 = 0x1e222d;
pub const BG_SURFACE_ALT: u32 = 0x161922;
pub const BG_ROW_HOVER: u32 = 0x252b39;
pub const BG_ROW_SELECTED: u32 = 0x223656;
pub const BG_INPUT: u32 = 0x101218;
pub const BORDER_DEFAULT: u32 = 0x2a3040;
pub const BORDER_FOCUS: u32 = 0x4f8cff;
pub const ACCENT_BLUE: u32 = 0x4f8cff;
pub const ACCENT_RED: u32 = 0xe5484d;
pub const ACCENT_GOLD: u32 = 0xf5b841;
pub const ACCENT_GREEN: u32 = 0x30a46c;
pub const TEXT_PRIMARY: u32 = 0xedf0f7;
pub const TEXT_SECONDARY: u32 = 0x8b95aa;
pub const TEXT_MUTED: u32 = 0x646e82;

pub const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

pub fn modal_backdrop() -> Hsla {
    rgba(0x00000099).into()
}

pub fn selection_tint() -> Hsla {
    rgba(0x4f8cff44).into()
}

pub fn pill_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    disabled: bool,
) -> Stateful<gpui::Div> {
    let mut el = div()
        .id(id)
        .px_2p5()
        .py_1()
        .rounded_md()
        .border_1()
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap();

    if disabled {
        el = el
            .bg(rgb(BG_SURFACE_ALT))
            .border_color(rgb(BORDER_DEFAULT))
            .text_color(rgb(TEXT_MUTED));
    } else if active {
        el = el
            .bg(rgb(ACCENT_BLUE))
            .border_color(rgb(ACCENT_BLUE))
            .text_color(rgb(0xffffff))
            .cursor_pointer();
    } else {
        el = el
            .bg(rgb(BG_SURFACE))
            .border_color(rgb(BORDER_DEFAULT))
            .text_color(rgb(TEXT_PRIMARY))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_ROW_HOVER)).border_color(rgb(0x3a4358)));
    }

    el.child(label.into())
}

pub fn action_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    bg_hex: u32,
    border_hex: u32,
    text_hex: u32,
    disabled: bool,
) -> Stateful<gpui::Div> {
    let mut el = div()
        .id(id)
        .px_3()
        .py_1p5()
        .rounded_md()
        .border_1()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .whitespace_nowrap();

    if disabled {
        el = el
            .bg(rgb(BG_SURFACE_ALT))
            .border_color(rgb(BORDER_DEFAULT))
            .text_color(rgb(TEXT_MUTED));
    } else {
        el = el
            .bg(rgb(bg_hex))
            .border_color(rgb(border_hex))
            .text_color(rgb(text_hex))
            .cursor_pointer()
            .hover(|s| s.opacity(0.9));
    }

    el.child(label.into())
}

pub fn checkbox_box(checked: bool) -> AnyElement {
    div()
        .w(px(16.))
        .h(px(16.))
        .rounded(px(4.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .when(checked, |this| {
            this.bg(rgb(ACCENT_BLUE))
                .border_color(rgb(ACCENT_BLUE))
                .text_color(rgb(0xffffff))
                .child("✓")
        })
        .when(!checked, |this| {
            this.bg(rgb(BG_INPUT)).border_color(rgb(0x404a60))
        })
        .into_any_element()
}

pub fn separator_h() -> AnyElement {
    div()
        .w_full()
        .h(px(1.))
        .bg(rgb(BORDER_DEFAULT))
        .into_any_element()
}
