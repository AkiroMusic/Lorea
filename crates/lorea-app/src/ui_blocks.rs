//! Shared presentation blocks for explanatory text. Notes, warnings and
//! restore explanations must never read as document content, so they get their
//! own tinted surface and border instead of sharing the body text style.
//! / 说明、警告与恢复提示的共享展示块。注释/说明绝不能读成正文内容，因此使用
//! 独立的浅色表面与边框，而不是共用正文样式。

use gpui_kit::component::theme::ThemeColor;
use gpui_kit::{AnyElement, IntoElement, ParentElement as _, Styled as _, div, px};

/// A quiet explanation block for dialogs and panels.
/// / 对话框与面板中的安静说明块。
pub fn note_block(theme: &ThemeColor, text: impl Into<String>) -> AnyElement {
    div()
        .w_full()
        .p_2()
        .rounded(px(4.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.list_hover)
        .text_size(px(11.))
        .text_color(theme.muted_foreground)
        .child(
            div()
                .mb(px(2.))
                .text_size(px(10.))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child("说明 / Note"),
        )
        .child(text.into())
        .into_any_element()
}

/// A warning/explanation block with the theme warning color.
/// / 使用主题警告色的警告/说明块。
pub fn warning_block(theme: &ThemeColor, text: impl Into<String>) -> AnyElement {
    div()
        .w_full()
        .p_2()
        .rounded(px(4.))
        .border_1()
        .border_color(theme.warning)
        .bg(theme.list_hover)
        .text_size(px(11.))
        .text_color(theme.warning)
        .child(
            div()
                .mb(px(2.))
                .text_size(px(10.))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child("注意 / Note"),
        )
        .child(text.into())
        .into_any_element()
}
