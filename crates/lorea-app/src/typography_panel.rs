//! Settings panel (plan §3.2): prose typography (font size 18–22 dp, line
//! height 1.7–1.9, content width 680–820 dp) and the light/dark paper theme.
//! Changes persist to the user config immediately and apply live.
//!
//! / 设置面板（计划 §3.2）：正文排版（字号 18–22dp、行高 1.7–1.9、正文宽
//! 680–820dp）与浅/深纸张主题。改动立即写回用户配置并即时生效。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, ParentElement as _, Styled as _, Window, div, px};

use crate::project::Typography;
use crate::theme::{self, PaperTheme};
use crate::workspace::Workbench;

impl Workbench {
    /// Toggles the settings panel.
    /// / 切换设置面板。
    pub fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        cx.notify();
    }

    /// Nudges one typography field by `delta`, clamps into the §3.2 range,
    /// persists, and applies live.
    /// / 调整一个排版字段，clamp 回 §3.2 区间，写回配置并即时生效。
    pub fn adjust_typography(
        &mut self,
        adjust: impl FnOnce(Typography) -> Typography,
        cx: &mut Context<Self>,
    ) {
        self.typography = adjust(self.typography).clamped();
        self.persist_settings();
        cx.notify();
    }

    /// Switches the paper theme, persists, and refreshes every window.
    /// / 切换纸张主题，写回配置并刷新全部窗口。
    pub fn set_theme(&mut self, theme: PaperTheme, cx: &mut Context<Self>) {
        theme::apply_paper_theme(theme, cx);
        self.persist_theme(theme);
        cx.notify();
    }

    /// The currently applied paper theme, re-derived from the config each
    /// call so the panel highlight always matches what is on screen.
    /// / 当前纸张主题：每次从配置重导出，面板高亮与屏幕一致。
    fn current_theme() -> PaperTheme {
        PaperTheme::from_config(crate::project::load_config().theme_mode.as_deref())
    }

    fn persist_settings(&self) {
        let mut config = crate::project::load_config();
        config.typography = Some(self.typography);
        let _ = crate::project::save_config(&config);
    }

    fn persist_theme(&self, theme: PaperTheme) {
        let mut config = crate::project::load_config();
        config.theme_mode = Some(theme.to_config().to_owned());
        let _ = crate::project::save_config(&config);
    }

    /// Renders the horizontal settings bar shown under the title bar while
    /// `settings_open` is on.
    /// / `settings_open` 时渲染标题栏下方的横向设置条。
    pub fn render_settings_panel(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let typo = self.typography;
        let active = Self::current_theme();

        crate::motion::rise_in(
            "settings-enter",
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap_4()
                .px_4()
                .py_2()
                .bg(theme.muted)
                .border_b_1()
                .border_color(theme.border)
                .text_size(px(12.))
                // 字号 stepper：±1dp（clamp 18–22）
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_color(theme.muted_foreground).child("字号"))
                        .child(self.stepper_button("typo-font-dec", -1.0, cx))
                        .child(format!("{:.0}", typo.font_size))
                        .child(self.stepper_button("typo-font-inc", 1.0, cx)),
                )
                // 行距 stepper：±0.1（clamp 1.7–1.9）
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_color(theme.muted_foreground).child("行距"))
                        .child(self.line_height_button("typo-line-dec", -0.1, cx))
                        .child(format!("{:.1}", typo.line_height))
                        .child(self.line_height_button("typo-line-inc", 0.1, cx)),
                )
                // 正文宽 stepper：±20dp（clamp 680–820）
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_color(theme.muted_foreground).child("正文宽"))
                        .child(self.width_button("typo-width-dec", -20.0, cx))
                        .child(format!("{:.0}", typo.content_width))
                        .child(self.width_button("typo-width-inc", 20.0, cx)),
                )
                // 主题
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_color(theme.muted_foreground).child("主题"))
                        .child(
                            Button::new("theme-light")
                                .ghost()
                                .xsmall()
                                .label("浅色纸张")
                                .when(active == PaperTheme::Light, |btn| btn.primary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_theme(PaperTheme::Light, cx);
                                })),
                        )
                        .child(
                            Button::new("theme-dark")
                                .ghost()
                                .xsmall()
                                .label("深色纸张")
                                .when(active == PaperTheme::Dark, |btn| btn.primary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_theme(PaperTheme::Dark, cx);
                                })),
                        ),
                ),
        )
    }

    fn stepper_button(&self, id: &'static str, delta: f32, cx: &Context<Self>) -> Button {
        let entity = cx.entity();
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(if delta < 0.0 {
                IconName::Minus
            } else {
                IconName::Plus
            })
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| {
                    this.adjust_typography(
                        |typo| Typography {
                            font_size: typo.font_size + delta,
                            ..typo
                        },
                        cx,
                    );
                });
            })
    }

    fn line_height_button(&self, id: &'static str, delta: f32, cx: &Context<Self>) -> Button {
        let entity = cx.entity();
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(if delta < 0.0 {
                IconName::Minus
            } else {
                IconName::Plus
            })
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| {
                    this.adjust_typography(
                        |typo| Typography {
                            line_height: typo.line_height + delta,
                            ..typo
                        },
                        cx,
                    );
                });
            })
    }

    fn width_button(&self, id: &'static str, delta: f32, cx: &Context<Self>) -> Button {
        let entity = cx.entity();
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(if delta < 0.0 {
                IconName::Minus
            } else {
                IconName::Plus
            })
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| {
                    this.adjust_typography(
                        |typo| Typography {
                            content_width: typo.content_width + delta,
                            ..typo
                        },
                        cx,
                    );
                });
            })
    }
}
