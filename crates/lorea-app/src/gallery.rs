//! Entity gallery: immutable image references, captions per reference,
//! thumbnails and a full-image preview. / 词条图集：不可变图片引用、按引用保存
//! 的说明、缩略图与大图预览。

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    ActiveTheme as _, InteractiveElementExt as _, Sizable as _, StyledExt as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px,
};
use lorea_store::EntityImageRow;
use uuid::Uuid;

use crate::workspace::Workbench;

impl Workbench {
    /// Imports a local image into immutable assets and adds a gallery reference.
    /// / 把本地图片导入不可变资源并添加图集引用。
    pub fn open_add_gallery_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择图片（PNG / JPEG / WebP）".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match selection.await {
                Ok(Ok(Some(paths))) => paths.first().cloned(),
                _ => None,
            };
            let Some(path) = picked else {
                return;
            };
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| value.to_ascii_lowercase())
                .unwrap_or_default();
            let mime = match extension.as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.status_message =
                            "仅支持 PNG / JPEG / WebP 图片 / unsupported image".to_owned();
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let Some(detail) = this.lore_detail.clone() else {
                        return;
                    };
                    match crate::assets::import_asset(&mut this.project, &path, mime) {
                        Ok(asset) => {
                            let image = EntityImageRow {
                                id: Uuid::new_v4().to_string(),
                                entity_id: detail.entity.id.clone(),
                                asset_id: asset.id,
                                caption: String::new(),
                                sort_order: this.lore_gallery.len() as u64,
                            };
                            // The success message may only show after the
                            // reference row is actually stored.
                            // / 引用行确实落库后才允许提示成功。
                            match this.project.store.add_entity_image(&image) {
                                Ok(()) => {
                                    this.select_lore_entity(&detail.entity.id.clone(), window, cx);
                                    this.status_message = "图片已加入图集 / Image added".to_owned();
                                }
                                Err(error) => {
                                    this.status_message =
                                        format!("图片加入图集失败 / Add image failed: {error}");
                                }
                            }
                        }
                        Err(error) => {
                            this.status_message =
                                format!("图片导入失败 / Image import failed: {error}");
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Full-image preview dialog. / 大图预览对话框。
    pub fn open_gallery_preview(
        &mut self,
        image_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One dialog at a time: a double click can reach the opener twice.
        // / 同时只保留一个对话框：双击可能连触两次入口，不能再叠层。
        if window.has_active_dialog(cx) {
            return;
        }
        let Some((image, asset)) = self
            .lore_gallery
            .iter()
            .find(|(image, _)| image.id == image_id)
            .cloned()
        else {
            return;
        };
        let path = self.project.paths.root.join(&asset.relative_path);
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let path = path.clone();
            let caption = image.caption.clone();
            dialog
                .title("查看大图 / Image")
                .w(px(720.))
                .content(move |content, _, _| {
                    content
                        .v_flex()
                        .gap_2()
                        .child(gpui_kit::img(path.clone()).max_h(px(540.)))
                        .when(!caption.is_empty(), |body| {
                            body.child(div().text_size(px(12.)).child(caption.clone()))
                        })
                })
        });
    }

    /// Edits one gallery caption (the caption belongs to the reference).
    /// / 编辑图集说明（说明属于引用）。
    pub fn open_gallery_caption(
        &mut self,
        image_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some((image, _)) = self
            .lore_gallery
            .iter()
            .find(|(image, _)| image.id == image_id)
            .cloned()
        else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(image.caption.clone(), window, cx);
            input
        });
        let entity = cx.entity();
        let image_id = image_id.to_owned();
        let entity_id = self
            .lore_detail
            .as_ref()
            .map(|detail| detail.entity.id.clone())
            .unwrap_or_default();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let image_id = image_id.clone();
            let entity_id = entity_id.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_image_id = image_id.clone();
            let footer_entity_id = entity_id.clone();
            dialog
                .title("图片说明 / Caption")
                .w(px(440.))
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("gallery-caption-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("gallery-caption-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let caption = footer_input.read(cx).value().trim().to_owned();
                                    let saved = footer_entity.update(cx, |this, cx| {
                                        match this
                                            .project
                                            .store
                                            .update_entity_image_caption(&footer_image_id, &caption)
                                        {
                                            Ok(()) => {
                                                this.select_lore_entity(
                                                    &footer_entity_id,
                                                    window,
                                                    cx,
                                                );
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "说明保存失败 / Save caption failed: {error}"
                                                );
                                                cx.notify();
                                                false
                                            }
                                        }
                                    });
                                    if saved {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    /// Removes one gallery reference after confirmation; the asset stays.
    /// / 确认后移除图集引用；资源文件保留。
    pub fn confirm_remove_gallery_image(
        &mut self,
        image_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One dialog at a time: a double click can reach the opener twice.
        // / 同时只保留一个对话框：双击可能连触两次入口，不能再叠层。
        if window.has_active_dialog(cx) {
            return;
        }
        let entity = cx.entity();
        let image_id = image_id.to_owned();
        let entity_id = self
            .lore_detail
            .as_ref()
            .map(|detail| detail.entity.id.clone())
            .unwrap_or_default();
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let image_id = image_id.clone();
            let entity_id = entity_id.clone();
            alert
                .title("移除图片 / Remove image")
                .content(move |content, _, _| {
                    content.child(
                        "只移除此词条的引用；图片文件与其他引用保留 / Only this reference is \
                         removed",
                    )
                })
                .ok_text("移除 / Remove")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        match this.project.store.remove_entity_image(&image_id) {
                            Ok(()) => {
                                this.select_lore_entity(&entity_id, window, cx);
                                true
                            }
                            Err(error) => {
                                this.status_message =
                                    format!("移除图片失败 / Remove image failed: {error}");
                                cx.notify();
                                false
                            }
                        }
                    })
                })
        });
    }

    /// Gallery section used by the lore detail pane.
    /// / 设定详情使用的图集区。
    pub fn render_lore_gallery(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut grid = div().h_flex().flex_wrap().gap_2();
        if self.lore_gallery.is_empty() {
            grid = grid.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child("还没有图片 / No images yet"),
            );
        }
        for (image, asset) in &self.lore_gallery {
            let path = self.project.paths.root.join(&asset.relative_path);
            let image_id = image.id.clone();
            let preview_entity = cx.entity();
            let caption_entity = cx.entity();
            let remove_entity = cx.entity();
            grid = grid.child(
                div()
                    .v_flex()
                    .w(px(168.))
                    .gap_1()
                    .child(
                        div()
                            .id(format!("gallery-image-{}", image.id))
                            .w_full()
                            .h(px(108.))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .cursor_pointer()
                            .on_click({
                                let image_id = image_id.clone();
                                move |_, window, cx| {
                                    preview_entity.update(cx, |this, cx| {
                                        this.open_gallery_preview(&image_id, window, cx)
                                    });
                                }
                            })
                            .child(gpui_kit::img(path).size_full()),
                    )
                    .child(
                        div()
                            .id(format!("gallery-caption-text-{}", image.id))
                            .truncate()
                            .rounded(px(4.))
                            .px_1()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .hover(|style| style.bg(theme.list_hover))
                            .cursor_pointer()
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "双击编辑说明 / Double-click to edit the caption",
                                )
                                .build(window, cx)
                            })
                            .on_double_click({
                                let caption_entity = caption_entity.clone();
                                let image_id = image_id.clone();
                                move |_, window, cx| {
                                    caption_entity.update(cx, |this, cx| {
                                        this.open_gallery_caption(&image_id, window, cx)
                                    });
                                }
                            })
                            .test_support()
                            .child(if image.caption.is_empty() {
                                "无说明 / No caption".to_owned()
                            } else {
                                image.caption.clone()
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                Button::new(format!("gallery-caption-{}", image.id))
                                    .ghost()
                                    .xsmall()
                                    .label("说明")
                                    .on_click({
                                        let image_id = image_id.clone();
                                        move |_, window, cx| {
                                            caption_entity.update(cx, |this, cx| {
                                                this.open_gallery_caption(&image_id, window, cx)
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new(format!("gallery-remove-{}", image.id))
                                    .ghost()
                                    .xsmall()
                                    .label("移除")
                                    .on_click({
                                        let image_id = image_id.clone();
                                        move |_, window, cx| {
                                            remove_entity.update(cx, |this, cx| {
                                                this.confirm_remove_gallery_image(
                                                    &image_id, window, cx,
                                                )
                                            });
                                        }
                                    }),
                            ),
                    ),
            );
        }
        div()
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child("图集 / Gallery"),
                    )
                    .child(
                        Button::new("gallery-add")
                            .outline()
                            .xsmall()
                            .icon(gpui_kit::assets::IconName::Plus)
                            .label("添加图片")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_add_gallery_image(window, cx)
                            })),
                    ),
            )
            .child(grid)
            .into_any_element()
    }
}
