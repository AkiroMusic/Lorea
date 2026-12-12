//! Paper themes per plan §3.2: light (background `#F6F0E5`, body `#352F28`,
//! hairlines `#DDD3C4`, accent `#8E7051`) and a dark counterpart derived from
//! the same paper palette for readability. Applied through the kit's
//! `ThemeColor` overrides (cheap global mutation + window refresh); editor and
//! chrome surfaces read the same semantic tokens, so no per-widget restyling.
//!
//! / 计划 §3.2 的纸张主题：浅色为规格初始值，深色由同一色系推导保证可读性。
//! 通过 kit 的 ThemeColor 全局覆写实现，编辑器与界面共读同一组语义色，无需
//! 逐控件再样式化。

use gpui_kit::App;
use gpui_kit::component::theme::{Theme, ThemeColor, ThemeMode, ThemeTokens};
use gpui_kit::rgb;

/// Which paper theme is active; persisted in the user config.
/// / 当前纸张主题；持久化于用户配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaperTheme {
    #[default]
    Light,
    Dark,
}

impl PaperTheme {
    /// Parses the config spelling; unknown values fall back to light.
    /// / 解析配置拼写；未知值回落浅色。
    pub fn from_config(raw: Option<&str>) -> Self {
        match raw.map(|value| value.to_ascii_lowercase()) {
            Some(ref value) if value == "dark" => Self::Dark,
            _ => Self::Light,
        }
    }

    /// The config spelling for this theme.
    /// / 该主题的配置拼写。
    pub fn to_config(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// Applies the given paper theme as the global theme.
/// / 应用指定纸张主题为全局主题。
pub fn apply_paper_theme(theme: PaperTheme, cx: &mut App) {
    // Ensure the Theme global exists in the matching mode before mutating
    // colors: the dark variant must also flip the kit's base mode.
    // / 变色前先确保 Theme 全局以对应模式存在：深色变体需同时切换 kit 基础模式。
    let mode = match theme {
        PaperTheme::Light => ThemeMode::Light,
        PaperTheme::Dark => ThemeMode::Dark,
    };
    Theme::change(mode, None, cx);

    let theme_global = Theme::global_mut(cx);
    let colors: &mut ThemeColor = &mut theme_global.colors;
    match theme {
        PaperTheme::Light => apply_light(colors),
        PaperTheme::Dark => apply_dark(colors),
    }
    // Components read the legacy resolved tokens (ghost hover uses
    // `tokens.accent`, outline hover `tokens.button_secondary_hover`, ...).
    // Those defaulted to the kit's pure black/white and were not updated by a
    // direct `colors` write, so hovering painted an unreadable black or white
    // slab. Rebuild the token table from the paper palette after every theme
    // change. / 组件读取旧版 resolved tokens（ghost 悬停用 tokens.accent，
    // outline 用 tokens.button_secondary_hover 等）；它们默认是套件的纯黑/纯白，
    // 直接写 colors 不会同步，导致悬停出现看不清字的黑/白块。每次换主题后按
    // 纸张色板重建 token 表。
    let tokens = ThemeTokens::from(&theme_global.colors);
    theme_global.tokens = tokens;

    cx.refresh_windows();
}

fn apply_light(colors: &mut ThemeColor) {
    let paper_background = rgb(0xF6F0E5);
    let paper_body = rgb(0x352F28);
    let paper_line = rgb(0xDDD3C4);
    let paper_accent = rgb(0x8E7051);
    // A slightly deeper paper for chrome surfaces so panels stay readable.
    // / 界面用稍深的纸张色，保证面板可读。
    let paper_panel = rgb(0xEFE7D8);

    apply_shared(
        colors,
        paper_background,
        paper_body,
        paper_line,
        paper_accent,
        paper_panel,
        rgb(0xFFFCF7), // on-accent / primary foreground
        rgb(0x9F8060), // primary hover
        rgb(0x7D6144), // primary active
        rgb(0xE7DEC9), // secondary / sidebar hover
        rgb(0x8C7F6D), // muted foreground
        rgb(0xE3D2B4), // selection
        rgb(0xFFFCF7), // popover
    );
    apply_semantic_hues(colors, false, rgb(0xFFFCF7));
}

fn apply_dark(colors: &mut ThemeColor) {
    let paper_background = rgb(0x2A2520);
    let paper_body = rgb(0xE8E0D2);
    let paper_line = rgb(0x4A423A);
    let paper_accent = rgb(0xC4A98A);
    let paper_panel = rgb(0x322C25);

    apply_shared(
        colors,
        paper_background,
        paper_body,
        paper_line,
        paper_accent,
        paper_panel,
        rgb(0x2A2520), // dark ink on the light-brown accent
        rgb(0xD1B694), // primary hover
        rgb(0xA98F70), // primary active
        rgb(0x3C352C), // secondary / sidebar hover
        rgb(0xA69A88), // muted foreground
        rgb(0x554A3C), // selection
        rgb(0x3A332B), // popover
    );
    apply_semantic_hues(colors, true, rgb(0x2A2520));
}

/// Fields shared by both palettes: the structure of the paper theme never
/// changes, only the six surfaces that define light vs dark readability.
/// / 两套色板共享的字段：纸张主题结构不变，仅换决定明暗可读性的六个表面色。
type Rgb = gpui_kit::Rgba;

#[allow(clippy::too_many_arguments)]
fn apply_shared(
    colors: &mut ThemeColor,
    background: Rgb,
    body: Rgb,
    line: Rgb,
    accent: Rgb,
    panel: Rgb,
    on_accent: Rgb,
    primary_hover: Rgb,
    primary_active: Rgb,
    surface_hover: Rgb,
    muted_foreground: Rgb,
    selection: Rgb,
    popover: Rgb,
) {
    colors.background = background.into();
    colors.foreground = body.into();
    colors.border = line.into();
    colors.accent = accent.into();
    colors.accent_foreground = on_accent.into();

    // Buttons and primary actions use the accent brown.
    colors.primary = accent.into();
    colors.primary_hover = primary_hover.into();
    colors.primary_active = primary_active.into();
    colors.primary_foreground = on_accent.into();

    // Secondary/muted chrome.
    colors.secondary = panel.into();
    colors.secondary_hover = surface_hover.into();
    colors.secondary_foreground = body.into();
    colors.muted = panel.into();
    colors.muted_foreground = muted_foreground.into();

    // Chapter sidebar.
    colors.sidebar = panel.into();
    colors.sidebar_border = line.into();
    colors.sidebar_foreground = body.into();
    colors.sidebar_accent = surface_hover.into();
    colors.sidebar_accent_foreground = body.into();
    colors.sidebar_primary = body.into();
    colors.sidebar_primary_foreground = background.into();

    // Window chrome.
    colors.title_bar = panel.into();
    colors.title_bar_border = line.into();
    colors.status_bar = panel.into();
    colors.status_bar_border = line.into();

    // Editor / input surfaces keep the paper background. (ThemeColor has no
    // dedicated editor field; the editor element reads the global background.)
    colors.input = background.into();
    colors.selection = selection.into();
    colors.link = accent.into();
    colors.list_active = surface_hover.into();
    colors.list_hover = surface_hover.into();
    colors.popover = popover.into();
    colors.popover_foreground = body.into();
    colors.ring = accent.into();

    // Button aliases: components read `button_*`, not `primary`/`secondary`.
    // Leaving these at the kit's defaults is what turned hovered controls into
    // pure black/white slabs regardless of the paper palette.
    // / 按钮别名：组件读取 `button_*` 而非 `primary`/`secondary`。留着套件
    // 默认值正是悬停时出现纯黑/纯白块的原因。
    colors.button = panel.into();
    colors.button_foreground = body.into();
    colors.button_hover = surface_hover.into();
    colors.button_active = line.into();
    colors.button_primary = accent.into();
    colors.button_primary_hover = primary_hover.into();
    colors.button_primary_active = primary_active.into();
    colors.button_primary_foreground = on_accent.into();
    colors.button_secondary = panel.into();
    colors.button_secondary_hover = surface_hover.into();
    colors.button_secondary_active = line.into();
    colors.button_secondary_foreground = body.into();
}

/// Semantic state hues plus their button aliases. The paper palette owns
/// these too, so danger/warning/success/info controls stay readable in both
/// modes instead of inheriting the kit's high-contrast defaults.
/// / 语义状态色及按钮别名。纸张色板同样接管这些颜色，危险/警告/成功/信息
/// 控件在两种模式下都保持可读，不再继承套件的高对比默认值。
fn apply_semantic_hues(colors: &mut ThemeColor, dark: bool, ink: Rgb) {
    let (
        danger,
        danger_hover,
        danger_active,
        warning,
        warning_hover,
        warning_active,
        success,
        success_hover,
        success_active,
        info,
        info_hover,
        info_active,
    ) = if dark {
        (
            rgb(0xD98A7A),
            rgb(0xE3A091),
            rgb(0xC0786A),
            rgb(0xD9B36A),
            rgb(0xE4C17D),
            rgb(0xC69E55),
            rgb(0x8FBF8A),
            rgb(0xA5D0A0),
            rgb(0x78A873),
            rgb(0x8AAFC4),
            rgb(0xA4C4D6),
            rgb(0x7398AC),
        )
    } else {
        (
            rgb(0xA4483A),
            rgb(0xB65A4A),
            rgb(0x8A3A2E),
            rgb(0x9A6A24),
            rgb(0xB07E32),
            rgb(0x7F5518),
            rgb(0x4F7A4A),
            rgb(0x5F8E59),
            rgb(0x40643C),
            rgb(0x4A6F8A),
            rgb(0x5B829E),
            rgb(0x3A5A72),
        )
    };
    colors.danger = danger.into();
    colors.danger_hover = danger_hover.into();
    colors.danger_active = danger_active.into();
    colors.danger_foreground = ink.into();
    colors.warning = warning.into();
    colors.warning_hover = warning_hover.into();
    colors.warning_active = warning_active.into();
    colors.warning_foreground = ink.into();
    colors.success = success.into();
    colors.success_hover = success_hover.into();
    colors.success_active = success_active.into();
    colors.success_foreground = ink.into();
    colors.info = info.into();
    colors.info_hover = info_hover.into();
    colors.info_active = info_active.into();
    colors.info_foreground = ink.into();

    colors.button_danger = danger.into();
    colors.button_danger_hover = danger_hover.into();
    colors.button_danger_active = danger_active.into();
    colors.button_danger_foreground = ink.into();
    colors.button_warning = warning.into();
    colors.button_warning_hover = warning_hover.into();
    colors.button_warning_active = warning_active.into();
    colors.button_warning_foreground = ink.into();
    colors.button_success = success.into();
    colors.button_success_hover = success_hover.into();
    colors.button_success_active = success_active.into();
    colors.button_success_foreground = ink.into();
    colors.button_info = info.into();
    colors.button_info_hover = info_hover.into();
    colors.button_info_active = info_active.into();
    colors.button_info_foreground = ink.into();
}
