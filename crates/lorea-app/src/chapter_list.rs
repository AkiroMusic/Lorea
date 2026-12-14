//! Chapter sidebar per plan §3.3: list active chapters ordered by
//! `sort_order`, create/rename via dialogs, soft delete into a collapsed
//! trash section at the bottom, restore, and reorder.
//!
//! Reordering: gpui-kit v0.9.1 ships no drag-reorder list component
//! (`ListDelegate` has no move/drag hooks), so v1 falls back to explicit
//! up/down move buttons backed by `Store::reorder_chapters` full-permutation
//! writes. Recorded as a deviation in the phase report.
//!
//! / 章节侧栏：按 sort_order 列出活动章节，新建/重命名走对话框，软删除进入底部
//! 折叠的回收站，支持恢复与排序。套件无拖拽排序组件，v1 用上移/下移按钮代替。

use gpui_kit::SharedString;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnimationExt as _, AnyElement, AppContext as _, Context, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};
use lorea_store::ChapterRow;
use uuid::Uuid;

use crate::context_menu::{ContextMenuItem, context_menu};
use crate::history::HISTORY_LIMIT;
use crate::workspace::Workbench;

/// Inline rename target in the outline. / 大纲中的内联重命名目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutlineRenameTarget {
    Chapter(String),
    Group(String),
}

/// Drag payload for chapter reordering. / 章节拖拽负载。
#[derive(Clone)]
struct DraggedChapter {
    id: String,
    title: String,
}

/// Where a drag currently hovers: the target chapter and whether the pointer
/// is on its lower half (insert after) or upper half (insert before).
/// / 当前拖拽悬停位置：目标章节，以及指针位于下半（插入其后）还是上半（其前）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterDropTarget {
    pub chapter_id: String,
    pub after: bool,
}

/// Row-shaped drag preview under the pointer, close to the destination row so
/// the gesture reads as moving a chapter rather than dragging a tag.
/// / 指针下的行形拖拽预览，接近目标行外观，让手势读作“移动章节”而非拖动标签。
struct DraggedChapterPreview {
    title: String,
}

impl Render for DraggedChapterPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .w(px(208.))
            .h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.primary)
            .bg(theme.background)
            .opacity(0.96)
            .text_size(px(13.))
            .child(gpui_kit::component::Icon::new(IconName::FileText).size(px(14.)))
            .child(div().min_w_0().truncate().child(self.title.clone()))
    }
}

/// Drag payload for re-parenting a group. / 分组换父级的拖拽负载。
#[derive(Clone)]
struct DraggedChapterGroup {
    id: String,
    title: String,
}

/// Folder-shaped preview when dragging a group. / 拖动分组时的文件夹形预览。
struct DraggedGroupPreview(String);

impl Render for DraggedGroupPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .w(px(208.))
            .h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.primary)
            .bg(theme.background)
            .opacity(0.96)
            .text_size(px(13.))
            .child(gpui_kit::component::Icon::new(IconName::FolderOpen).size(px(15.)))
            .child(div().min_w_0().truncate().child(self.0.clone()))
    }
}

/// Full-width insertion indicator with breathing room: the gap itself is part
/// of the drop preview, so dropping on a row half is forgiving.
/// / 全宽插入指示器，带宽裕空隙；空隙本身属于投放预览，落在行的任意一半都宽松。
fn insertion_indicator(theme: &gpui_kit::component::theme::ThemeColor) -> AnyElement {
    div()
        .h(px(10.))
        .w_full()
        .px_2()
        .flex()
        .items_center()
        .child(div().h(px(2.)).w_full().rounded(px(1.)).bg(theme.primary))
        .into_any_element()
}

/// Builds a stable, unique element id for per-chapter controls.
/// / 为每章控件生成稳定且唯一的元素 ID。
fn row_element_id(kind: &str, chapter_id: &str) -> SharedString {
    SharedString::from(format!("{kind}-{chapter_id}"))
}

/// Quiet hint row used by empty/collapsed outline sections.
/// / 大纲空态或折叠时使用的安静提示行。
fn sidebar_hint(theme: &gpui_kit::component::theme::ThemeColor, text: &str) -> AnyElement {
    div()
        .px_3()
        .py_2()
        .text_size(px(11.))
        .text_color(theme.muted_foreground)
        .child(text.to_owned())
        .into_any_element()
}

impl Workbench {
    /// Project heading and a macOS-style outline: volumes (or the flat list
    /// when no volumes exist) with collapsible groups, indented chapters and a
    /// dedicated sidebar-collapse control. / 项目标题与 macOS 式大纲：卷（无卷时
    /// 为平铺列表）可折叠，章节缩进；提供明确的侧栏收起按钮。
    pub fn render_chapter_sidebar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let active_id = self.active.clone();
        let chapters_open = self.chapters_open;
        let active: Vec<ChapterRow> = self
            .chapters
            .iter()
            .filter(|row| row.deleted_at.is_none())
            .cloned()
            .collect();
        let active_count = active.len();
        let groups = self.chapter_groups.clone();
        let mut outline = div()
            .id("chapter-list-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(2.))
            .py_2()
            // Dropping on blank list space reaches no row/header on_drop; this
            // catch-all only clears the insertion indicator.
            // / 落在列表空白处不经过任何行/卷头的 on_drop；此兜底仅清除插入指示线。
            .on_drop::<DraggedChapter>({
                let entity = cx.entity();
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.chapter_drag_target = None;
                        cx.notify();
                    });
                }
            });
        if !chapters_open {
            outline = outline.child(sidebar_hint(&theme, "章节已折叠 / Chapters collapsed"));
        } else if groups.is_empty() {
            if active.is_empty() {
                outline = outline.child(sidebar_hint(&theme, "暂无章节 / No chapters"));
            }
            for row in &active {
                outline = outline.child(
                    div()
                        .pl(px(20.))
                        .child(self.render_chapter_row(row, &active_id, cx)),
                );
            }
        } else {
            let mut roots: Vec<&lorea_store::ChapterGroupRow> = groups
                .iter()
                .filter(|group| group.parent_id.is_none())
                .collect();
            roots.sort_by_key(|group| group.sort_order);
            for group in roots {
                outline = outline.child(
                    self.render_chapter_group_subtree(group, 0, &active, &groups, &active_id, cx),
                );
            }
            let ungrouped: Vec<&ChapterRow> =
                active.iter().filter(|row| row.group_id.is_none()).collect();
            for row in ungrouped {
                outline = outline.child(
                    div()
                        .pl(px(20.))
                        .child(self.render_chapter_row(row, &active_id, cx)),
                );
            }
        }

        let new_group_entity = cx.entity();
        let root_group_entity = cx.entity();
        let project_info_entity = cx.entity();
        let project_folder_entity = cx.entity();
        let plus_action_entity = cx.entity();
        let collapse_action_entity = cx.entity();
        let manuscript_import_entity = cx.entity();
        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            // Project identity is a separate card, not part of the manuscript
            // tree. / 项目信息是独立卡片，不属于正文文件树。
            .child(
                div()
                    .v_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .m_2()
                    .p_3()
                    .rounded(px(8.))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child("项目 / Project"),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("project-info-edit")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Pen)
                                    .tooltip("编辑项目名称、作者与简介 / Edit project info")
                                    .on_click(move |_, window, cx| {
                                        project_info_entity.update(cx, |this, cx| {
                                            this.open_project_info_dialog(window, cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new("project-card-folder")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::FolderOpen)
                                    .tooltip("在系统文件管理器中打开项目 / Open project folder")
                                    .on_click(move |_, _, cx| {
                                        let display =
                                            project_folder_entity.read(cx).project.paths.display();
                                        cx.open_with_system(&std::path::PathBuf::from(display));
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.project_title.clone()),
                    )
                    .when(!self.project_author.is_empty(), |card| {
                        card.child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(format!("作者 / Author · {}", self.project_author)),
                        )
                    })
                    .when(!self.project_description.is_empty(), |card| {
                        card.child(
                            div()
                                .line_clamp(2)
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(self.project_description.clone()),
                        )
                    }),
            )
            // Root of the file tree. / 文件树根节点。
            .child(
                div()
                    .id("outline-root")
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .mx_2()
                    .px_2()
                    .py(px(4.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.list_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.chapters_open = !this.chapters_open;
                        cx.notify();
                    }))
                    .on_drop::<DraggedChapter>({
                        let entity = cx.entity();
                        move |drag, _, cx| {
                            entity.update(cx, |this, cx| {
                                this.move_chapter_to_group(&drag.id, None, cx)
                            });
                        }
                    })
                    .on_drop::<DraggedChapterGroup>({
                        let entity = cx.entity();
                        move |drag, _, cx| {
                            entity.update(cx, |this, cx| {
                                this.move_chapter_group_into(&drag.id, None, cx)
                            });
                        }
                    })
                    .child(
                        div().w(px(14.)).flex_shrink_0().child(
                            gpui_kit::component::Icon::new(if chapters_open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .xsmall(),
                        ),
                    )
                    .child(
                        gpui_kit::component::Icon::new(if chapters_open {
                            IconName::FolderOpen
                        } else {
                            IconName::Folder
                        })
                        .xsmall(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("正文 / Manuscript"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(active_count.to_string()),
                    )
                    .child(
                        div()
                            .id("outline-root-actions")
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                Button::new("outline-new")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .tooltip("新建章节或卷 / New chapter or volume")
                                    .dropdown_menu(move |menu, _, _| {
                                        let chapter_entity = plus_action_entity.clone();
                                        let group_entity = new_group_entity.clone();
                                        let root_entity = root_group_entity.clone();
                                        let import_entity = manuscript_import_entity.clone();
                                        menu.item(PopupMenuItem::new("新建章节").on_click(
                                            move |_, window, cx| {
                                                chapter_entity.update(cx, |this, cx| {
                                                    this.create_chapter_inline(window, cx)
                                                });
                                            },
                                        ))
                                        .item(PopupMenuItem::new("新建卷（当前层级）").on_click(
                                            move |_, window, cx| {
                                                group_entity.update(cx, |this, cx| {
                                                    let parent =
                                                        this.selected_chapter_group.clone();
                                                    this.create_group_inline(parent, window, cx)
                                                });
                                            },
                                        ))
                                        .item(PopupMenuItem::new("新建根级卷").on_click(
                                            move |_, window, cx| {
                                                root_entity.update(cx, |this, cx| {
                                                    this.create_group_inline(None, window, cx)
                                                });
                                            },
                                        ))
                                        .item(
                                            PopupMenuItem::new("导入旧稿…").on_click(
                                                move |_, window, cx| {
                                                    import_entity.update(cx, |this, cx| {
                                                        this.open_manuscript_import(window, cx)
                                                    });
                                                },
                                            ),
                                        )
                                    }),
                            )
                            .child(
                                Button::new("collapse-chapter-sidebar")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::PanelLeftClose)
                                    .tooltip("收起侧栏 / Collapse sidebar")
                                    .on_click(move |_, window, cx| {
                                        collapse_action_entity
                                            .update(cx, |this, cx| this.toggle_sidebar(window, cx));
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(outline.with_animation(
                        "chapters-section-enter",
                        crate::motion::motion(),
                        |list, delta| list.opacity(0.85 + 0.15 * delta),
                    )),
            )
            .into_any_element()
    }

    /// Recursively renders one group, its child groups and its chapters.
    /// / 递归渲染一个分组、其子分组与直属章节。
    fn render_chapter_group_subtree(
        &self,
        group: &lorea_store::ChapterGroupRow,
        depth: usize,
        active: &[ChapterRow],
        groups: &[lorea_store::ChapterGroupRow],
        active_id: &Option<String>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let rows: Vec<&ChapterRow> = active
            .iter()
            .filter(|row| row.group_id.as_deref() == Some(group.id.as_str()))
            .collect();
        let mut children: Vec<&lorea_store::ChapterGroupRow> = groups
            .iter()
            .filter(|child| child.parent_id.as_deref() == Some(group.id.as_str()))
            .collect();
        children.sort_by_key(|child| child.sort_order);
        let total = rows.len()
            + children
                .iter()
                .map(|child| self.count_group_chapters(&child.id, active, groups))
                .sum::<usize>();
        let mut container = div()
            .v_flex()
            .gap(px(1.))
            .child(self.render_chapter_group_header(Some(group), total, depth, cx));
        if self.collapsed_chapters.contains(&group.id) {
            return container.into_any_element();
        }
        if rows.is_empty() && children.is_empty() {
            container =
                container.child(sidebar_hint(&theme, "空卷 · 拖入章节或新建 / Empty volume"));
        }
        for child in children {
            container = container.child(self.render_chapter_group_subtree(
                child,
                depth + 1,
                active,
                groups,
                active_id,
                cx,
            ));
        }
        for row in rows {
            container = container.child(
                div()
                    .pl(px(20. + depth as f32 * 22.))
                    .child(self.render_chapter_row(row, active_id, cx)),
            );
        }
        container.into_any_element()
    }

    /// Total chapters in a group and all of its descendants.
    /// / 分组及其全部后代的章节总数。
    fn count_group_chapters(
        &self,
        group_id: &str,
        active: &[ChapterRow],
        groups: &[lorea_store::ChapterGroupRow],
    ) -> usize {
        let direct = active
            .iter()
            .filter(|row| row.group_id.as_deref() == Some(group_id))
            .count();
        let children: usize = groups
            .iter()
            .filter(|child| child.parent_id.as_deref() == Some(group_id))
            .map(|child| self.count_group_chapters(&child.id, active, groups))
            .sum();
        direct + children
    }

    /// One volume header (or the ungrouped section). Clicking toggles the
    /// group and selects it as the target for new chapters; dropping a chapter
    /// appends it to this group. / 一个卷头（或未分卷区）。点击切换折叠并选中为
    /// 新建章节目标；拖入章节则追加到该卷。
    fn render_chapter_group_header(
        &self,
        group: Option<&lorea_store::ChapterGroupRow>,
        count: usize,
        depth: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = group.map(|group| group.id.clone()).unwrap_or_default();
        let collapsed = self.collapsed_chapters.contains(&key);
        let selected = self.selected_chapter_group == group.map(|group| group.id.clone());
        let title = group
            .map(|group| group.title.clone())
            .unwrap_or_else(|| "未分卷 / Ungrouped".to_owned());
        let renaming = group.is_some_and(|group| {
            self.outline_rename_target
                == Some(crate::chapter_list::OutlineRenameTarget::Group(
                    group.id.clone(),
                ))
        });
        let title_element: AnyElement = if renaming {
            div()
                .id("outline-inline-rename")
                .flex_1()
                .min_w_0()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(Input::new(&self.outline_rename_input))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .child(title.clone())
                .into_any_element()
        };
        let entity = cx.entity();
        let group_id = group.map(|group| group.id.clone());
        let header = div()
            .id(if let Some(group) = group {
                format!("chapter-group-{}", group.id)
            } else {
                "chapter-group-ungrouped".to_owned()
            })
            .h_flex()
            .items_center()
            .gap_1()
            .mx_2()
            .px_2()
            .pl(px(6. + depth as f32 * 22.))
            .py(px(4.))
            .rounded(px(4.))
            .when(selected, |row| row.bg(theme.list_active))
            .hover(|style| style.bg(theme.list_hover))
            .cursor_pointer()
            .when_some(
                group.map(|group| (group.id.clone(), group.title.clone())),
                |header, (drag_id, drag_title)| {
                    header.on_drag(
                        DraggedChapterGroup {
                            id: drag_id,
                            title: drag_title,
                        },
                        |drag, _, _, cx| cx.new(|_| DraggedGroupPreview(drag.title.clone())),
                    )
                },
            )
            .on_drop::<DraggedChapterGroup>({
                let entity = entity.clone();
                let target_group = group_id.clone();
                move |drag, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.move_chapter_group_into(&drag.id, target_group.clone(), cx)
                    });
                }
            })
            .on_click({
                let entity = entity.clone();
                let key = key.clone();
                let group_id = group_id.clone();
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.selected_chapter_group = group_id.clone();
                        if !this.collapsed_chapters.remove(&key) {
                            this.collapsed_chapters.insert(key.clone());
                        }
                        cx.notify();
                    });
                }
            })
            .on_drop::<DraggedChapter>({
                let entity = entity.clone();
                let group_id = group_id.clone();
                move |drag, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.move_chapter_to_group(&drag.id, group_id.clone(), cx)
                    });
                }
            })
            .child(
                div().w(px(14.)).flex_shrink_0().child(
                    gpui_kit::component::Icon::new(if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .xsmall(),
                ),
            )
            .child(
                gpui_kit::component::Icon::new(if collapsed {
                    IconName::Folder
                } else {
                    IconName::FolderOpen
                })
                .xsmall(),
            )
            .child(
                div()
                    .px_1()
                    .rounded(px(2.))
                    .bg(theme.list_hover)
                    .text_size(px(9.))
                    .text_color(theme.muted_foreground)
                    .child(if depth == 0 { "卷" } else { "子卷" }),
            )
            .child(title_element)
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child(count.to_string()),
            );
        let header = match group {
            Some(group) => {
                let menu_entity = cx.entity();
                let menu_id = group.id.clone();
                let parent_id = group.parent_id.clone();
                let positions: Vec<&str> = self
                    .chapter_groups
                    .iter()
                    .filter(|group| group.parent_id == parent_id)
                    .map(|group| group.id.as_str())
                    .collect();
                let position = positions.iter().position(|id| *id == group.id);
                let can_up = position.is_some_and(|index| index > 0);
                let can_down = position.is_some_and(|index| index + 1 < positions.len());
                header.child(
                    div()
                        .id(format!("chapter-group-menu-boundary-{}", group.id))
                        .flex_shrink_0()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            Button::new(format!("chapter-group-menu-{}", group.id))
                                .ghost()
                                .xsmall()
                                .label("⋯")
                                .tooltip("卷操作 / Volume actions")
                                .dropdown_menu(move |menu, _, _| {
                                    let add_entity = menu_entity.clone();
                                    let add_group = menu_id.clone();
                                    let child_entity = menu_entity.clone();
                                    let child_group = menu_id.clone();
                                    let root_entity = menu_entity.clone();
                                    let root_id = menu_id.clone();
                                    let has_parent = parent_id.is_some();
                                    let rename_entity = menu_entity.clone();
                                    let rename_id = menu_id.clone();
                                    let up_entity = menu_entity.clone();
                                    let up_id = menu_id.clone();
                                    let down_entity = menu_entity.clone();
                                    let down_id = menu_id.clone();
                                    let delete_entity = menu_entity.clone();
                                    let delete_id = menu_id.clone();
                                    menu.item(
                                        PopupMenuItem::new("新建章节")
                                            .icon(IconName::Plus)
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                add_entity.update(cx, |this, cx| {
                                                    this.selected_chapter_group =
                                                        Some(add_group.clone());
                                                    this.create_chapter_inline(window, cx);
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("新建子卷")
                                            .icon(IconName::Plus)
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                child_entity.update(cx, |this, cx| {
                                                    this.create_group_inline(
                                                        Some(child_group.clone()),
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    )
                                    .separator()
                                    .item(
                                        PopupMenuItem::new("重命名卷…")
                                            .icon(IconName::Pen)
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                rename_entity.update(cx, |this, cx| {
                                                    this.start_group_rename(&rename_id, window, cx);
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("上移")
                                            .icon(IconName::ArrowUp)
                                            .disabled(!can_up)
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                up_entity.update(cx, |this, cx| {
                                                    this.move_chapter_group(&up_id, -1, cx)
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("下移")
                                            .icon(IconName::ArrowDown)
                                            .disabled(!can_down)
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                down_entity.update(cx, |this, cx| {
                                                    this.move_chapter_group(&down_id, 1, cx)
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("移到根级")
                                            .icon(IconName::ArrowUp)
                                            .disabled(!has_parent)
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                root_entity.update(cx, |this, cx| {
                                                    this.move_chapter_group_into(&root_id, None, cx)
                                                });
                                            }),
                                    )
                                    .separator()
                                    .item(
                                        PopupMenuItem::new("删除卷…")
                                            .icon(IconName::Trash)
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                delete_entity.update(cx, |this, cx| {
                                                    this.confirm_delete_chapter_group(
                                                        &delete_id, window, cx,
                                                    )
                                                });
                                            }),
                                    )
                                }),
                        ),
                )
            }
            None => header,
        };
        let context_entity = cx.entity();
        let context_id = group_id.clone();
        let context_is_group = group.is_some();
        context_menu(
            if let Some(group) = group {
                format!("chapter-group-context-{}", group.id)
            } else {
                "chapter-group-context-ungrouped".to_owned()
            },
            header.into_any_element(),
            {
                let mut items = vec![ContextMenuItem::new("新建章节", {
                    let entity = context_entity.clone();
                    let id = context_id.clone();
                    move |window, cx| {
                        entity.update(cx, |this, cx| {
                            this.selected_chapter_group = id.clone();
                            this.create_chapter_inline(window, cx);
                        });
                    }
                })];
                if context_is_group {
                    let child_entity = context_entity.clone();
                    let child_id = context_id.clone().unwrap_or_default();
                    items.push(ContextMenuItem::new("新建子卷", move |window, cx| {
                        child_entity.update(cx, |this, cx| {
                            this.create_group_inline(Some(child_id.clone()), window, cx);
                        });
                    }));
                    let rename_entity = context_entity.clone();
                    let rename_id = context_id.clone().unwrap_or_default();
                    items.push(ContextMenuItem::new(
                        "重命名卷…",
                        move |window, cx| {
                            rename_entity.update(cx, |this, cx| {
                                this.start_group_rename(&rename_id, window, cx);
                            });
                        },
                    ));
                    let delete_entity = context_entity.clone();
                    let delete_id = context_id.clone().unwrap_or_default();
                    items.push(
                        ContextMenuItem::new("删除卷…", move |window, cx| {
                            delete_entity.update(cx, |this, cx| {
                                this.confirm_delete_chapter_group(&delete_id, window, cx);
                            });
                        })
                        .danger(),
                    );
                }
                items
            },
        )
    }

    /// Chapter selection and compact actions with isolated click propagation.
    /// / 章节选择与紧凑操作菜单隔离，避免菜单点击触发切章。
    fn render_chapter_row(
        &self,
        row: &ChapterRow,
        active_id: &Option<String>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = row.id.clone();
        let is_active = active_id.as_deref() == Some(row.id.as_str());
        let entity = cx.entity();
        let active_rows: Vec<_> = self
            .chapters
            .iter()
            .filter(|chapter| chapter.deleted_at.is_none() && chapter.group_id == row.group_id)
            .collect();
        let position = active_rows.iter().position(|chapter| chapter.id == row.id);
        let can_move_up = position.is_some_and(|index| index > 0);
        let can_move_down = position.is_some_and(|index| index + 1 < active_rows.len());
        let title = row.title.clone();
        let renaming = self.outline_rename_target
            == Some(crate::chapter_list::OutlineRenameTarget::Chapter(
                row.id.clone(),
            ));
        let title_element: AnyElement = if renaming {
            div()
                .id("outline-inline-rename")
                .flex_1()
                .min_w_0()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(Input::new(&self.outline_rename_input))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .when(is_active, |title| title.font_weight(FontWeight::MEDIUM))
                .child(title.clone())
                .into_any_element()
        };
        let context_entity = entity.clone();
        let context_id = id.clone();
        let drop_before = self
            .chapter_drag_target
            .as_ref()
            .is_some_and(|target| target.chapter_id == id && !target.after);
        let drop_after = self
            .chapter_drag_target
            .as_ref()
            .is_some_and(|target| target.chapter_id == id && target.after);

        let row_element = div()
            .id(row_element_id("chapter-row", &row.id))
            .h_flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .mx_2()
            .px_2()
            .py(px(5.))
            .min_h(px(30.))
            .rounded(px(3.))
            .border_l_2()
            .border_color(if is_active {
                theme.primary
            } else {
                theme.sidebar
            })
            .when(is_active, |row_el| row_el.bg(theme.list_active))
            .hover(|style| style.bg(theme.list_hover))
            .cursor_pointer()
            .on_drag(
                DraggedChapter {
                    id: id.clone(),
                    title: row.title.clone(),
                },
                |drag, _, _, cx| {
                    cx.new(|_| DraggedChapterPreview {
                        title: drag.title.clone(),
                    })
                },
            )
            // Whole-row hit area: the pointer's half decides before/after, so
            // there is no narrow gap to hit. / 整行投放区：指针所在半区决定
            // 前/后，无需瞄准狭窄缝隙。
            .on_drag_move::<DraggedChapter>({
                let entity = entity.clone();
                let target_id = id.clone();
                move |event, _, cx| {
                    // Listeners fire for every move in the window; only this
                    // row's own bounds decide the insertion point (otherwise
                    // the last writer pins the indicator to the final row).
                    // / 监听器对窗口内每次移动都触发；仅本行 bounds 决定插入点，
                    // 否则最后写入者会把指示线钉在最后一行。
                    if !event.bounds.contains(&event.event.position) {
                        return;
                    }
                    let after = event.event.position.y > event.bounds.center().y;
                    entity.update(cx, |this, cx| {
                        let target = ChapterDropTarget {
                            chapter_id: target_id.clone(),
                            after,
                        };
                        if this.chapter_drag_target.as_ref() != Some(&target) {
                            this.chapter_drag_target = Some(target);
                            cx.notify();
                        }
                    });
                }
            })
            .on_drop::<DraggedChapter>({
                let entity = entity.clone();
                let target_id = id.clone();
                move |drag, _, cx| {
                    entity.update(cx, |this, cx| {
                        let after = this
                            .chapter_drag_target
                            .as_ref()
                            .filter(|target| target.chapter_id == target_id)
                            .map(|target| target.after)
                            .unwrap_or_else(|| {
                                // Fallback when no move event preceded the
                                // drop: keep the old downward=>after rule.
                                // / 无移动事件时沿用“向下落在其后”的旧规则。
                                this.chapters
                                    .iter()
                                    .filter(|row| row.deleted_at.is_none())
                                    .position(|row| row.id == drag.id)
                                    .zip(
                                        this.chapters
                                            .iter()
                                            .filter(|row| row.deleted_at.is_none())
                                            .position(|row| row.id == target_id),
                                    )
                                    .is_some_and(|(from, to)| from < to)
                            });
                        this.reorder_chapter_at(&drag.id, &target_id, after, cx)
                    });
                }
            })
            .on_click({
                let id = id.clone();
                let entity = entity.clone();
                move |_, window, cx| {
                    entity.update(cx, |this, cx| this.switch_chapter(&id, window, cx));
                }
            })
            .child(
                div()
                    .w(px(16.))
                    .flex_shrink_0()
                    .child(gpui_kit::component::Icon::new(IconName::FileText).xsmall()),
            )
            .child(
                div()
                    .px_1()
                    .rounded(px(2.))
                    .bg(theme.list_hover)
                    .text_size(px(9.))
                    .text_color(theme.muted_foreground)
                    .child("章"),
            )
            .child(
                div()
                    .w(px(16.))
                    .flex_shrink_0()
                    .text_size(px(9.))
                    .text_color(theme.muted_foreground)
                    .child(format!("{:02}", position.unwrap_or(0) + 1)),
            )
            .child(title_element)
            .child(
                div()
                    .id(row_element_id("chapter-menu-boundary", &row.id))
                    .flex_shrink_0()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new(row_element_id("chapter-menu", &row.id))
                            .ghost()
                            .xsmall()
                            .label("⋯")
                            .tooltip("章节操作")
                            .dropdown_menu(move |menu, _, _| {
                                let rename_id = id.clone();
                                let rename_entity = entity.clone();
                                let up_id = id.clone();
                                let up_entity = entity.clone();
                                let down_id = id.clone();
                                let down_entity = entity.clone();
                                let trash_id = id.clone();
                                let trash_entity = entity.clone();
                                menu.item(
                                    PopupMenuItem::new("重命名").icon(IconName::Pen).on_click(
                                        move |_, window, cx| {
                                            cx.stop_propagation();
                                            rename_entity.update(cx, |this, cx| {
                                                this.start_chapter_rename(&rename_id, window, cx);
                                            });
                                        },
                                    ),
                                )
                                .separator()
                                .item(
                                    PopupMenuItem::new("上移")
                                        .icon(IconName::ArrowUp)
                                        .disabled(!can_move_up)
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            up_entity.update(cx, |this, cx| {
                                                this.move_chapter(&up_id, -1, cx)
                                            });
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new("下移")
                                        .icon(IconName::ArrowDown)
                                        .disabled(!can_move_down)
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            down_entity.update(cx, |this, cx| {
                                                this.move_chapter(&down_id, 1, cx)
                                            });
                                        }),
                                )
                                .separator()
                                .item(
                                    PopupMenuItem::new("移入回收站")
                                        .icon(IconName::Trash)
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            trash_entity.update(cx, |this, cx| {
                                                this.trash_chapter(&trash_id, window, cx)
                                            });
                                        }),
                                )
                            }),
                    ),
            )
            .into_any_element();

        // Right-click menu mirrors the ⋯ menu: every row action is reachable
        // without aiming at the small button. / 右键菜单与 ⋯ 菜单一致：无需
        // 瞄准小按钮即可访问整行操作。
        let open_entity = context_entity.clone();
        let open_id = context_id.clone();
        let rename_entity = context_entity.clone();
        let rename_id = context_id.clone();
        let trash_entity = context_entity.clone();
        let trash_id = context_id.clone();
        let row_with_menu = context_menu(
            row_element_id("chapter-context", &row.id),
            row_element.into_any_element(),
            vec![
                ContextMenuItem::new("打开章节", move |window, cx| {
                    open_entity.update(cx, |this, cx| {
                        this.switch_chapter(&open_id, window, cx);
                    });
                }),
                ContextMenuItem::new("重命名…", move |window, cx| {
                    rename_entity.update(cx, |this, cx| {
                        this.start_chapter_rename(&rename_id, window, cx);
                    });
                }),
                ContextMenuItem::new("移到回收站", move |window, cx| {
                    trash_entity.update(cx, |this, cx| {
                        this.trash_chapter(&trash_id, window, cx);
                    });
                })
                .danger(),
            ],
        );

        div()
            .v_flex()
            .w_full()
            .when(drop_before, |wrapper| {
                wrapper.child(insertion_indicator(&theme))
            })
            .child(row_with_menu)
            .when(drop_after, |wrapper| {
                wrapper.child(insertion_indicator(&theme))
            })
            .into_any_element()
    }

    /// Moves a dragged chapter to a target row's upper (`after == false`) or
    /// lower (`after == true`) half. The store rewrites one full permutation
    /// transaction. / 把拖拽章节放到目标行上半（其前）或下半（其后）；存储层
    /// 以单事务重写完整排列。
    pub fn reorder_chapter_at(
        &mut self,
        source_id: &str,
        target_id: &str,
        after: bool,
        cx: &mut Context<Self>,
    ) {
        if source_id == target_id {
            self.chapter_drag_target = None;
            cx.notify();
            return;
        }
        let Some(source) = self
            .chapters
            .iter()
            .find(|row| row.id == source_id && row.deleted_at.is_none())
            .cloned()
        else {
            self.chapter_drag_target = None;
            cx.notify();
            return;
        };
        let Some(target) = self
            .chapters
            .iter()
            .find(|row| row.id == target_id && row.deleted_at.is_none())
            .cloned()
        else {
            self.chapter_drag_target = None;
            cx.notify();
            return;
        };
        let target_group = target.group_id.clone();
        if source.group_id != target_group
            && let Err(error) = self
                .project
                .store
                .set_chapter_group(source_id, target_group.as_deref())
        {
            self.status_message = format!("归入卷失败 / Move to volume failed: {error}");
            self.chapter_drag_target = None;
            cx.notify();
            return;
        }
        // Reorder only the target volume's siblings; other volumes keep their
        // local order. / 只重排目标卷内的同级章节，其他卷顺序不变。
        let mut siblings: Vec<String> = self
            .chapters
            .iter()
            .filter(|row| {
                row.deleted_at.is_none() && row.id != source_id && row.group_id == target_group
            })
            .map(|row| row.id.clone())
            .collect();
        let target_position = siblings
            .iter()
            .position(|id| id == target_id)
            .unwrap_or(siblings.len());
        let insert_at = if after {
            target_position + 1
        } else {
            target_position
        };
        siblings.insert(insert_at.min(siblings.len()), source_id.to_owned());
        let refs: Vec<&str> = siblings.iter().map(String::as_str).collect();
        match self
            .project
            .store
            .reorder_group_chapters(target_group.as_deref(), &refs)
        {
            Ok(()) => {
                if let Some(group_id) = &target_group {
                    self.collapsed_chapters.remove(group_id);
                }
                self.selected_chapter_group = target_group;
                self.reload_chapters(cx);
                self.status_message = "章节顺序已更新 / Chapter order updated".to_owned();
            }
            Err(error) => {
                self.status_message = format!("章节排序失败 / Reorder failed: {error}");
            }
        }
        self.chapter_drag_target = None;
        cx.notify();
    }

    /// Compatibility wrapper for callers that only know the target row: a
    /// downward drag lands after the target, an upward drag before it.
    /// / 仅知道目标行的兼容入口：向下拖其后、向上拖其前。
    pub fn reorder_chapter_onto(
        &mut self,
        source_id: &str,
        target_id: &str,
        cx: &mut Context<Self>,
    ) {
        let ordered: Vec<&str> = self
            .chapters
            .iter()
            .filter(|row| row.deleted_at.is_none())
            .map(|row| row.id.as_str())
            .collect();
        let after = ordered
            .iter()
            .position(|id| *id == source_id)
            .zip(ordered.iter().position(|id| *id == target_id))
            .is_some_and(|(from, to)| from < to);
        self.reorder_chapter_at(source_id, target_id, after, cx);
    }

    /// Opens the permanent-delete confirmation dialog: chapter title plus the
    /// anchor count from `Store::count_anchors`, destructive emphasis on the
    /// confirm button. The copy also discloses that every history checkpoint
    /// (up to `HISTORY_LIMIT`) is cascade-cleared with the document.
    /// Chapters outside the trash are refused here and surface a status-bar
    /// error instead of a dialog.
    /// 打开永久删除确认对话框：展示章节标题与 `Store::count_anchors` 统计的
    /// 锚点数量，确认按钮使用破坏性强调；文案同时披露文档删除时会级联清空
    /// 全部历史检查点（最多 `HISTORY_LIMIT` 条）。不在回收站的章节在此拒绝，
    /// 仅报状态栏错误，不弹对话框。
    pub fn open_permanent_delete_dialog(
        &mut self,
        chapter_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self
            .chapters
            .iter()
            .find(|row| row.id == chapter_id)
            .cloned()
        else {
            self.status_message =
                format!("Unknown chapter; cannot delete permanently: {chapter_id}");
            cx.notify();
            return;
        };
        if row.deleted_at.is_none() {
            self.status_message =
                "Only trashed chapters can be permanently deleted. / 只有回收站中的章节才能永久删除。"
                    .to_owned();
            cx.notify();
            return;
        }
        let anchor_count = match self.project.store.count_anchors(&row.document_id) {
            Ok(count) => count,
            Err(error) => {
                self.status_message = format!("Count anchors failed: {error}");
                cx.notify();
                return;
            }
        };
        let entity = cx.entity();
        let chapter_id = chapter_id.to_owned();
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let chapter_id = chapter_id.clone();
            let row = row.clone();
            let anchor_count = anchor_count;
            alert
                .title("永久删除章节 / Delete chapter permanently")
                .content(move |content, _, _| {
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(row.title.clone()),
                        )
                        .child(div().child(format!(
                            "将同时删除其正文、{anchor_count} 条批注与链接锚点，以及全部历史\
                                 检查点（最多 {HISTORY_LIMIT} 条）/ This permanently deletes \
                                 the body, {anchor_count} annotation and link anchors, and \
                                 every history checkpoint (up to {HISTORY_LIMIT})"
                        )))
                })
                .ok_text("彻底删除 / Delete forever")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, _window, cx| {
                    entity.update(cx, |this, cx| {
                        this.permanently_delete_chapter(&chapter_id, cx)
                    });
                    true
                })
        });
    }

    /// Opens the new-chapter dialog. The input entity is created before
    /// opening (dialog builders re-run on rebuild).
    /// 打开新建章节对话框；输入实体先于对话框创建。
    pub fn open_new_chapter_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Chapter title / 章节标题"));
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            dialog
                .title("New chapter / 新建章节")
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("dialog-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("dialog-ok")
                                .label("确定 / OK")
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let title = footer_input.read(cx).value().trim().to_owned();
                                    if title.is_empty() {
                                        return;
                                    }
                                    footer_entity
                                        .update(cx, |this, cx| this.add_chapter(title, window, cx));
                                    window.close_dialog(cx);
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    let title = input.read(cx).value().trim().to_owned();
                    if title.is_empty() {
                        return false;
                    }
                    entity.update(cx, |this, cx| this.add_chapter(title, window, cx));
                    true
                })
        });
    }

    /// Opens the rename dialog prefilled with the current title.
    /// / 打开重命名对话框，预填当前标题。
    pub fn open_rename_dialog(
        &mut self,
        chapter_id: &str,
        current_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(current_title, window, cx);
            state
        });
        let entity = cx.entity();
        let chapter_id = chapter_id.to_owned();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let chapter_id = chapter_id.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_chapter_id = chapter_id.clone();
            dialog
                .title("Rename chapter / 重命名章节")
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("dialog-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("dialog-ok")
                                .label("确定 / OK")
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let title = footer_input.read(cx).value().trim().to_owned();
                                    if title.is_empty() {
                                        return;
                                    }
                                    footer_entity.update(cx, |this, cx| {
                                        this.rename_chapter(&footer_chapter_id, title, cx)
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
                .on_ok(move |_, _window, cx| {
                    let title = input.read(cx).value().trim().to_owned();
                    if title.is_empty() {
                        return false;
                    }
                    entity.update(cx, |this, cx| this.rename_chapter(&chapter_id, title, cx));
                    true
                })
        });
    }
}

// ---------------------------------------------------------------------------
// Store-backed chapter actions (also exercised by integration tests)
// ---------------------------------------------------------------------------

impl Workbench {
    /// Creates a chapter (title may repeat; IDs are independent UUIDs) and
    /// switches to it through the unmark/drain/flush flow.
    /// 新建章节（标题可重复、ID 独立）并经切章流程切换过去。
    pub fn add_chapter(&mut self, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let chapter_id = Uuid::new_v4().to_string();
        let document_id = Uuid::new_v4().to_string();
        let group_id = self.selected_chapter_group.clone();
        if let Err(error) = self.project.store.create_chapter_in_group(
            &chapter_id,
            &title,
            &document_id,
            group_id.as_deref(),
        ) {
            self.status_message = format!("Create chapter failed: {error}");
            cx.notify();
            return;
        }
        if let Some(group_id) = &group_id {
            self.collapsed_chapters.remove(group_id);
        }
        self.reload_chapters(cx);
        self.switch_chapter(&chapter_id, window, cx);
    }

    /// Renames a chapter; duplicate titles stay legal.
    /// / 重命名章节；允许重名。
    pub fn rename_chapter(&mut self, chapter_id: &str, title: String, cx: &mut Context<Self>) {
        if let Err(error) = self.project.store.rename_chapter(chapter_id, &title) {
            self.status_message = format!("Rename failed: {error}");
            cx.notify();
            return;
        }
        if let Some(adapter) = self.adapters.get_mut(chapter_id) {
            adapter.title = title;
        }
        self.reload_chapters(cx);
    }

    /// Moves a chapter by `delta` positions within the active ordering and
    /// rewrites the whole permutation in one store transaction.
    /// 在活动排序内移动章节，并单事务重写完整排列。
    pub fn move_chapter(&mut self, chapter_id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(row) = self
            .chapters
            .iter()
            .find(|row| row.id == chapter_id && row.deleted_at.is_none())
            .cloned()
        else {
            return;
        };
        let group_id = row.group_id.clone();
        let mut active: Vec<String> = self
            .chapters
            .iter()
            .filter(|row| row.deleted_at.is_none() && row.group_id == group_id)
            .map(|row| row.id.clone())
            .collect();
        let Some(position) = active.iter().position(|id| id == chapter_id) else {
            return;
        };
        let target = position as isize + delta;
        if target < 0 || target as usize >= active.len() || position as isize == target {
            return;
        }
        active.swap(position, target as usize);
        let ordered: Vec<&str> = active.iter().map(|id| id.as_str()).collect();
        if let Err(error) = self
            .project
            .store
            .reorder_group_chapters(group_id.as_deref(), &ordered)
        {
            self.status_message = format!("Reorder failed: {error}");
            cx.notify();
            return;
        }
        self.reload_chapters(cx);
    }

    /// Routes trashing through the workbench save lifecycle (request ->
    /// flush -> commit).
    /// 回收操作转交工作区保存生命周期：请求 -> flush -> 提交。
    pub fn trash_chapter(&mut self, chapter_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.request_trash(chapter_id, window, cx);
    }

    /// Commits the soft delete into the trash (annotations and links are kept
    /// by the schema), then mounts the next active chapter. Flushing is the
    /// caller's (`finalize_trash`) responsibility, so no flush happens here.
    /// 提交软删除进入回收站（批注与链接保留），随后挂载下一个活动章节；
    /// flush 由调用方 `finalize_trash` 负责，本函数不再自行排干。
    pub(crate) fn commit_trash_chapter(
        &mut self,
        chapter_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.project.store.soft_delete_chapter(chapter_id) {
            self.status_message = format!("Trash failed: {error}");
            cx.notify();
            return;
        }
        let was_active = self.active.as_deref() == Some(chapter_id);
        self.reload_chapters(cx);
        // Drop the trashed chapter's adapter; a later restore reloads fresh
        // from the store.
        self.adapters.remove(chapter_id);
        if was_active {
            let next = self
                .chapters
                .iter()
                .find(|row| row.deleted_at.is_none())
                .map(|row| row.id.clone());
            self.active = None;
            if let Some(next_id) = next {
                self.activate(&next_id, window, cx);
            }
        }
        cx.notify();
    }

    /// Restores a trashed chapter at the end of the active ordering
    /// (store-side behavior).
    /// / 恢复回收站章节到活动列表末尾。
    pub fn restore_chapter(&mut self, chapter_id: &str, cx: &mut Context<Self>) {
        if let Err(error) = self.project.store.restore_chapter(chapter_id) {
            self.status_message = format!("Restore failed: {error}");
            cx.notify();
            return;
        }
        self.reload_chapters(cx);
    }

    /// Permanently deletes a trashed chapter: chapter row, body document and
    /// annotation anchors go together (store refuses anything not in the
    /// trash). The store returns the removed anchor count, surfaced in the
    /// status message; the list refreshes afterwards.
    /// 永久删除回收站章节：章节行、正文文档与批注锚点一并移除（存储层拒绝
    /// 一切不在回收站的章节）。返回删除的锚点数量并提示，随后刷新列表。
    pub fn permanently_delete_chapter(&mut self, chapter_id: &str, cx: &mut Context<Self>) {
        match self.project.store.delete_chapter_permanently(chapter_id) {
            Ok(anchor_count) => {
                self.status_message =
                    format!("Deleted permanently / 已彻底删除 ({anchor_count} anchors / 条锚点)");
            }
            Err(error) => {
                // Refusal (unknown chapter / not in the trash) is an error
                // message, never a panic.
                // / 拒绝路径（章节不存在或不在回收站）仅报错，不 panic。
                self.status_message = format!("Permanent delete failed: {error}");
                cx.notify();
                return;
            }
        }
        // A permanently deleted chapter can never be restored, so its adapter
        // (if one was cached) must go too.
        // / 永久删除不可恢复，缓存过的适配器一并移除。
        self.adapters.remove(chapter_id);
        self.reload_chapters(cx);
    }
}

impl Workbench {
    /// Creates a volume and selects it as the new-chapter target.
    /// / 创建卷并选中为新建章节目标。
    pub fn add_chapter_group(
        &mut self,
        title: String,
        parent_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let id = Uuid::new_v4().to_string();
        if let Err(error) =
            self.project
                .store
                .create_chapter_group_in_parent(&id, &title, parent_id.as_deref())
        {
            self.status_message = format!("新建卷失败 / Create volume failed: {error}");
            cx.notify();
            return;
        }
        if let Some(parent_id) = &parent_id {
            self.collapsed_chapters.remove(parent_id);
        }
        self.selected_chapter_group = Some(id);
        self.reload_chapters(cx);
        self.status_message = "卷已创建 / Volume created".to_owned();
        cx.notify();
    }

    /// Opens the new-volume dialog. / 打开新建卷对话框。
    pub fn open_new_chapter_group_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parent = self.selected_chapter_group.clone();
        self.open_new_chapter_group_dialog_for(parent, window, cx);
    }

    /// Opens the new-group dialog under an explicit parent (or root).
    /// / 在指定父级（或根级）下打开新建分组对话框。
    pub fn open_new_chapter_group_dialog_for(
        &mut self,
        parent_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("卷名 / Volume title"));
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_parent = parent_id.clone();
            dialog
                .title("新建卷 / New volume")
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("volume-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("volume-create")
                                .primary()
                                .label("创建 / Create")
                                .on_click(move |_, window, cx| {
                                    let title = footer_input.read(cx).value().trim().to_owned();
                                    if title.is_empty() {
                                        return;
                                    }
                                    footer_entity.update(cx, |this, cx| {
                                        this.add_chapter_group(title, footer_parent.clone(), cx)
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    /// Opens the volume rename dialog. / 打开卷重命名对话框。
    pub fn open_rename_chapter_group_dialog(
        &mut self,
        group_id: &str,
        current_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group_id = group_id.to_owned();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(current_title, window, cx);
            state
        });
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let group_id = group_id.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_group = group_id.clone();
            dialog
                .title("重命名卷 / Rename volume")
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("volume-rename-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("volume-rename-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let title = footer_input.read(cx).value().trim().to_owned();
                                    if title.is_empty() {
                                        return;
                                    }
                                    footer_entity.update(cx, |this, cx| {
                                        match this
                                            .project
                                            .store
                                            .rename_chapter_group(&footer_group, &title)
                                        {
                                            Ok(()) => {
                                                this.reload_chapters(cx);
                                                this.status_message =
                                                    "卷名已更新 / Volume renamed".to_owned();
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "重命名卷失败 / Rename volume failed: {error}"
                                                );
                                            }
                                        }
                                        cx.notify();
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    /// Confirms deleting a volume. Chapters are moved to the ungrouped
    /// section; nothing is deleted. / 确认删除卷；章节转为未分卷，绝不删除。
    pub fn confirm_delete_chapter_group(
        &mut self,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self
            .chapter_groups
            .iter()
            .find(|group| group.id == group_id)
            .cloned()
        else {
            return;
        };
        let count = self
            .chapters
            .iter()
            .filter(|row| row.deleted_at.is_none() && row.group_id.as_deref() == Some(group_id))
            .count();
        let child_groups = self
            .chapter_groups
            .iter()
            .filter(|child| child.parent_id.as_deref() == Some(group_id))
            .count();
        let parent_label = if group.parent_id.is_some() {
            "父级"
        } else {
            "未分卷"
        };
        let entity = cx.entity();
        let group_id = group_id.to_owned();
        let parent_id = group.parent_id.clone();
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let group = group.clone();
            let group_id = group_id.clone();
            let parent_id = parent_id.clone();
            alert
                .title("删除卷 / Delete volume")
                .content(move |content, _, cx| {
                    let theme = cx.theme().clone();
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(group.title.clone()),
                        )
                        .child(crate::ui_blocks::note_block(
                            &theme,
                            format!(
                                "删除卷不会删除内容；{count} 个直属章节与 {child_groups} 个子卷将移到{parent_label} / Nothing is deleted; {count} chapters and {child_groups} child groups move to the parent"
                            ),
                        ))
                })
                .ok_text("删除卷 / Delete volume")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        match this.project.store.delete_chapter_group(&group_id) {
                            Ok(()) => {
                                this.selected_chapter_group = None;
                                this.reload_chapters(cx);
                                // Renumber the receiving volume so promoted chapters stop
                                // colliding with its existing sort orders (the UUID
                                // tiebreak). / 重编号接收卷，消除提升章节与原章节的
                                // 并列 UUID 决胜序。
                                let refs: Vec<String> = this
                                    .chapters
                                    .iter()
                                    .filter(|row| {
                                        row.deleted_at.is_none() && row.group_id == parent_id
                                    })
                                    .map(|row| row.id.clone())
                                    .collect();
                                let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
                                if let Err(error) = this
                                    .project
                                    .store
                                    .reorder_group_chapters(parent_id.as_deref(), &refs)
                                {
                                    this.status_message =
                                        format!("章节排序失败 / Reorder failed: {error}");
                                } else {
                                    this.status_message =
                                        "卷已删除，章节转为未分卷 / Volume deleted; chapters kept"
                                            .to_owned();
                                }
                            }
                            Err(error) => {
                                this.status_message =
                                    format!("删除卷失败 / Delete volume failed: {error}");
                            }
                        }
                        cx.notify();
                    });
                    true
                })
        });
    }

    /// Moves a volume up or down in the outline. / 在大纲中上移或下移卷。
    pub fn move_chapter_group(&mut self, group_id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(group) = self
            .chapter_groups
            .iter()
            .find(|group| group.id == group_id)
            .cloned()
        else {
            return;
        };
        let parent_id = group.parent_id.clone();
        let mut ids: Vec<String> = self
            .chapter_groups
            .iter()
            .filter(|group| group.parent_id == parent_id)
            .map(|group| group.id.clone())
            .collect();
        let Some(position) = ids.iter().position(|id| id == group_id) else {
            return;
        };
        let target = position as isize + delta;
        if target < 0 || target as usize >= ids.len() || position as isize == target {
            return;
        }
        ids.swap(position, target as usize);
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        match self
            .project
            .store
            .reorder_chapter_group_siblings(parent_id.as_deref(), &refs)
        {
            Ok(()) => self.reload_chapters(cx),
            Err(error) => {
                self.status_message = format!("卷排序失败 / Volume reorder failed: {error}");
                cx.notify();
            }
        }
    }

    /// Re-parents a dragged group under another group (or the root).
    /// / 把拖拽分组移到另一个分组下（或根级）。
    pub fn move_chapter_group_into(
        &mut self,
        source_id: &str,
        target_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // Drops on a header/root never reach a row's on_drop, so the row
        // insertion indicator is cleared here.
        // / 卷头与根节点投放不经过行的 on_drop，插入指示线在此清除。
        self.chapter_drag_target = None;
        cx.notify();
        if target_id.as_deref() == Some(source_id) {
            return;
        }
        match self
            .project
            .store
            .move_chapter_group(source_id, target_id.as_deref())
        {
            Ok(()) => {
                if let Some(target) = &target_id {
                    self.collapsed_chapters.remove(target);
                }
                self.selected_chapter_group = target_id;
                self.reload_chapters(cx);
                self.status_message = "分组已移动 / Group moved".to_owned();
            }
            Err(error) => {
                self.status_message = format!("分组移动失败 / Move group failed: {error}");
                cx.notify();
            }
        }
    }

    /// Appends a dragged chapter to a volume (or the ungrouped section).
    /// / 把拖拽章节追加到卷（或未分卷区）。
    pub fn move_chapter_to_group(
        &mut self,
        source_id: &str,
        group_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // Drops on a header/root never reach a row's on_drop, so the row
        // insertion indicator is cleared here.
        // / 卷头与根节点投放不经过行的 on_drop，插入指示线在此清除。
        self.chapter_drag_target = None;
        cx.notify();
        let Some(source) = self
            .chapters
            .iter()
            .find(|row| row.id == source_id && row.deleted_at.is_none())
            .cloned()
        else {
            return;
        };
        if source.group_id == group_id {
            return;
        }
        if let Err(error) = self
            .project
            .store
            .set_chapter_group(source_id, group_id.as_deref())
        {
            self.status_message = format!("归入卷失败 / Move to volume failed: {error}");
            cx.notify();
            return;
        }
        let mut siblings: Vec<String> = self
            .chapters
            .iter()
            .filter(|row| row.deleted_at.is_none() && row.group_id == group_id)
            .map(|row| row.id.clone())
            .collect();
        siblings.push(source_id.to_owned());
        let refs: Vec<&str> = siblings.iter().map(String::as_str).collect();
        if let Err(error) = self
            .project
            .store
            .reorder_group_chapters(group_id.as_deref(), &refs)
        {
            self.status_message = format!("归入卷排序失败 / Reorder failed: {error}");
            cx.notify();
            return;
        }
        if let Some(group_id) = &group_id {
            self.collapsed_chapters.remove(group_id);
        }
        self.selected_chapter_group = group_id;
        self.reload_chapters(cx);
        self.status_message = "章节已移动到卷 / Chapter moved to volume".to_owned();
        cx.notify();
    }
}

impl Workbench {
    /// Trash dialog opened from the activity rail: restore or permanently
    /// delete trashed chapters. Restoring keeps the dialog open and the list
    /// re-reads live state on each render, so batch restores don't reopen it.
    /// / 从功能栏打开的回收站：恢复或永久删除。恢复后对话框保持开启，列表
    /// 每次渲染实时读取，批量恢复无需反复重开。
    pub fn open_trash_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let entity = entity.clone();
            dialog
                .title("回收站 / Trash")
                .w(px(520.))
                .content(move |content, _, cx| {
                    let theme = cx.theme().clone();
                    let border = theme.border;
                    let trashed: Vec<ChapterRow> = entity
                        .read(cx)
                        .chapters
                        .iter()
                        .filter(|row| row.deleted_at.is_some())
                        .cloned()
                        .collect();
                    let count = trashed.len();
                    let mut list = div().v_flex().gap_1();
                    if trashed.is_empty() {
                        list = list.child(
                            div()
                                .py_3()
                                .text_size(px(12.))
                                .child("回收站为空 / Trash is empty"),
                        );
                    }
                    for row in trashed {
                        let id = row.id.clone();
                        let restore_entity = entity.clone();
                        let delete_entity = entity.clone();
                        let delete_id = row.id.clone();
                        list = list.child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(border)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .child(row.title),
                                )
                                .child(
                                    Button::new(format!("trash-restore-{id}"))
                                        .ghost()
                                        .xsmall()
                                        .label("恢复")
                                        .on_click(move |_, window, cx| {
                                            // A repeat click before the dialog re-renders must
                                            // not hit the store's not-in-trash refusal.
                                            // / 对话框重绘前重复点击已恢复行时跳过，避免存储层拒绝。
                                            restore_entity.update(cx, |this, cx| {
                                                if this.chapters.iter().any(|row| {
                                                    row.id == id && row.deleted_at.is_some()
                                                }) {
                                                    this.restore_chapter(&id, cx);
                                                }
                                            });
                                            // The dialog layer only re-reads live state when it
                                            // re-renders, so force one refresh frame.
                                            // / 对话框层仅在重绘时读取实时状态，强制刷新一帧。
                                            window.refresh();
                                        }),
                                )
                                .child(
                                    Button::new(format!("trash-delete-{delete_id}"))
                                        .danger()
                                        .xsmall()
                                        .label("永久删除…")
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            delete_entity.update(cx, |this, cx| {
                                                this.open_permanent_delete_dialog(
                                                    &delete_id, window, cx,
                                                )
                                            });
                                        }),
                                ),
                        );
                    }
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(12.))
                        .child(div().child(format!(
                            "{count} 个章节在回收站；恢复保留批注与链接，永久删除不可撤销 / \
                                     {count} trashed chapters; restore keeps notes and links"
                        )))
                        .child(list)
                })
                .footer(
                    div().h_flex().justify_end().child(
                        Button::new("trash-close")
                            .label("关闭 / Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }
}

impl Workbench {
    /// Edits project title, author and description. The title is the same
    /// database-authoritative name used by the top bar and exports.
    /// / 编辑项目标题、作者与简介；标题与顶栏、导出一致，以数据库为准。
    pub fn open_project_info_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("项目名称 / Project title");
            input.set_value(self.project_title.clone(), window, cx);
            input
        });
        let author_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("作者（可选） / Author");
            input.set_value(self.project_author.clone(), window, cx);
            input
        });
        let description_input = cx.new(|cx| {
            let mut input =
                TextareaState::new(window, cx).placeholder("项目简介（可选） / Description");
            input.set_value(self.project_description.clone(), window, cx);
            input
        });
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let title_input = title_input.clone();
            let author_input = author_input.clone();
            let description_input = description_input.clone();
            let footer_title = title_input.clone();
            let footer_author = author_input.clone();
            let footer_description = description_input.clone();
            let entity = entity.clone();
            dialog
                .title("项目信息 / Project info")
                .w(px(520.))
                .content(move |content, _, _| {
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(12.))
                        .child(div().child("项目名称 / Title"))
                        .child(Input::new(&title_input))
                        .child(div().child("作者 / Author"))
                        .child(Input::new(&author_input))
                        .child(div().child("简介 / Description"))
                        .child(Textarea::new(&description_input).h(px(120.)))
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("project-info-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("project-info-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let title =
                                        footer_title.read(cx).value().trim().to_owned();
                                    if title.is_empty() {
                                        return;
                                    }
                                    let author =
                                        footer_author.read(cx).value().trim().to_owned();
                                    let description = footer_description.read(cx).value().to_string();
                                    entity.update(cx, |this, cx| {
                                        match this.project.store.update_project_info(
                                            &title,
                                            &author,
                                            &description,
                                        ) {
                                            Ok(()) => {
                                                this.project_title = title;
                                                this.project_author = author;
                                                this.project_description = description;
                                                this.status_message =
                                                    "项目信息已保存 / Project info saved".to_owned();
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "项目信息保存失败 / Save project info failed: {error}"
                                                );
                                            }
                                        }
                                        cx.notify();
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }
}

impl Workbench {
    /// Starts inline renaming for one chapter in the outline.
    /// / 在大纲中为章节启动内联重命名。
    pub fn start_chapter_rename(
        &mut self,
        chapter_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(title) = self
            .chapters
            .iter()
            .find(|row| row.id == chapter_id)
            .map(|row| row.title.clone())
        else {
            return;
        };
        self.outline_rename_target = Some(crate::chapter_list::OutlineRenameTarget::Chapter(
            chapter_id.to_owned(),
        ));
        self.outline_rename_input.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Starts inline renaming for one group. / 为分组启动内联重命名。
    pub fn start_group_rename(
        &mut self,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(title) = self
            .chapter_groups
            .iter()
            .find(|group| group.id == group_id)
            .map(|group| group.title.clone())
        else {
            return;
        };
        self.outline_rename_target = Some(crate::chapter_list::OutlineRenameTarget::Group(
            group_id.to_owned(),
        ));
        self.outline_rename_input.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Commits the inline rename. Empty text cancels and keeps the old name.
    /// / 提交内联重命名；空文本取消并保留原名。
    pub fn commit_outline_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.outline_rename_target.take() else {
            return;
        };
        let title = self.outline_rename_input.read(cx).value().trim().to_owned();
        if title.is_empty() {
            self.outline_rename_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
            });
            cx.notify();
            return;
        }
        match target {
            crate::chapter_list::OutlineRenameTarget::Chapter(id) => {
                if let Err(error) = self.project.store.rename_chapter(&id, &title) {
                    self.status_message = format!("重命名失败 / Rename failed: {error}");
                } else if let Some(adapter) = self.adapters.get_mut(&id) {
                    adapter.title = title;
                }
            }
            crate::chapter_list::OutlineRenameTarget::Group(id) => {
                if let Err(error) = self.project.store.rename_chapter_group(&id, &title) {
                    self.status_message = format!("重命名卷失败 / Rename group failed: {error}");
                }
            }
        }
        self.outline_rename_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.reload_chapters(cx);
        cx.notify();
    }

    /// Cancels the inline rename without changing the stored name.
    /// / 取消内联重命名，不修改已存名称。
    pub fn cancel_outline_rename(&mut self, cx: &mut Context<Self>) {
        self.outline_rename_target = None;
        cx.notify();
    }

    /// Creates a chapter with a placeholder name and starts inline rename in
    /// the tree once the chapter's deferred switch finalizes, like VS Code's
    /// new file. / 以占位名创建章节，待其延迟切章 finalize 成功后再在树中内联
    /// 重命名，类似 VS Code 新建文件。
    pub fn create_chapter_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chapter_id = Uuid::new_v4().to_string();
        let document_id = Uuid::new_v4().to_string();
        let group_id = self.selected_chapter_group.clone();
        if let Err(error) = self.project.store.create_chapter_in_group(
            &chapter_id,
            "未命名章节",
            &document_id,
            group_id.as_deref(),
        ) {
            self.status_message = format!("新建章节失败 / Create chapter failed: {error}");
            cx.notify();
            return;
        }
        if let Some(group_id) = &group_id {
            self.collapsed_chapters.remove(group_id);
        }
        self.reload_chapters(cx);
        self.switch_chapter(&chapter_id, window, cx);
        if self.pending_switch.as_deref() == Some(chapter_id.as_str()) {
            // The switch finalizes asynchronously; queue the inline rename so
            // the input never sits on a row whose editor swap was aborted.
            // / 切章异步 finalize；重命名入队，避免输入框落在未切换成功的行上。
            self.pending_chapter_rename = Some(chapter_id.clone());
        } else {
            // The switch was refused (one is already in flight); keep the old
            // immediate rename. / 切章被拒（已有切章在途）时沿用立即重命名。
            self.start_chapter_rename(&chapter_id, window, cx);
        }
    }

    /// Creates a group with a placeholder name and starts inline rename.
    /// / 以占位名创建分组并启动内联重命名。
    pub fn create_group_inline(
        &mut self,
        parent_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = Uuid::new_v4().to_string();
        if let Err(error) =
            self.project
                .store
                .create_chapter_group_in_parent(&id, "新建卷", parent_id.as_deref())
        {
            self.status_message = format!("新建卷失败 / Create volume failed: {error}");
            cx.notify();
            return;
        }
        if let Some(parent_id) = &parent_id {
            self.collapsed_chapters.remove(parent_id);
        }
        self.selected_chapter_group = Some(id.clone());
        self.reload_chapters(cx);
        self.start_group_rename(&id, window, cx);
    }
}
