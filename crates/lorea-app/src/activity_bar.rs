//! Labeled workspace rail and honest availability states.
//! / 带文字标签的工作区导航与明确的可用状态。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use crate::workspace::{Workbench, WorkspaceKind};

impl Workbench {
    pub fn render_activity_bar(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut bar = div()
            .v_flex()
            .w(px(72.))
            .flex_none()
            .h_full()
            .items_center()
            .py_4()
            .gap_2()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border);
        for kind in WorkspaceKind::ALL {
            let selected = self.workspace == kind;
            let label = match kind {
                WorkspaceKind::Writing => "写作",
                WorkspaceKind::Materials => "素材",
                WorkspaceKind::Lore => "设定",
                WorkspaceKind::Relations => "关系",
                WorkspaceKind::Timeline => "时间线",
            };
            bar = bar.child(
                div()
                    .id(format!("workspace-{label}"))
                    .v_flex()
                    .items_center()
                    .justify_center()
                    .w(px(56.))
                    .h(px(62.))
                    .gap_1()
                    .rounded_lg()
                    .text_size(px(11.))
                    .text_color(if selected {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .when(selected, |el| el.bg(theme.sidebar_accent))
                    .hover(|style| style.bg(theme.sidebar_accent))
                    .cursor_pointer()
                    .child(Icon::new(kind.icon()).size(px(19.)))
                    .child(label)
                    .tooltip(move |window, cx| {
                        let text = match kind {
                            WorkspaceKind::Writing => "写作工作台",
                            WorkspaceKind::Lore => "设定库：词条、字段与链接",
                            WorkspaceKind::Materials => "素材：来源、摘录与插入正文",
                            WorkspaceKind::Relations => "关系：人物关系的表格与关系图",
                            WorkspaceKind::Timeline => "时间线：架空历法与事件",
                        };
                        gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.select_workspace(kind, cx))),
            );
        }
        let trash_count = self
            .chapters
            .iter()
            .filter(|row| row.deleted_at.is_some())
            .count();
        bar.child(div().flex_1())
            .child(
                div()
                    .id("activity-trash")
                    .v_flex()
                    .items_center()
                    .justify_center()
                    .w(px(56.))
                    .h(px(54.))
                    .gap_1()
                    .rounded_lg()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .hover(|style| style.bg(theme.sidebar_accent))
                    .cursor_pointer()
                    .child(Icon::new(IconName::Trash).size(px(17.)))
                    .child(if trash_count == 0 {
                        "回收站".to_owned()
                    } else {
                        format!("回收站 {trash_count}")
                    })
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(
                            "写作回收站：恢复或永久删除 / Chapter trash",
                        )
                        .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_trash_dialog(window, cx);
                    })),
            )
            .child(
                div()
                    .id("switch-project")
                    .v_flex()
                    .items_center()
                    .justify_center()
                    .w(px(56.))
                    .h(px(54.))
                    .gap_1()
                    .rounded_lg()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .hover(|style| style.bg(theme.sidebar_accent))
                    .cursor_pointer()
                    .child(Icon::new(IconName::ArrowRightLeft).size(px(16.)))
                    .child("项目")
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(
                            "切换项目 · 保存后返回项目首页 / Switch project",
                        )
                        .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.switch_to_home(window, cx))),
            )
            .child(
                div()
                    .id("activity-settings")
                    .v_flex()
                    .items_center()
                    .justify_center()
                    .w(px(56.))
                    .h(px(48.))
                    .gap_1()
                    .rounded_lg()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .hover(|style| style.bg(theme.sidebar_accent))
                    .cursor_pointer()
                    .child(Icon::new(IconName::Settings).size(px(16.)))
                    .child("设置")
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(
                            "字号、行距、正文宽与主题 / Typography and theme",
                        )
                        .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx))),
            )
            .into_any_element()
    }

    pub fn select_workspace(&mut self, kind: WorkspaceKind, cx: &mut Context<Self>) {
        if self.workspace != kind {
            self.workspace = kind;
            self.sidebar_open = true;
            if kind == WorkspaceKind::Lore {
                self.reload_lore(cx);
            }
            if kind == WorkspaceKind::Materials {
                self.reload_materials(cx);
            }
            if kind == WorkspaceKind::Relations {
                self.reload_relations(cx);
            }
            if kind == WorkspaceKind::Timeline {
                self.reload_timeline(cx);
            }
            cx.notify();
        }
    }

    pub fn render_workspace_placeholder(
        &self,
        kind: WorkspaceKind,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let description = match kind {
            WorkspaceKind::Materials => "收集来源文档，整理摘录与写作素材。",
            WorkspaceKind::Lore => "管理人物、地点、组织与世界观词条。",
            WorkspaceKind::Relations => "人物之间的关系及其正文证据。",
            WorkspaceKind::Timeline => "按故事时间梳理事件与人物经历。",
            WorkspaceKind::Writing => "",
        };
        crate::motion::fade_in(
            gpui_kit::SharedString::from(format!("workspace-enter-{:?}", kind)),
            div()
                .v_flex()
                .h_full()
                .p_5()
                .gap_4()
                .bg(theme.sidebar)
                .child(Icon::new(kind.icon()).text_color(theme.accent))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(kind.label()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child("尚未实现"),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.muted_foreground)
                        .child(description),
                )
                .child(
                    Button::new("return-writing")
                        .outline()
                        .small()
                        .label("返回写作")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_workspace(WorkspaceKind::Writing, cx)
                        })),
                ),
        )
    }
}
