//! TXT export per task scope item 6: UTF-8, chapters in `sort_order` order,
//! each as `title line + blank line + body`. The kit exposes no cross-platform
//! file dialog, so v1 writes to `<project>/exports/export-<timestamp>.txt` and
//! reports the path in the status bar. Export names are never reused: same
//! second collisions take a numeric suffix and existing files are never
//! truncated. A missing chapter body document is a data-integrity error and
//! aborts the export. No shell "open" calls, no network.
//!
//! / TXT 导出：UTF-8、按 sort_order 排列，每章为“标题行 + 空行 + 正文”。
//! 套件无跨平台文件对话框，v1 先写入 `<project>/exports/` 并在状态栏提示路径。
//! 导出文件名绝不复用：同秒碰撞改用数字后缀，绝不截断已有文件；章节缺失正文文档
//! 按数据完整性错误中止导出。不调用 shell 打开命令。

use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use chrono::Utc;
use lorea_store::{Store, StoreError};

/// Export failure with a user-presentable message.
/// / 导出失败；消息可直接展示。
#[derive(Debug)]
pub enum ExportError {
    Io(std::io::Error),
    Store(lorea_store::StoreError),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "export write failed: {error}"),
            Self::Store(error) => write!(f, "export read failed: {error}"),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<std::io::Error> for ExportError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<lorea_store::StoreError> for ExportError {
    fn from(error: lorea_store::StoreError) -> Self {
        Self::Store(error)
    }
}

use gpui_kit::Context;
use gpui_kit::Window;

use crate::workspace::Workbench;

impl Workbench {
    /// Executes a configured export: flushes every cached chapter first,
    /// refuses while anything is unsaved or failed (a stale database copy is
    /// never presented as the latest text), runs the export, then opens the
    /// target directory in the system file manager so the file is visible
    /// immediately — the path is not buried in a status message.
    /// / 执行一次配置好的导出：先保存全部缓存章节；任一未保存或失败则拒绝
    /// （绝不把过期库内文本当作最新内容）；导出成功后在系统文件管理器中打开
    /// 目标目录——路径不再埋在状态消息里。
    pub fn perform_export(
        &mut self,
        request: &ExportRequest,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .active_adapter()
            .is_some_and(|adapter| adapter.editor.read(cx).is_composing())
        {
            self.set_status_message("请先完成当前输入，再导出正文。", cx);
            return;
        }
        self.flush_all(cx);
        let blocked = self
            .adapters
            .values()
            .any(|adapter| adapter.is_dirty() || adapter.failure.is_some());
        if blocked {
            self.set_status_message(
                "Unsaved or failed edits exist; export aborted. \
                 存在未保存或保存失败的内容，已中止导出。",
                cx,
            );
            return;
        }
        let title = self.project_title.clone();
        let mut request = request.clone();
        if request.scope == ExportScope::ActiveChapter {
            request.active_document_id = self
                .active_adapter()
                .map(|adapter| adapter.document_id.clone());
            if request.active_document_id.is_none() {
                self.set_status_message("没有活动章节可导出。", cx);
                return;
            }
        }
        match export_to_dir(&request, &title, &mut self.project.store) {
            Ok(path) => {
                // The file is where the author can see it: reveal the folder.
                // / 让文件出现在作者眼前：直接打开目标文件夹。
                cx.open_with_system(&request.target_dir);
                self.set_status_message(
                    format!("Exported / 已导出: {}", crate::project::display_path(&path)),
                    cx,
                );
            }
            Err(error) => self.set_status_message(error.to_string(), cx),
        }
    }

    /// Export toolbar action: opens the export options dialog instead of
    /// exporting with hidden defaults.
    /// / 导出工具栏动作：打开导出选项对话框，而非以隐藏默认值直接导出。
    pub fn run_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::export_dialog::open_export_dialog(self, window, cx);
    }

    /// The A07 rescue path: exports the active chapter's **author-visible
    /// editor text** while persistence is refused or failed, so the latest
    /// words are never lost behind a blocked save. Reads the live Rope rather
    /// than the core replay: after a failure the editor may hold text the core
    /// never received. No store read, no dirty/failure gate (that is the
    /// point), unique `create_new` names like the regular export.
    /// / A07 的救援通道：持久化被拒或失败时导出活动章**作者可见的编辑器正文**，
    /// 让最新文字不被失败的保存困住。读取实时 Rope 而非 core 回放：失败后编辑器
    /// 可能已有 core 未收到的文字。只走编辑器快照——不读库、不过 dirty/failure
    /// 关卡（这正是其存在意义）；文件名唯一性与常规导出一致。
    pub fn rescue_export(&mut self, cx: &mut Context<Self>) -> Result<PathBuf, ExportError> {
        let exports_dir = self.project.paths.exports.clone();
        self.rescue_export_to(&exports_dir, cx)
    }

    /// Writes a rescue copy into `target_dir` (the alternate-destination path
    /// for a failing project disk). / 把恢复副本写入指定目录（项目盘不可写时
    /// 的另存通道）。
    pub fn rescue_export_to(
        &mut self,
        target_dir: &Path,
        cx: &mut Context<Self>,
    ) -> Result<PathBuf, ExportError> {
        let Some(adapter) = self.active_adapter() else {
            return Err(ExportError::Store(StoreError::InvalidDocument(
                "no active chapter to rescue / 没有可救援的活动章节".into(),
            )));
        };
        let snapshot = adapter.recovery_snapshot(cx);
        let path = write_rescue_file(target_dir, &snapshot);
        match &path {
            Ok(path) => self.set_status_message(
                format!(
                    "Rescue copy saved / 恢复副本已保存: {}",
                    crate::project::display_path(path)
                ),
                cx,
            ),
            Err(error) => self.set_status_message(error.to_string(), cx),
        }
        path
    }

    /// Status-bar rescue action: asks for a destination folder (defaulting to
    /// an available writable folder is left to the OS picker) and writes the
    /// editor snapshot there. Cancelling changes nothing.
    /// / 状态栏恢复动作：选择目标文件夹并写入编辑器快照；取消不产生文件。
    pub fn prompt_rescue_export(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择恢复副本保存位置 / Save rescue copy to".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match selection.await {
                Ok(Ok(Some(paths))) => paths.first().cloned(),
                _ => None,
            };
            if let Some(dir) = picked {
                let _ = this.update(cx, |this, cx| {
                    let _ = this.rescue_export_to(&dir, cx);
                });
            }
        })
        .detach();
    }
}

/// Renders text export: optional title + blank line, body, then the configured
/// separator (default blank line) between chapters. The separator never enters
/// a chapter body. / 渲染文本导出：可选标题与空行、正文，按配置在章节间插入
/// 分隔符（默认空行）；分隔符不进入正文。
pub fn render_txt(chapters: &[(String, String)], include_titles: bool, separator: &str) -> String {
    let separator = if separator.is_empty() {
        "\n\n"
    } else {
        separator
    };
    let mut rendered = Vec::with_capacity(chapters.len());
    for (title, body) in chapters {
        let mut chapter = String::new();
        if include_titles {
            chapter.push_str(title.trim());
            chapter.push_str("\n\n");
        }
        chapter.push_str(body.trim_end_matches(['\n', '\r']));
        chapter.push('\n');
        rendered.push(chapter);
    }
    rendered.join(separator)
}

/// The export output format.
/// / 导出输出格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Plain text, one chapter after another (original v1 behavior).
    /// / 纯文本，章节顺序相连（原 v1 行为）。
    Txt,
    /// Markdown with a document title and `##` chapter headings.
    /// / Markdown：文档标题 + `##` 章节标题。
    Markdown,
    /// Annotation content as JSON (plan §12: notes export independently).
    /// / 批注内容导出为 JSON（计划 §12：批注可独立导出）。
    AnnotationsJson,
    /// Annotation content as Markdown. / 批注内容导出为 Markdown。
    AnnotationsMarkdown,
}

impl ExportFormat {
    /// The file extension for this format.
    /// / 该格式的文件扩展名。
    pub fn extension(self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Markdown => "md",
            Self::AnnotationsJson => "json",
            Self::AnnotationsMarkdown => "md",
        }
    }

    /// Whether this format exports annotations instead of prose.
    /// / 该格式导出批注而非正文。
    pub fn is_annotations(self) -> bool {
        matches!(self, Self::AnnotationsJson | Self::AnnotationsMarkdown)
    }
}

/// Which chapters the export covers.
/// / 导出覆盖的章节范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportScope {
    /// Every chapter outside the trash, in order.
    /// / 回收站之外的全部章节，按顺序。
    AllChapters,
    /// Only the currently active chapter.
    /// / 仅当前活动章节。
    ActiveChapter,
}

/// A user-configured export request (format, scope, target directory).
/// / 用户配置的导出请求（格式、范围、目标目录）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRequest {
    pub format: ExportFormat,
    pub scope: ExportScope,
    pub target_dir: PathBuf,
    /// The active chapter's document id, required only for
    /// [`ExportScope::ActiveChapter`].
    /// / 活动章节的文档 ID；仅 [`ExportScope::ActiveChapter`] 需要。
    pub active_document_id: Option<String>,
    /// Whether text exports include chapter titles (plan §12).
    /// / 正文导出是否包含章节标题（计划 §12）。
    pub include_chapter_titles: bool,
    /// Separator inserted between chapters (verbatim; empty means a blank
    /// line). / 章节之间插入的分隔符（原样；空表示空行）。
    pub chapter_separator: String,
}

/// One annotation row in an annotation export. / 批注导出中的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationExport {
    pub chapter_title: String,
    pub quote: String,
    pub state: String,
    pub body: String,
    pub resolved: bool,
    pub created_at: u64,
}

/// Renders Markdown: `# {project title}`, then `## {chapter}` + body per
/// chapter. The body passes through verbatim — the author's characters are
/// never rewritten (plan §3.2 honesty rule).
/// / 渲染 Markdown：`# {项目标题}`，每章 `## {章节}` + 正文。正文原样通过
/// ——绝不改写作者字符（§3.2 保真原则）。
pub fn render_markdown(
    project_title: &str,
    chapters: &[(String, String)],
    include_titles: bool,
    separator: &str,
) -> String {
    let separator = if separator.is_empty() {
        "\n\n"
    } else {
        separator
    };
    let mut out = String::new();
    out.push_str("# ");
    out.push_str(project_title.trim());
    out.push_str("\n\n");
    let mut rendered = Vec::with_capacity(chapters.len());
    for (title, body) in chapters {
        let mut chapter = String::new();
        if include_titles {
            chapter.push_str("## ");
            chapter.push_str(title.trim());
            chapter.push_str("\n\n");
        }
        chapter.push_str(body.trim_end_matches(['\n', '\r']));
        chapter.push('\n');
        rendered.push(chapter);
    }
    out.push_str(&rendered.join(separator));
    out
}

/// Annotation JSON: project, export time and one object per note with chapter,
/// quote, anchor state, resolution and body. / 批注 JSON：项目、导出时间及
/// 每条批注的章节、引文、锚点状态、解决状态与正文。
pub fn render_annotations_json(project_title: &str, entries: &[AnnotationExport]) -> String {
    let exported_at = Utc::now().format("%Y-%m-%d %H:%M:%S UTC").to_string();
    let annotations = entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "chapter": entry.chapter_title,
                "quote": entry.quote,
                "state": entry.state,
                "body": entry.body,
                "resolved": entry.resolved,
                "created_at": entry.created_at,
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string_pretty(&serde_json::json!({
        "project": project_title,
        "exported_at": exported_at,
        "annotations": annotations,
    }))
    .unwrap_or_else(|_| "{}".to_owned())
}

/// Annotation Markdown: chapter sections with the quoted text and the note.
/// / 批注 Markdown：按章节列出引文与批注。
pub fn render_annotations_markdown(project_title: &str, entries: &[AnnotationExport]) -> String {
    let mut out = String::new();
    out.push_str("# ");
    out.push_str(project_title.trim());
    out.push_str(" · 批注 / Annotations\n\n");
    let mut current_chapter = String::new();
    for entry in entries {
        if entry.chapter_title != current_chapter {
            current_chapter = entry.chapter_title.clone();
            out.push_str("## ");
            out.push_str(current_chapter.trim());
            out.push_str("\n\n");
        }
        if !entry.quote.is_empty() {
            out.push_str("> ");
            out.push_str(&entry.quote.replace('\n', "\n> "));
            out.push_str("\n\n");
        }
        out.push_str(&entry.body);
        out.push('\n');
        let state = if entry.resolved {
            "已解决"
        } else {
            "未解决"
        };
        out.push_str(&format!("\n_{state} · {}\n\n", entry.state));
    }
    out
}

/// Exports according to `request` and returns the written path. Trash
/// chapters are excluded (plan §3.3); `ActiveChapter` scope matches by
/// `document_id` (the caller supplies the id), so duplicate chapter titles
/// never leak another chapter's body. Names are never reused: a same-second
/// collision takes an incrementing numeric suffix, and every file is opened
/// with `create_new` so previous exports can never be truncated. A chapter
/// row referencing a missing body document aborts the export with a
/// data-integrity error instead of emitting an empty chapter.
/// / 按 `request` 导出并返回写入路径；回收站章节不参与；`ActiveChapter` 范围按
/// `document_id` 匹配（由调用方传入），重名章节不会泄漏彼此正文。文件名绝不复用：
/// 同秒碰撞递增数字后缀，一律 create_new 打开不会截断旧导出。章节缺失正文文档时
/// 按数据完整性错误中止，绝不输出空章节。
pub fn export_to_dir(
    request: &ExportRequest,
    project_title: &str,
    store: &mut Store,
) -> Result<PathBuf, ExportError> {
    fs::create_dir_all(&request.target_dir)?;

    let mut chapters: Vec<(String, String)> = Vec::new();
    let mut annotation_entries: Vec<AnnotationExport> = Vec::new();
    let annotations_only = request.format.is_annotations();
    for row in store.chapters()? {
        if row.deleted_at.is_some() {
            continue;
        }
        if let ExportScope::ActiveChapter = request.scope {
            let Some(active_document_id) = &request.active_document_id else {
                return Err(ExportError::Store(StoreError::InvalidDocument(
                    "active-chapter export requested without an active document".into(),
                )));
            };
            if row.document_id != *active_document_id {
                continue;
            }
        }
        // A missing body is a data-integrity error, never a silent empty
        // chapter in the export. / 缺失正文是数据完整性错误，绝不静默导出空章节。
        let document = store.load(&row.document_id)?.ok_or_else(|| {
            ExportError::Store(StoreError::InvalidDocument(format!(
                "chapter {:?} references missing document {:?}; refusing a partial export",
                row.id, row.document_id
            )))
        })?;
        if annotations_only {
            let anchors: HashMap<&str, &lorea_store::StoredAnchor> = document
                .anchors
                .iter()
                .map(|anchor| (anchor.id.as_str(), anchor))
                .collect();
            for note in store.annotations(&row.document_id)? {
                let (quote, state) = anchors
                    .get(note.anchor_id.as_str())
                    .map(|anchor| (anchor.quote.clone(), anchor.state.clone()))
                    .unwrap_or_else(|| (String::new(), "Missing".to_owned()));
                annotation_entries.push(AnnotationExport {
                    chapter_title: row.title.clone(),
                    quote,
                    state,
                    body: note.body,
                    resolved: note.resolved_at.is_some(),
                    created_at: note.created_at,
                });
            }
        } else {
            chapters.push((row.title, document.text));
        }
    }

    // Read-only steps finish before any file exists: a store failure never
    // leaves a half-written export behind.
    // / 只读步骤全部成功后才创建文件：存储层失败不会留下半成品导出。
    let timestamp = Utc::now().format("%Y%m%d-%H%M%S");
    let mut path = request
        .target_dir
        .join(format!("export-{timestamp}.{}", request.format.extension()));
    let mut suffix = 0_u32;
    // create_new never truncates an existing export; same-second collisions
    // take a numeric suffix instead. / create_new 绝不截断已有导出；同秒碰撞改加后缀。
    let mut file = loop {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => break file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                suffix += 1;
                path = request.target_dir.join(format!(
                    "export-{timestamp}-{suffix}.{}",
                    request.format.extension()
                ));
            }
            Err(error) => return Err(error.into()),
        }
    };
    let text = match request.format {
        ExportFormat::Txt => render_txt(
            &chapters,
            request.include_chapter_titles,
            &request.chapter_separator,
        ),
        ExportFormat::Markdown => render_markdown(
            project_title,
            &chapters,
            request.include_chapter_titles,
            &request.chapter_separator,
        ),
        ExportFormat::AnnotationsJson => {
            render_annotations_json(project_title, &annotation_entries)
        }
        ExportFormat::AnnotationsMarkdown => {
            render_annotations_markdown(project_title, &annotation_entries)
        }
    };
    let write = match file.write_all(text.as_bytes()) {
        Ok(()) => file.sync_all(),
        Err(error) => Err(error),
    };
    if let Err(error) = write {
        // The partially written file was created exclusively by this call;
        // remove it so a failed export never leaves a truncated artifact.
        // / 半成品文件由本次独占创建，失败即删除，不留截断产物。
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(path)
}

/// Back-compat wrapper: the original whole-book TXT export into the
/// project's `exports/` directory.
/// / 兼容封装：原始的整书 TXT 导出到项目 `exports/` 目录。
pub fn export_project_txt(project_dir: &Path, store: &mut Store) -> Result<PathBuf, ExportError> {
    let request = ExportRequest {
        format: ExportFormat::Txt,
        scope: ExportScope::AllChapters,
        target_dir: project_dir.join("exports"),
        active_document_id: None,
        include_chapter_titles: true,
        chapter_separator: "

"
        .to_owned(),
    };
    let title = store
        .project()
        .ok()
        .flatten()
        .map(|row| row.title)
        .unwrap_or_else(|| "Untitled".to_owned());
    export_to_dir(&request, &title, store)
}

/// Writes one rescue copy: `rescue-<timestamp>.txt`, writer metadata + the
/// editor snapshot. Same `create_new` uniqueness as the regular export, and a
/// failed write removes the half-written file. The header identifies the
/// document, revisions, UTC capture time and any pending composition so the
/// copy is recoverable without guessing which text it holds.
/// / 写入一份恢复副本：`rescue-<timestamp>.txt`，含文档身份、版本、UTC 时间与
/// 组合态提示及编辑器快照。与常规导出相同的 create_new 唯一性；写失败即删除
/// 半成品。
pub fn write_rescue_file(
    target_dir: &Path,
    snapshot: &crate::editor_adapter::RecoverySnapshot,
) -> Result<PathBuf, ExportError> {
    fs::create_dir_all(target_dir)?;
    let timestamp = Utc::now().format("%Y%m%d-%H%M%S");
    let mut path = target_dir.join(format!("rescue-{timestamp}.txt"));
    let mut suffix = 0_u32;
    let mut file = loop {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => break file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                suffix += 1;
                path = target_dir.join(format!("rescue-{timestamp}-{suffix}.txt"));
            }
            Err(error) => return Err(error.into()),
        }
    };
    let mut text = format!(
        "{}（恢复副本 / rescue copy）\n\
         文档 ID / Document ID: {}\n\
         存储版本 / Persisted revision: {} · 会话版本 / Session revision: {}\n\
         时间 / Time: {}\n",
        snapshot.title.trim(),
        snapshot.document_id,
        snapshot.persisted_revision,
        snapshot.session_revision,
        snapshot.captured_at_utc,
    );
    if snapshot.editor_text != snapshot.core_text {
        text.push_str("注意 / Note: 编辑器与内核正文不一致，本副本采用编辑器正文 / editor and core text differ; this copy uses the editor text.\n");
    }
    if snapshot.composition_pending {
        text.push_str("注意 / Note: 捕获时组合输入尚未结束，副本可能包含未上屏文本 / an IME composition was pending; this copy may include preedit text.\n");
    }
    text.push('\n');
    text.push_str(snapshot.editor_text.trim_end_matches(['\n', '\r']));
    text.push('\n');
    let write = match file.write_all(text.as_bytes()) {
        Ok(()) => file.sync_all(),
        Err(error) => Err(error),
    };
    if let Err(error) = write {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(path)
}
