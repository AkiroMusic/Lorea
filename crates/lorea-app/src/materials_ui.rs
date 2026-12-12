//! Materials workspace: import offline sources through the worker, browse
//! immutable chunks, create/edit tagged excerpt cards and insert plain text
//! into prose with provenance. / 素材工作区：经 worker 导入离线来源、浏览不可变
//! 块、创建/编辑带标签摘录卡，并把纯文本插入正文且记录来源。

use std::collections::HashMap;

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use lorea_import::{ExtractedDocument, ImportFormat};
use lorea_store::{ExcerptInsertionRow, ExcerptRow, SourceRow};
use uuid::Uuid;

use crate::context_menu::{ContextMenuItem, context_menu};
use crate::workspace::{Workbench, WorkspaceKind};

fn now_seconds() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

fn short(text: &str, limit: usize) -> String {
    let cleaned = text.replace(['\n', '\r'], " ");
    if cleaned.chars().count() <= limit {
        cleaned
    } else {
        format!("{}…", cleaned.chars().take(limit).collect::<String>())
    }
}

fn mime_for(format: ImportFormat) -> &'static str {
    match format {
        ImportFormat::Txt => "text/plain",
        ImportFormat::Docx => {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        }
        ImportFormat::Epub => "application/epub+zip",
        ImportFormat::Pdf => "application/pdf",
        ImportFormat::Html => "text/html",
    }
}

impl Workbench {
    /// Reloads source and excerpt lists. / 重载来源与摘录列表。
    pub fn reload_materials(&mut self, cx: &mut Context<Self>) {
        match self.project.store.sources() {
            Ok(rows) => self.sources = rows,
            Err(error) => {
                self.status_message = format!("读取素材失败 / Load sources failed: {error}")
            }
        }
        match self.project.store.excerpts() {
            Ok(rows) => self.excerpts = rows,
            Err(error) => {
                self.status_message = format!("读取摘录失败 / Load excerpts failed: {error}")
            }
        }
        if self
            .materials_source
            .as_ref()
            .is_some_and(|id| !self.sources.iter().any(|row| row.id == *id))
        {
            self.materials_source = None;
            self.materials_chunks.clear();
            self.materials_source_tags.clear();
        }
        // Cache tags for AND filtering and the tag chip row. / 缓存标签用于
        // 同时满足筛选与标签选项行。
        let mut source_tags = HashMap::new();
        for source in &self.sources {
            source_tags.insert(
                source.id.clone(),
                self.project
                    .store
                    .source_tags(&source.id)
                    .unwrap_or_default(),
            );
        }
        let mut excerpt_tags = HashMap::new();
        for excerpt in &self.excerpts {
            excerpt_tags.insert(
                excerpt.id.clone(),
                self.project
                    .store
                    .excerpt_tags(&excerpt.id)
                    .unwrap_or_default(),
            );
        }
        let all_tags: std::collections::BTreeSet<String> = source_tags
            .values()
            .chain(excerpt_tags.values())
            .flatten()
            .cloned()
            .collect();
        self.materials_source_tag_map = source_tags;
        self.materials_excerpt_tag_map = excerpt_tags;
        self.materials_all_tags = all_tags.into_iter().collect();
        self.materials_tag_filter
            .retain(|tag| self.materials_all_tags.contains(tag));
        cx.notify();
    }

    /// Selects a source and loads its ordered chunks. / 选中来源并加载有序块。
    pub fn select_materials_source(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.project.store.source(id) {
            Ok(Some(source)) => {
                self.materials_source = Some(source.id.clone());
                self.materials_excerpt = None;
                match self.project.store.source_chunks(id) {
                    Ok(chunks) => self.materials_chunks = chunks,
                    Err(error) => {
                        self.status_message =
                            format!("读取来源块失败 / Load chunks failed: {error}")
                    }
                }
                self.materials_source_tags = self.project.store.source_tags(id).unwrap_or_default();
            }
            Ok(None) => {
                self.status_message = "来源不存在 / Source missing".to_owned();
            }
            Err(error) => {
                self.status_message = format!("读取来源失败 / Load source failed: {error}");
            }
        }
        cx.notify();
    }

    /// Selects an excerpt and loads its tags. / 选中摘录并加载标签。
    pub fn select_excerpt(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.project.store.excerpt(id) {
            Ok(Some(excerpt)) => {
                self.materials_excerpt = Some(excerpt.id.clone());
                self.materials_tags = self.project.store.excerpt_tags(id).unwrap_or_default();
            }
            Ok(None) => self.status_message = "摘录不存在 / Excerpt missing".to_owned(),
            Err(error) => {
                self.status_message = format!("读取摘录失败 / Load excerpt failed: {error}")
            }
        }
        cx.notify();
    }

    /// Prompts for one material file, extracts it in the worker subprocess and
    /// opens a preview before committing anything. / 选择素材文件，在 worker 子进程
    /// 中提取，并在提交前打开预览。
    pub fn open_import_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择素材文件（TXT / DOCX / EPUB / PDF / HTML）".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match selection.await {
                Ok(Ok(Some(paths))) => paths.first().cloned(),
                _ => None,
            };
            let Some(path) = picked else {
                return;
            };
            let Some(format) = ImportFormat::from_extension(&path) else {
                let _ = this.update(cx, |this, cx| {
                    this.status_message =
                        "仅支持 TXT / DOCX / EPUB / PDF / HTML 素材；旧版 .doc 请先另存为 .docx 或 .txt / unsupported format"
                            .to_owned();
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status_message = format!("正在提取{}…", format.label());
                cx.notify();
            });
            let extract_path = path.clone();
            let extraction =
                cx.background_executor()
                    .spawn(async move {
                        crate::import_worker::extract_in_subprocess(&extract_path, format)
                    })
                    .await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match extraction {
                    Ok(document) => this.show_import_preview(path, format, document, window, cx),
                    Err(error) => {
                        this.status_message = format!("提取失败 / Extraction failed: {error}");
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    /// Clipboard HTML entry: static text extraction into a standalone excerpt
    /// card (no source file, no network). / 剪贴板 HTML 入口：静态提取正文为独立
    /// 摘录卡，无来源文件、不联网。
    pub fn open_paste_html_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let html = cx.new(|cx| TextareaState::new(window, cx).placeholder("粘贴 HTML…"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("摘录标题（可选）"));
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let html = html.clone();
            let title = title.clone();
            let footer_html = html.clone();
            let footer_title = title.clone();
            let entity = entity.clone();
            dialog
                .title("粘贴 HTML / Paste HTML")
                .w(px(560.))
                .content(move |content, _, _| {
                    content
                        .v_flex()
                        .gap_2()
                        .child(Textarea::new(&html).h(px(180.)))
                        .child(Input::new(&title))
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("paste-html-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("paste-html-save")
                                .primary()
                                .label("生成摘录 / Create")
                                .on_click(move |_, window, cx| {
                                    let raw = footer_html.read(cx).value().to_string();
                                    let title_value =
                                        footer_title.read(cx).value().trim().to_owned();
                                    if raw.trim().is_empty() {
                                        return;
                                    }
                                    entity.update(cx, |this, cx| {
                                        match lorea_import::extract_html_str(
                                            &raw,
                                            if title_value.is_empty() {
                                                "粘贴摘录"
                                            } else {
                                                &title_value
                                            },
                                            &lorea_import::ImportLimits::default(),
                                        ) {
                                            Ok(document) => {
                                                let text = document
                                                    .blocks
                                                    .iter()
                                                    .map(|block| block.text.as_str())
                                                    .collect::<Vec<_>>()
                                                    .join("

");
                                                let now = now_seconds();
                                                let excerpt = ExcerptRow {
                                                    id: Uuid::new_v4().to_string(),
                                                    source_id: None,
                                                    source_chunk_id: None,
                                                    title: title_value,
                                                    text,
                                                    note: String::new(),
                                                    created_at: now,
                                                    updated_at: now,
                                                };
                                                let _ = this.project.store.insert_excerpt(&excerpt);
                                                this.reload_materials(cx);
                                                this.select_excerpt(&excerpt.id, cx);
                                                this.status_message =
                                                    "HTML 已生成摘录卡 / HTML excerpt created"
                                                        .to_owned();
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "HTML 提取失败 / HTML extraction failed: {error}"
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

    /// Preview dialog with format warnings and a confirm action.
    /// / 预览对话框：显示格式警告并确认导入。
    pub fn show_import_preview(
        &mut self,
        path: std::path::PathBuf,
        format: ImportFormat,
        document: ExtractedDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status_message = String::new();
        let character_count = document.character_count;
        let warnings = document.warnings.clone();
        let preview: String = document
            .blocks
            .iter()
            .take(3)
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let title = document.title.clone();
        let entity = cx.entity();
        let doc = document.clone();
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let path = path.clone();
            let doc = doc.clone();
            let warnings = warnings.clone();
            let preview = preview.clone();
            let title = title.clone();
            alert
                .title("导入预览 / Import preview")
                .content(move |content, _, cx| {
                    let theme = cx.theme().clone();
                    let mut body = content.v_flex().gap_2().text_size(px(13.)).child(
                        div()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child(format!("{} · {} 字", title, character_count)),
                    );
                    if !warnings.is_empty() {
                        body = body.child(crate::ui_blocks::warning_block(
                            &theme,
                            warnings.join("；"),
                        ));
                    }
                    body.child(
                        div()
                            .max_h(px(220.))
                            .overflow_hidden()
                            .p_2()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.background)
                            .text_size(px(12.))
                            .child(short(&preview, 600)),
                    )
                    .child(crate::ui_blocks::note_block(
                        &theme,
                        "确认后原文件会复制进项目，提取文本不可变；可随时生成摘录卡。 / The source is copied into the project; extracted text stays immutable",
                    ))
                })
                .ok_text("导入 / Import")
                .ok_variant(ButtonVariant::Primary)
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    entity.update(cx, |this, cx| this.commit_import(&path, format, &doc, cx));
                    true
                })
        });
    }

    /// Copies the original file into immutable assets and commits one source
    /// version plus ordered chunks. / 复制原文件为不可变资源，并提交一个来源版本
    /// 与有序块。
    pub fn commit_import(
        &mut self,
        path: &std::path::Path,
        format: ImportFormat,
        document: &ExtractedDocument,
        cx: &mut Context<Self>,
    ) {
        let asset = match crate::assets::import_asset(&mut self.project, path, mime_for(format)) {
            Ok(asset) => asset,
            Err(error) => {
                self.status_message = format!("素材复制失败 / Asset import failed: {error}");
                cx.notify();
                return;
            }
        };
        let source_id = Uuid::new_v4().to_string();
        let extraction_id = Uuid::new_v4().to_string();
        let original_filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("material")
            .to_owned();
        let chunks = document
            .blocks
            .iter()
            .map(|block| (block.locator.clone(), block.text.clone()))
            .collect::<Vec<_>>();
        let warnings = serde_json::to_string(&document.warnings).unwrap_or_else(|_| "[]".into());
        let source = SourceRow {
            id: source_id.clone(),
            asset_id: asset.id,
            title: if document.title.trim().is_empty() {
                original_filename.clone()
            } else {
                document.title.clone()
            },
            author: String::new(),
            source_url: String::new(),
            original_filename,
            sha256: asset.sha256,
            parser_version: document.parser_version.clone(),
            extraction_status: "committed".to_owned(),
            active_extraction_id: Some(extraction_id.clone()),
            imported_at: now_seconds(),
            chunk_count: 0,
        };
        match self
            .project
            .store
            .create_source(&source, &extraction_id, &warnings, &chunks)
        {
            Ok(()) => {
                self.reload_materials(cx);
                self.select_materials_source(&source_id, cx);
                self.status_message = format!(
                    "已导入{} · {} 块 / Imported {} blocks",
                    format.label(),
                    chunks.len(),
                    chunks.len()
                );
            }
            Err(error) => {
                self.status_message = format!("素材保存失败 / Import save failed: {error}");
            }
        }
        cx.notify();
    }

    /// Creates an editable excerpt card from one source chunk.
    /// / 从来源块创建可编辑摘录卡。
    pub fn create_excerpt_from_chunk(&mut self, chunk_id: &str, cx: &mut Context<Self>) {
        let Some(chunk) = self
            .materials_chunks
            .iter()
            .find(|chunk| chunk.id == chunk_id)
            .cloned()
        else {
            return;
        };
        let now = now_seconds();
        let excerpt = ExcerptRow {
            id: Uuid::new_v4().to_string(),
            source_id: Some(chunk.source_id.clone()),
            source_chunk_id: Some(chunk.id.clone()),
            title: short(&chunk.text, 24),
            text: chunk.text.clone(),
            note: String::new(),
            created_at: now,
            updated_at: now,
        };
        match self.project.store.insert_excerpt(&excerpt) {
            Ok(()) => {
                self.reload_materials(cx);
                self.select_excerpt(&excerpt.id, cx);
                self.status_message = "已生成摘录卡 / Excerpt created".to_owned();
            }
            Err(error) => self.status_message = format!("摘录创建失败 / Create failed: {error}"),
        }
        cx.notify();
    }

    /// Opens the excerpt editor with title, text, note and comma tags.
    /// / 打开摘录编辑器：标题、正文、备注与逗号标签。
    pub fn open_excerpt_editor(
        &mut self,
        excerpt_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(excerpt) = self.project.store.excerpt(excerpt_id).ok().flatten() else {
            return;
        };
        let tags = self
            .project
            .store
            .excerpt_tags(excerpt_id)
            .unwrap_or_default()
            .join(", ");
        let title_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(excerpt.title.clone(), window, cx);
            input
        });
        let note_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(excerpt.note.clone(), window, cx);
            input
        });
        let tags_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(tags, window, cx);
            input
        });
        let text_input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_value(excerpt.text.clone(), window, cx);
            state
        });
        let entity = cx.entity();
        let id = excerpt_id.to_owned();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let content_title = title_input.clone();
            let content_note = note_input.clone();
            let content_tags = tags_input.clone();
            let content_text = text_input.clone();
            let footer_title = title_input.clone();
            let footer_note = note_input.clone();
            let footer_tags = tags_input.clone();
            let footer_text = text_input.clone();
            let entity = entity.clone();
            let id = id.clone();
            dialog
                .title("编辑摘录 / Edit excerpt")
                .w(px(560.))
                .content(move |content, _, _| {
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(12.))
                        .child(Input::new(&content_title))
                        .child(Textarea::new(&content_text).h(px(160.)))
                        .child(Input::new(&content_note))
                        .child(Input::new(&content_tags))
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("excerpt-edit-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("excerpt-edit-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click({
                                    let title_input = footer_title.clone();
                                    let note_input = footer_note.clone();
                                    let tags_input = footer_tags.clone();
                                    let text_input = footer_text.clone();
                                    let entity = entity.clone();
                                    let id = id.clone();
                                    move |_, window, cx| {
                                        let title = title_input.read(cx).value().trim().to_owned();
                                        let note = note_input.read(cx).value().trim().to_owned();
                                        let text = text_input.read(cx).value().to_string();
                                        let tags = tags_input
                                            .read(cx)
                                            .value()
                                            .split([',', '，'])
                                            .map(str::trim)
                                            .filter(|tag| !tag.is_empty())
                                            .map(str::to_owned)
                                            .collect::<Vec<_>>();
                                        if text.trim().is_empty() {
                                            return;
                                        }
                                        entity.update(cx, |this, cx| {
                                            let _ = this.project.store.update_excerpt(
                                                &id,
                                                &title,
                                                &text,
                                                &note,
                                                now_seconds(),
                                            );
                                            let _ = this.project.store.set_excerpt_tags(
                                                &id,
                                                &tags,
                                                now_seconds(),
                                            );
                                            this.reload_materials(cx);
                                            this.select_excerpt(&id, cx);
                                            this.status_message =
                                                "摘录已保存 / Excerpt saved".to_owned();
                                        });
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    /// Inserts an excerpt into the active chapter as one undoable edit and
    /// records provenance. / 把摘录作为一次可撤销编辑插入当前章并记录来源。
    pub fn insert_excerpt(
        &mut self,
        excerpt_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(excerpt) = self.project.store.excerpt(excerpt_id).ok().flatten() else {
            return;
        };
        let Some(chapter_id) = self.active.clone() else {
            self.status_message = "请先打开一个章节再插入摘录 / Open a chapter first".to_owned();
            cx.notify();
            return;
        };
        let Some(document_id) = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone())
        else {
            return;
        };
        self.workspace = WorkspaceKind::Writing;
        if let Some(adapter) = self.adapters.get_mut(&chapter_id) {
            adapter.insert_excerpt_text(&excerpt.text, window, cx);
        }
        let _ = self
            .project
            .store
            .record_excerpt_insertion(&ExcerptInsertionRow {
                id: Uuid::new_v4().to_string(),
                excerpt_id: excerpt_id.to_owned(),
                document_id,
                anchor_id: String::new(),
                inserted_quote: short(&excerpt.text, 120),
                created_at: now_seconds(),
            });
        self.status_message = "摘录已插入正文 / Excerpt inserted into prose".to_owned();
        cx.notify();
    }

    /// Deletes an excerpt card (source chunks stay immutable).
    /// / 删除摘录卡（来源块保持不可变）。
    pub fn confirm_delete_excerpt(
        &mut self,
        excerpt_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(excerpt) = self.project.store.excerpt(excerpt_id).ok().flatten() else {
            return;
        };
        let entity = cx.entity();
        let id = excerpt_id.to_owned();
        let title = excerpt.title.clone();
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let id = id.clone();
            let title = title.clone();
            alert
                .title("删除摘录 / Delete excerpt")
                .content(move |content, _, cx| {
                    let theme = cx.theme().clone();
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(div().child(title.clone()))
                        .child(crate::ui_blocks::note_block(
                            &theme,
                            "只删除摘录卡；来源与原文件保留 / Only the card is removed; the source stays",
                        ))
                })
                .ok_text("删除 / Delete")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        let _ = this.project.store.delete_excerpt(&id);
                        this.materials_excerpt = None;
                        this.reload_materials(cx);
                        this.status_message = "摘录已删除 / Excerpt deleted".to_owned();
                        cx.notify();
                    });
                    true
                })
        });
    }
}

impl Workbench {
    /// Left panel: import action, source list and excerpt notebook.
    /// / 左侧：导入动作、来源列表与摘录本。
    pub fn render_materials_sidebar(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let selected_source = self.materials_source.clone();
        let selected_excerpt = self.materials_excerpt.clone();
        let filter = self.materials_search.read(cx).value().trim().to_lowercase();
        let selected_tags = &self.materials_tag_filter;
        let source_tag_map = &self.materials_source_tag_map;
        let excerpt_tag_map = &self.materials_excerpt_tag_map;
        let tags_ok = |tags: Option<&Vec<String>>| {
            selected_tags
                .iter()
                .all(|tag| tags.is_some_and(|tags| tags.contains(tag)))
        };
        let source_matches = |source: &SourceRow| {
            (filter.is_empty() || source.title.to_lowercase().contains(&filter))
                && tags_ok(source_tag_map.get(&source.id))
        };
        let excerpt_matches = |excerpt: &ExcerptRow| {
            (filter.is_empty()
                || excerpt.title.to_lowercase().contains(&filter)
                || excerpt.text.to_lowercase().contains(&filter)
                || excerpt.note.to_lowercase().contains(&filter))
                && tags_ok(excerpt_tag_map.get(&excerpt.id))
        };
        let visible_sources = self
            .sources
            .iter()
            .filter(|row| source_matches(row))
            .count();
        let visible_excerpts = self
            .excerpts
            .iter()
            .filter(|row| excerpt_matches(row))
            .count();
        let mut sources = div().v_flex().gap_1().px_2();
        if self.sources.is_empty() {
            sources = sources.child(
                div()
                    .py_2()
                    .text_size(px(11.))
                    .text_color(theme.muted_foreground)
                    .child("尚未导入来源 / No sources"),
            );
        } else if visible_sources == 0 {
            sources = sources.child(
                div()
                    .py_2()
                    .text_size(px(11.))
                    .text_color(theme.muted_foreground)
                    .child("无匹配来源 / No matching sources"),
            );
        }
        for source in self.sources.iter().filter(|row| source_matches(row)) {
            let id = source.id.clone();
            let active = selected_source.as_deref() == Some(source.id.as_str());
            let row_element = div()
                .id(format!("source-row-{}", source.id))
                .v_flex()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .when(active, |element| element.bg(theme.list_active))
                .hover(|style| style.bg(theme.list_hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.select_materials_source(&id, cx)))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .child(source.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(format!("{} 块", source.chunk_count)),
                );
            let open_entity = cx.entity();
            let open_id = source.id.clone();
            let workspace_entity = cx.entity();
            sources = sources.child(context_menu(
                format!("source-context-{}", source.id),
                row_element.into_any_element(),
                vec![
                    ContextMenuItem::new("打开来源", move |_, cx| {
                        open_entity.update(cx, |this, cx| {
                            this.select_materials_source(&open_id, cx);
                        });
                    }),
                    ContextMenuItem::new("打开素材工作区", move |_, cx| {
                        workspace_entity.update(cx, |this, cx| {
                            this.select_workspace(WorkspaceKind::Materials, cx);
                        });
                    }),
                ],
            ));
        }
        let mut excerpts = div().v_flex().gap_1().px_2();
        if self.excerpts.is_empty() {
            excerpts = excerpts.child(
                div()
                    .py_2()
                    .text_size(px(11.))
                    .text_color(theme.muted_foreground)
                    .child("还没有摘录卡 / No excerpts"),
            );
        } else if visible_excerpts == 0 {
            excerpts = excerpts.child(
                div()
                    .py_2()
                    .text_size(px(11.))
                    .text_color(theme.muted_foreground)
                    .child("无匹配摘录 / No matching excerpts"),
            );
        }
        for excerpt in self.excerpts.iter().filter(|row| excerpt_matches(row)) {
            let id = excerpt.id.clone();
            let active = selected_excerpt.as_deref() == Some(excerpt.id.as_str());
            let row_element = div()
                .id(format!("excerpt-row-{}", excerpt.id))
                .v_flex()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .when(active, |element| element.bg(theme.list_active))
                .hover(|style| style.bg(theme.list_hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.select_excerpt(&id, cx)))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .child(if excerpt.title.is_empty() {
                            short(&excerpt.text, 20)
                        } else {
                            excerpt.title.clone()
                        }),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(short(&excerpt.text, 28)),
                );
            let open_entity = cx.entity();
            let open_id = excerpt.id.clone();
            let insert_entity = cx.entity();
            let insert_id = excerpt.id.clone();
            let delete_entity = cx.entity();
            let delete_id = excerpt.id.clone();
            excerpts = excerpts.child(context_menu(
                format!("excerpt-context-{}", excerpt.id),
                row_element.into_any_element(),
                vec![
                    ContextMenuItem::new("打开编辑", move |window, cx| {
                        open_entity.update(cx, |this, cx| {
                            this.open_excerpt_editor(&open_id, window, cx);
                        });
                    }),
                    ContextMenuItem::new("插入正文", move |window, cx| {
                        insert_entity.update(cx, |this, cx| {
                            this.insert_excerpt(&insert_id, window, cx);
                        });
                    }),
                    ContextMenuItem::new("删除摘录…", move |window, cx| {
                        delete_entity.update(cx, |this, cx| {
                            this.confirm_delete_excerpt(&delete_id, window, cx);
                        });
                    })
                    .danger(),
                ],
            ));
        }
        div()
            .v_flex()
            .size_full()
            .h_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .v_flex()
                    .flex_none()
                    .gap_2()
                    .p_3()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("素材 / Materials"),
                    )
                    .child(
                        Button::new("import-material")
                            .primary()
                            .small()
                            .w_full()
                            .icon(gpui_kit::assets::IconName::Plus)
                            .label("导入素材 / Import")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_import_picker(window, cx)
                            })),
                    )
                    .child(
                        Button::new("paste-html")
                            .outline()
                            .xsmall()
                            .w_full()
                            .label("粘贴 HTML / Paste HTML")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_paste_html_dialog(window, cx)
                            })),
                    )
                    .child(Input::new(&self.materials_search))
                    .when(!self.materials_all_tags.is_empty(), |header| {
                        let mut chips = div()
                            .v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child("标签（同时满足） / Tags (AND)"),
                            )
                            .child(div().h_flex().flex_wrap().gap_1().children(
                                self.materials_all_tags.iter().map(|tag| {
                                    let selected = self.materials_tag_filter.contains(tag);
                                    let tag_value = tag.clone();
                                    Button::new(format!("materials-tag-{tag}"))
                                        .ghost()
                                        .xsmall()
                                        .when(selected, |button| button.primary())
                                        .label(tag.clone())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(index) = this
                                                .materials_tag_filter
                                                .iter()
                                                .position(|value| value == &tag_value)
                                            {
                                                this.materials_tag_filter.remove(index);
                                            } else {
                                                this.materials_tag_filter.push(tag_value.clone());
                                            }
                                            cx.notify();
                                        }))
                                }),
                            ));
                        if !self.materials_tag_filter.is_empty() {
                            chips = chips.child(
                                Button::new("materials-tag-clear")
                                    .ghost()
                                    .xsmall()
                                    .label("清除标签筛选")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.materials_tag_filter.clear();
                                        cx.notify();
                                    })),
                            );
                        }
                        header.child(chips)
                    }),
            )
            .child(
                div()
                    .id("materials-sidebar-scroll")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_2()
                    .py_2()
                    .child(
                        div()
                            .px_3()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child("来源 / Sources"),
                    )
                    .child(sources)
                    .child(
                        div()
                            .px_3()
                            .pt_2()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child("摘录 / Excerpts"),
                    )
                    .child(excerpts),
            )
            .into_any_element()
    }
}

impl Workbench {
    /// Main pane: source chunks or the selected excerpt card.
    /// / 主面板：来源块或选中的摘录卡。
    pub fn render_materials_detail(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let source = self
            .materials_source
            .as_ref()
            .and_then(|id| self.sources.iter().find(|row| row.id == *id).cloned());
        let excerpt = self
            .materials_excerpt
            .as_ref()
            .and_then(|id| self.excerpts.iter().find(|row| row.id == *id).cloned());
        if let Some(source) = source {
            let mut chunks = div().v_flex().gap_2().p_5();
            for chunk in &self.materials_chunks {
                let id = chunk.id.clone();
                chunks = chunks.child(
                    div()
                        .v_flex()
                        .gap_1()
                        .p_2()
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(6.))
                        .child(div().text_size(px(12.)).child(short(&chunk.text, 240)))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(theme.muted_foreground)
                                        .child(chunk.locator.clone()),
                                )
                                .child(div().flex_1())
                                .child(
                                    Button::new(format!("chunk-excerpt-{}", chunk.id))
                                        .outline()
                                        .xsmall()
                                        .label("存为摘录")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.create_excerpt_from_chunk(&id, cx)
                                        })),
                                ),
                        ),
                );
            }
            return div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(theme.background)
                .child(
                    div()
                        .v_flex()
                        .flex_none()
                        .gap_1()
                        .p_4()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(source.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "{} · {} 块 · 原文件 {}",
                                    source.parser_version,
                                    source.chunk_count,
                                    source.original_filename
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(if self.materials_source_tags.is_empty() {
                                    "标签：无 / No tags".to_owned()
                                } else {
                                    format!("标签：{}", self.materials_source_tags.join("、"))
                                })
                                .child(
                                    Button::new("source-tags-edit")
                                        .ghost()
                                        .xsmall()
                                        .label("编辑标签")
                                        .on_click({
                                            let id = source.id.clone();
                                            cx.listener(move |this, _, window, cx| {
                                                this.open_source_tags_editor(&id, window, cx);
                                            })
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("materials-chunk-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(chunks),
                )
                .into_any_element();
        }
        self.render_materials_excerpt_or_empty(theme, excerpt, cx)
    }
}

impl Workbench {
    fn render_materials_excerpt_or_empty(
        &self,
        theme: gpui_kit::component::theme::Theme,
        excerpt: Option<ExcerptRow>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(excerpt) = excerpt {
            let id = excerpt.id.clone();
            let edit_id = id.clone();
            let insert_id = id.clone();
            let delete_id = id.clone();
            return div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(theme.background)
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .p_4()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(if excerpt.title.is_empty() {
                                    "摘录 / Excerpt".to_owned()
                                } else {
                                    excerpt.title.clone()
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_1()
                                .child(
                                    Button::new("excerpt-edit")
                                        .ghost()
                                        .xsmall()
                                        .label("编辑")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_excerpt_editor(&edit_id, window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("excerpt-insert")
                                        .primary()
                                        .xsmall()
                                        .label("插入正文")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.insert_excerpt(&insert_id, window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("excerpt-delete")
                                        .ghost()
                                        .xsmall()
                                        .label("删除")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm_delete_excerpt(&delete_id, window, cx)
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("excerpt-detail-scroll")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap_3()
                        .p_5()
                        .child(div().text_size(px(14.)).child(excerpt.text.clone()))
                        .when(!excerpt.note.is_empty(), |body| {
                            body.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .child(format!("备注：{}", excerpt.note)),
                            )
                        })
                        .when(!self.materials_tags.is_empty(), |body| {
                            body.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child(format!("标签：{}", self.materials_tags.join("、"))),
                            )
                        }),
                )
                .into_any_element();
        }
        div()
            .flex_1()
            .h_full()
            .v_flex()
            .items_center()
            .justify_center()
            .gap_2()
            .text_color(theme.muted_foreground)
            .child("导入一个来源，或选择一张摘录卡 / Import a source or select an excerpt")
            .into_any_element()
    }
}

impl Workbench {
    /// Compact materials drawer: the same local filter as the workspace,
    /// sources that jump to their detail, and one-click excerpt insertion.
    /// This replaces the stale "next delivery" placeholder.
    /// / 紧凑素材抽屉：与工作区共用本地筛选，来源可跳到详情，摘录可一键插入；
    /// 替换原先“下一交付”的过期占位。
    pub fn render_materials_drawer_tab(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let filter = self.materials_search.read(cx).value().trim().to_lowercase();
        let sources = self.sources.clone();
        let excerpts = self.excerpts.clone();
        let mut list = div()
            .id("materials-drawer-list")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .px_2()
            .py_2();
        let matching_sources: Vec<_> = sources
            .into_iter()
            .filter(|source| filter.is_empty() || source.title.to_lowercase().contains(&filter))
            .collect();
        let matching_excerpts: Vec<_> = excerpts
            .into_iter()
            .filter(|excerpt| {
                filter.is_empty()
                    || excerpt.title.to_lowercase().contains(&filter)
                    || excerpt.text.to_lowercase().contains(&filter)
                    || excerpt.note.to_lowercase().contains(&filter)
            })
            .collect();
        if matching_sources.is_empty() && matching_excerpts.is_empty() {
            list = list.child(
                div()
                    .py_3()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child(if filter.is_empty() {
                        "还没有素材；在素材工作区导入 / No materials yet"
                    } else {
                        "无匹配素材 / No matching materials"
                    }),
            );
        }
        if !matching_sources.is_empty() {
            list = list.child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("来源 / Sources"),
            );
            for source in matching_sources {
                let id = source.id.clone();
                list = list.child(
                    div()
                        .id(format!("drawer-source-{}", source.id))
                        .v_flex()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.list_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_workspace(WorkspaceKind::Materials, cx);
                            this.select_materials_source(&id, cx);
                        }))
                        .child(div().truncate().text_size(px(12.)).child(source.title))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child(format!("{} 块", source.chunk_count)),
                        ),
                );
            }
        }
        if !matching_excerpts.is_empty() {
            list = list.child(
                div()
                    .pt_1()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("摘录 / Excerpts"),
            );
            for excerpt in matching_excerpts {
                let id = excerpt.id.clone();
                let insert_id = excerpt.id.clone();
                let title = if excerpt.title.is_empty() {
                    short(&excerpt.text, 20)
                } else {
                    excerpt.title.clone()
                };
                list = list.child(
                    div()
                        .v_flex()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .hover(|style| style.bg(theme.list_hover))
                        .child(div().truncate().text_size(px(12.)).child(title))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child(short(&excerpt.text, 28)),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_1()
                                .child(
                                    Button::new(format!("drawer-excerpt-open-{id}"))
                                        .ghost()
                                        .xsmall()
                                        .label("打开")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_workspace(WorkspaceKind::Materials, cx);
                                            this.select_excerpt(&id, cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("drawer-excerpt-insert-{insert_id}"))
                                        .outline()
                                        .xsmall()
                                        .label("插入")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.insert_excerpt(&insert_id, window, cx);
                                        })),
                                ),
                        ),
                );
            }
        }
        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .v_flex()
                    .flex_none()
                    .gap_2()
                    .p_2()
                    .child(Input::new(&self.materials_search))
                    .child(
                        Button::new("drawer-open-materials")
                            .outline()
                            .xsmall()
                            .w_full()
                            .label("打开素材工作区 / Materials workspace")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.select_workspace(WorkspaceKind::Materials, cx);
                            })),
                    ),
            )
            .child(list)
            .into_any_element()
    }
}

impl Workbench {
    /// Edits source-level tags. Source files and chunks are immutable; only the
    /// tag links change. / 编辑来源级标签；来源文件与块不可变，仅标签关系变化。
    pub fn open_source_tags_editor(
        &mut self,
        source_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source_id = source_id.to_owned();
        let current = self.materials_source_tags.join(", ");
        let input = cx.new(|cx| {
            let mut input =
                InputState::new(window, cx).placeholder("标签，逗号分隔 / Comma-separated");
            input.set_value(current, window, cx);
            input
        });
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let source_id = source_id.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_source_id = source_id.clone();
            dialog
                .title("来源标签 / Source tags")
                .w(px(460.))
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("source-tags-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("source-tags-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let tags: Vec<String> = footer_input
                                        .read(cx)
                                        .value()
                                        .split([',', '，'])
                                        .map(str::trim)
                                        .filter(|tag| !tag.is_empty())
                                        .map(str::to_owned)
                                        .collect();
                                    footer_entity.update(cx, |this, cx| {
                                        match this.project.store.set_source_tags(
                                            &footer_source_id,
                                            &tags,
                                            now_seconds(),
                                        ) {
                                            Ok(()) => {
                                                this.reload_materials(cx);
                                                this.materials_source_tags = this
                                                    .project
                                                    .store
                                                    .source_tags(&footer_source_id)
                                                    .unwrap_or_default();
                                                this.status_message =
                                                    "来源标签已保存 / Source tags saved".to_owned();
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "来源标签保存失败 / Save tags failed: {error}"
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
