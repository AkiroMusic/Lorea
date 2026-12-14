//! Writing workbench per plan §3.1: top bar with project title, three-pane
//! layout (chapter sidebar 200–260 dp collapsible, flexible editor, bottom
//! status bar), autosave ownership and chapter lifecycle actions.
//!
//! / 计划 §3.1 的写作工作台：顶部项目标题栏、三栏布局（可收起章节栏、弹性正文、
//! 底部状态栏）、自动保存与章节生命周期动作。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnimationExt as _, AnyElement, App, AppContext as _, Context, Entity, EntityInputHandler as _,
    EventEmitter, Global, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Task, WeakEntity, Window, div, px, relative,
};
use lorea_core::EditOrigin;
use lorea_store::{
    AnnotationRow, AssetRow, ChapterRow, DocumentVersionRow, EntityKind, EntityLinkHit, EntityRow,
    ExcerptRow, MentionCandidateRow, SourceChunkRow, SourceRow,
};

use crate::editor_adapter::{AutosavePolicy, ChapterAdapter};
use crate::project::{OpenedProject, Typography};
use crate::status_bar::word_count;
use crate::store_worker::SaveWorker;

/// Autosave scheduler cadence: the tick re-evaluates debounce/force due times;
/// saving itself follows `SAVE_DEBOUNCE` / `SAVE_FORCE`.
/// / 自动保存轮询周期；实际保存时机仍由 500ms 去抖与 2s 强制上限决定。
const AUTOSAVE_TICK: Duration = Duration::from_millis(100);

/// Session-state key holding the last active chapter id (migration 0003).
/// / 会话状态键：上次活动章节 ID（迁移 0003）。
const SESSION_ACTIVE_KEY: &str = "active_chapter_id";

/// Session-state key prefix for per-document cursor offsets (UTF-8 bytes).
/// / 会话状态键前缀：逐文档光标偏移（UTF-8 字节）。
fn cursor_key(document_id: &str) -> String {
    format!("cursor:{document_id}")
}

/// Weak handle to the currently open workbench, used by the quit hook.
/// / 当前打开工作台的弱引用；供退出钩子使用。
#[derive(Default)]
pub struct ActiveWorkbench(pub Option<WeakEntity<Workbench>>);

impl Global for ActiveWorkbench {}

/// Best-effort flush of the open workbench's pending edits at quit time.
/// / 退出时尽力保存已打开工作台的待写内容。
pub fn flush_active_workbench(cx: &mut App) {
    let weak = cx
        .try_global::<ActiveWorkbench>()
        .and_then(|global| global.0.clone());
    if let Some(entity) = weak.and_then(|weak| weak.upgrade()) {
        entity.update(cx, |workbench, cx| workbench.flush_all(cx));
    }
}

/// The root application view: home launcher or an open workbench. v1 keeps one
/// project per window (plan §3.1); switching projects returns to the home
/// launcher first.
/// / 应用根视图：首页启动器或已打开的工作台；v1 单窗口单项目，切换项目先回首页。
pub enum Screen {
    Home(Entity<crate::home::Home>),
    Workbench(Entity<Workbench>),
}

/// Root view entity owning the current screen.
/// / 持有当前屏幕的根视图实体。
pub struct AppView {
    pub screen: Screen,
}

/// The workspace selected in the activity bar (plan §3.1: 写作/素材/设定/时间线).
/// Only Writing has workbench content in phase 1; the rest render honest
/// placeholder panels.
/// / 活动栏选中的工作区（计划 §3.1：写作/素材/设定/时间线）。阶段 1 仅写作有
/// 实际内容，其余显示诚实的占位面板。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceKind {
    Writing,
    Materials,
    Lore,
    Relations,
    Timeline,
}

impl WorkspaceKind {
    /// All activity-bar entries in display order.
    /// / 活动栏条目按展示顺序排列。
    pub const ALL: [Self; 5] = [
        Self::Writing,
        Self::Materials,
        Self::Lore,
        Self::Relations,
        Self::Timeline,
    ];

    /// Bilingual label shown in tooltips.
    /// / 工具提示中的双语标签。
    pub fn label(self) -> &'static str {
        match self {
            Self::Writing => "写作 / Writing",
            Self::Materials => "素材 / Materials",
            Self::Lore => "设定 / Lore",
            Self::Relations => "关系 / Relations",
            Self::Timeline => "时间线 / Timeline",
        }
    }

    /// Activity-bar icon (kit `IconName` catalog).
    /// / 活动栏图标（kit IconName 图标集）。
    pub fn icon(self) -> IconName {
        match self {
            Self::Writing => IconName::BookOpen,
            Self::Materials => IconName::Library,
            Self::Lore => IconName::Users,
            Self::Relations => IconName::Network,
            Self::Timeline => IconName::Clock,
        }
    }
}

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match &mut self.screen {
            Screen::Home(home) => home.clone().into_any_element(),
            Screen::Workbench(workbench) => workbench.clone().into_any_element(),
        }
    }
}

/// The right context drawer tab (plan §3.1: annotations/materials/lore, plus
/// the finite history panel). `/ 右侧上下文抽屉标签（批注/素材/设定，另加有限
/// 历史面板）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerTab {
    Annotations,
    History,
    Materials,
    Lore,
}

impl DrawerTab {
    /// Bilingual tab label. / 双语标签。
    pub fn label(self) -> &'static str {
        match self {
            Self::Annotations => "批注",
            Self::History => "历史",
            Self::Materials => "素材",
            Self::Lore => "设定",
        }
    }
}

/// Timeline filter: all events, only those with story time, only unknown
/// times, or hidden times. / 时间线筛选：全部、仅已知时间、仅未知时间、隐藏。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineFilter {
    All,
    Known,
    Unknown,
    Hidden,
}

impl TimelineFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Known, Self::Unknown, Self::Hidden];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Known => "已知时间",
            Self::Unknown => "未知时间",
            Self::Hidden => "已隐藏",
        }
    }
}

/// One timeline row: the event entity, its optional stored time and a plain
/// summary from the event's scalar field. / 时间线行：事件实体、可选时间与
/// 事件标量字段中的摘要。
#[derive(Clone)]
pub struct TimelineRow {
    pub entity: EntityRow,
    pub time: Option<lorea_store::EventTimeRow>,
    pub summary: String,
}

/// Annotation list filter (plan §3.4: all / open / resolved).
/// / 批注列表筛选（全部 / 未解决 / 已解决）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationFilter {
    All,
    Open,
    Resolved,
}

impl AnnotationFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Open => "未解决",
            Self::Resolved => "已解决",
        }
    }
}

/// The writing workbench state: opened project, chapter cache, per-chapter
/// editor adapters, autosave ownership.
/// / 写作工作台状态：已打开项目、章节缓存、每章编辑器适配器、自动保存。
pub struct Workbench {
    /// Serial writer thread owning the second connection. Declared before
    /// `project` so shutdown drains saves while the project lock is still held.
    /// / 串行写线程（第二连接）；声明在 project 之前，析构时先排干保存再释放锁。
    save_worker: Option<SaveWorker>,
    /// Opened project (database + held OS lock). Dropping the entity releases
    /// the lock; normal close paths flush first.
    pub project: OpenedProject,
    /// Database-authoritative project title (plan §5.1).
    pub project_title: String,
    /// Optional author shown in the project card. / 项目卡显示的可选作者。
    pub project_author: String,
    /// Optional project description. / 可选项目简介。
    pub project_description: String,
    /// All chapter rows, ordered by outline position (includes trash rows).
    pub chapters: Vec<ChapterRow>,
    /// Volumes for the chapter outline. / 章节大纲的卷。
    pub chapter_groups: Vec<lorea_store::ChapterGroupRow>,
    /// Collapsed volume keys (`""` is the ungrouped section). / 折叠的卷键。
    pub collapsed_chapters: HashSet<String>,
    /// Volume targeted by “new chapter”, when one is selected.
    /// / 选中卷时，“新建章节”的目标卷。
    pub selected_chapter_group: Option<String>,
    /// Inline rename target in the outline. / 大纲中的内联重命名目标。
    pub outline_rename_target: Option<crate::chapter_list::OutlineRenameTarget>,
    /// Shared inline rename input. / 共享的内联重命名输入框。
    pub outline_rename_input: Entity<InputState>,
    /// Per-chapter adapters keyed by chapter ID.
    pub adapters: HashMap<String, ChapterAdapter>,
    /// Subscriptions that fold editor events into the adapters.
    pub subscriptions: Vec<Subscription>,
    /// Active chapter ID (the one whose editor is mounted).
    pub active: Option<String>,
    /// Autosave debounce/force policy for the active document.
    pub autosave: AutosavePolicy,
    /// Chapter panel visibility.
    pub sidebar_open: bool,
    /// Chapters group collapsed state in the panel.
    pub chapters_open: bool,
    /// Trash group collapsed state in the panel.
    pub trash_open: bool,
    /// Chapter drag hover target (row + upper/lower half). / 章节拖拽悬停目标。
    pub chapter_drag_target: Option<crate::chapter_list::ChapterDropTarget>,
    /// Workspace selected in the activity bar.
    pub workspace: WorkspaceKind,
    /// Sidebar width state (kept across toggles within the session).
    pub resizable_state: Entity<ResizableState>,
    /// Chapter/editor/drawer split state when the context drawer is open.
    /// / 上下文抽屉打开时的章节/正文/抽屉分栏状态。
    pub drawer_layout_state: Entity<ResizableState>,
    /// Annotations of the active chapter (content separate from anchors).
    /// / 当前章节的批注（内容与锚点分离）。
    pub annotations: Vec<AnnotationRow>,
    /// Active annotation list filter. / 当前批注筛选。
    pub annotation_filter: AnnotationFilter,
    /// Composer for a new annotation body. / 新批注正文输入框。
    pub annotation_input: Entity<TextareaState>,
    /// Color applied to the next annotation. / 下一条批注的颜色。
    pub annotation_color: String,
    /// Active color filter; `None` shows every color. / 当前颜色筛选；空为全部。
    pub annotation_color_filter: Option<String>,
    /// Vertical split between the annotation list and its filter panel.
    /// / 批注列表与筛选面板之间的纵向分栏状态。
    pub annotation_layout_state: Entity<ResizableState>,
    /// Context drawer visibility and selected tab. / 上下文抽屉可见性与标签。
    pub drawer_open: bool,
    pub drawer_tab: DrawerTab,
    /// Finite history checkpoints of the active chapter. / 当前章节的有限历史。
    pub history: Vec<DocumentVersionRow>,
    /// Last time the 5-minute checkpoint sweep ran. / 上次五分钟历史检查时间。
    pub(crate) last_history_checkpoint: Instant,
    /// Last time the daily-backup check ran. / 上次每日备份检查时间。
    pub(crate) last_backup_check: Instant,
    /// `Instant` of this session's first text modification, arming the daily
    /// backup ~2 minutes later (see backup.rs). / 本次会话首次正文修改的时间，
    /// 约 2 分钟后触发每日备份（见 backup.rs）。
    pub(crate) session_first_modification: Option<Instant>,
    /// Recovery-snapshot cadence per document; keys exist only while a dirty
    /// document has been mirrored. / 每文档恢复快照节拍记录；仅已镜像的脏文档
    /// 持有键。
    recovery_last_write: BTreeMap<String, Instant>,
    /// Set once the session's stale-snapshot check has been scheduled.
    /// / 会话的陈旧快照检查已排程一次。
    recovery_checked: bool,
    /// Lore workspace: active kind filter and search input.
    /// / 设定工作区：当前类型筛选与搜索框。
    pub lore_kind: EntityKind,
    pub lore_search: Entity<InputState>,
    /// Active entities for the current filter. / 当前筛选下的活动词条。
    pub lore_entities: Vec<EntityRow>,
    /// Selected entity id in the lore detail pane. / 设定详情选中的词条 ID。
    pub lore_selected: Option<String>,
    /// Introduction editor (plain text for now; anchors/links arrive with the
    /// link phase). / 介绍编辑器（暂为纯文本；锚点/链接在链接阶段接入）。
    pub lore_intro: Entity<TextareaState>,
    pub(crate) lore_intro_document: Option<String>,
    pub(crate) lore_intro_revision: u64,
    /// Last text known to be persisted for the intro document; the dirty
    /// check compares the shared editor against it.
    /// / 介绍文档最近已持久化的文本；脏检查将共享编辑器与之比较。
    pub(crate) lore_intro_saved_text: String,
    /// Loaded detail of the selected entity. / 选中词条的已加载详情。
    pub lore_detail: Option<crate::lore::LoreDetail>,
    /// Gallery rows with their resolved assets. / 图集行与已解析资源。
    pub lore_gallery: Vec<(lorea_store::EntityImageRow, AssetRow)>,
    /// Cached story time of the selected event (detail pane display).
    /// / 选中事件的故事时间缓存（详情页展示）。
    pub lore_event_time: Option<lorea_store::EventTimeRow>,
    /// Automatic mention candidates of the active document, with entity name
    /// and quoted text. / 当前文档自动候选，附词条名与引文。
    pub lore_candidates: Vec<(MentionCandidateRow, String, String)>,
    /// Explicit entity links in the active document (painted + backlinks).
    /// / 当前文档的显式实体链接（绘制与出场回查）。
    pub entity_links: Vec<EntityLinkHit>,
    /// Backlinks of the selected lore entity. / 选中词条的出场/链接回查。
    pub lore_backlinks: Vec<EntityLinkHit>,
    /// Drawer lore search and list (all kinds). / 抽屉设定搜索与列表（全部类型）。
    pub drawer_lore_search: Entity<InputState>,
    pub drawer_entities: Vec<EntityRow>,
    /// Range to navigate after a deferred chapter switch. / 切章后待定位范围。
    pub(crate) pending_link_nav: Option<(String, std::ops::Range<usize>)>,
    /// Timeline workspace: events, calendars and filters.
    /// / 时间线工作区：事件、历法与筛选。
    pub timeline_events: Vec<EntityRow>,
    pub timeline_calendars: Vec<lorea_store::CalendarRow>,
    pub timeline_rows: Vec<TimelineRow>,
    pub timeline_search: Entity<InputState>,
    pub timeline_search_value: String,
    pub timeline_filter: TimelineFilter,
    pub timeline_show_hidden: bool,
    /// Hidden events kept off the current rows by the show-hidden gate.
    /// / 因「显示隐藏事件」未开启而被拦在当前列表外的隐藏事件数。
    pub timeline_hidden_count: usize,
    /// Relations workspace: types, rows, focused graph and its camera.
    /// / 关系工作区：类型、关系行、聚焦关系图与相机。
    pub relation_types: Vec<lorea_store::RelationTypeRow>,
    /// Active entities used by relation pickers and name lookup.
    /// / 关系选择器与名称查找使用的活动词条。
    pub relation_entities: Vec<EntityRow>,
    pub relations: Vec<lorea_store::RelationRow>,
    pub relation_search: Entity<InputState>,
    pub relation_search_value: String,
    pub relation_type_filter: Option<String>,
    /// Focused entity of the graph and the hop depth it shows.
    /// / 关系图聚焦词条及展示跳数。
    pub relation_focus: Option<String>,
    pub relation_graph_hops: u8,
    pub relation_graph_visible: bool,
    pub relation_graph_nodes: Vec<crate::graph::GraphNode>,
    pub relation_graph_edges: Vec<lorea_store::RelationRow>,
    pub graph_pins: Vec<lorea_store::GraphPinRow>,
    pub relation_camera: crate::graph::Camera,
    pub graph_selected: Option<String>,
    pub graph_drag: Option<crate::relations_ui::GraphDrag>,
    /// Materials workspace: sources, chunks and excerpt cards.
    /// / 素材工作区：来源、块与摘录卡。
    pub sources: Vec<SourceRow>,
    pub excerpts: Vec<ExcerptRow>,
    /// Materials sidebar filter input. / 素材侧栏筛选输入框。
    pub materials_search: Entity<InputState>,
    pub materials_source: Option<String>,
    pub materials_chunks: Vec<SourceChunkRow>,
    /// Tags of the selected source. / 选中来源的标签。
    pub materials_source_tags: Vec<String>,
    /// Tag filters (AND) and per-row tag caches for the materials lists.
    /// / 素材列表的标签订阅（同时满足）与逐行标签缓存。
    pub materials_tag_filter: Vec<String>,
    pub materials_source_tag_map: HashMap<String, Vec<String>>,
    pub materials_excerpt_tag_map: HashMap<String, Vec<String>>,
    pub materials_all_tags: Vec<String>,
    pub materials_excerpt: Option<String>,
    pub materials_tags: Vec<String>,
    /// Last rendered countdown second for throttled repaints.
    /// / 上次渲染的倒计时整秒，用于节流重绘。
    last_countdown_seconds: Option<u64>,
    /// Transient status-bar message (e.g. export path, errors).
    pub status_message: String,
    /// The home launcher to return to on switch-project (`None` until wired
    /// by the launcher; switching without it surfaces an error instead of
    /// leaving the project half-open).
    /// / 切换项目时返回的首页启动器；未接线时切换仅在状态栏报错。
    switch_target: Option<WeakEntity<AppView>>,
    /// Chapter switch being finalized after the unmark drain.
    pub(crate) pending_switch: Option<String>,
    /// Inline rename of a newly created chapter, started only after its
    /// deferred switch finalizes successfully.
    /// / 新建章节的内联重命名，待其延迟切章 finalize 成功后再启动。
    pub(crate) pending_chapter_rename: Option<String>,
    /// Chapter removal waits for the same composition drain as navigation.
    /// / 回收章节与导航共用组合输入排干过程。
    pending_trash: Option<String>,
    /// Project switch (back to home) being finalized after the unmark drain.
    pending_exit: bool,
    /// True when the pending switch still waits for the unmark flush event.
    switch_awaiting_drain: bool,
    /// Retries left for the deferred finalize (drain guard).
    switch_defer_budget: u8,
    /// Prose typography preferences (§3.2), applied in the editor pane.
    /// / 正文排版偏好（§3.2），正文栏即时生效。
    pub typography: Typography,
    /// Settings panel visibility (typography + theme).
    /// / 设置面板可见性（排版 + 主题）。
    pub settings_open: bool,
    /// Immersive mode (§3.1): chrome hidden, editor and status bar remain;
    /// Esc restores. Sidebar visibility survives the round trip.
    /// / 沉浸模式（§3.1）：隐藏外围导航，保留正文与状态栏；Esc 退出。侧栏
    /// 可见性往返保留。
    pub immersive: bool,
    /// Last adapter failure already surfaced in the status bar; prevents an
    /// unbounded append per keystroke after a failure.
    /// / 已展示到状态栏的最近适配器失败；避免失败后每次按键无限追加消息。
    reported_failure: Option<(String, String)>,
    /// The single autosave timer task (GPUI executor, no second runtime).
    _autosave_task: Task<()>,
}

impl Workbench {
    /// Creates a workbench over an opened project and activates the first
    /// chapter. Call from a window build closure so adapters can create their
    /// editor states.
    /// 在已打开项目上创建工作台并激活第一章；需在窗口构建闭包中调用。
    pub fn start(window: &mut Window, cx: &mut App, mut project: OpenedProject) -> Entity<Self> {
        // Start the serial writer before mounting editors: a failed worker
        // start falls back honestly to synchronous saves on this connection.
        // / 挂载编辑器前启动串行写线程；启动失败时诚实回退到本连接的同步保存。
        let worker = SaveWorker::start(&project.paths.database);
        let worker_error = worker.as_ref().err().map(ToString::to_string);
        let save_worker = worker.ok();
        let annotation_input =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("写批注… / Annotation…"));
        let lore_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索词条 / Search lore"));
        let lore_intro =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("介绍 / Introduction"));
        let drawer_lore_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索设定 / Search lore"));
        let materials_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("筛选素材 / Filter"));
        let relation_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索人物或备注 / Search"));
        let timeline_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索事件 / Search events"));
        let outline_rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("重命名 / Rename"));
        cx.new(|cx| {
            // Register for the quit-time flush; cleared on release.
            let weak = cx.weak_entity();
            cx.set_global(ActiveWorkbench(Some(weak)));
            let project_row = project.store.project().ok().flatten();
            let mut workbench = Self {
                save_worker,
                project_title: project_row
                    .as_ref()
                    .map(|row| row.title.clone())
                    .unwrap_or_else(|| project.display_name()),
                project_author: project_row
                    .as_ref()
                    .map(|row| row.author.clone())
                    .unwrap_or_default(),
                project_description: project_row
                    .as_ref()
                    .map(|row| row.description.clone())
                    .unwrap_or_default(),
                project,
                chapters: Vec::new(),
                chapter_groups: Vec::new(),
                collapsed_chapters: HashSet::new(),
                selected_chapter_group: None,
                outline_rename_target: None,
                outline_rename_input,
                adapters: HashMap::new(),
                subscriptions: Vec::new(),
                active: None,
                autosave: AutosavePolicy::default(),
                sidebar_open: true,
                chapters_open: true,
                trash_open: false,
                chapter_drag_target: None,
                workspace: WorkspaceKind::Writing,
                resizable_state: cx.new(|_| ResizableState::default()),
                drawer_layout_state: cx.new(|_| ResizableState::default()),
                annotations: Vec::new(),
                annotation_filter: AnnotationFilter::All,
                annotation_input,
                annotation_color: "yellow".to_owned(),
                annotation_color_filter: None,
                annotation_layout_state: cx.new(|_| ResizableState::default()),
                drawer_open: false,
                drawer_tab: DrawerTab::Annotations,
                history: Vec::new(),
                last_history_checkpoint: Instant::now(),
                last_backup_check: Instant::now(),
                session_first_modification: None,
                recovery_last_write: BTreeMap::new(),
                recovery_checked: false,
                last_countdown_seconds: None,
                lore_kind: EntityKind::Person,
                lore_search,
                lore_entities: Vec::new(),
                lore_selected: None,
                lore_intro,
                lore_intro_document: None,
                lore_intro_revision: 0,
                lore_intro_saved_text: String::new(),
                lore_detail: None,
                lore_gallery: Vec::new(),
                lore_event_time: None,
                lore_candidates: Vec::new(),
                entity_links: Vec::new(),
                lore_backlinks: Vec::new(),
                drawer_lore_search,
                drawer_entities: Vec::new(),
                pending_link_nav: None,
                sources: Vec::new(),
                excerpts: Vec::new(),
                materials_search,
                timeline_events: Vec::new(),
                timeline_calendars: Vec::new(),
                timeline_rows: Vec::new(),
                timeline_search,
                timeline_search_value: String::new(),
                timeline_filter: TimelineFilter::All,
                timeline_show_hidden: false,
                timeline_hidden_count: 0,
                relation_types: Vec::new(),
                relation_entities: Vec::new(),
                relations: Vec::new(),
                relation_search,
                relation_search_value: String::new(),
                relation_type_filter: None,
                relation_focus: None,
                relation_graph_hops: 1,
                relation_graph_visible: true,
                relation_graph_nodes: Vec::new(),
                relation_graph_edges: Vec::new(),
                graph_pins: Vec::new(),
                relation_camera: crate::graph::Camera::default(),
                graph_selected: None,
                graph_drag: None,
                materials_source: None,
                materials_chunks: Vec::new(),
                materials_source_tags: Vec::new(),
                materials_tag_filter: Vec::new(),
                materials_source_tag_map: HashMap::new(),
                materials_excerpt_tag_map: HashMap::new(),
                materials_all_tags: Vec::new(),
                materials_excerpt: None,
                materials_tags: Vec::new(),
                status_message: String::new(),
                switch_target: None,
                pending_switch: None,
                pending_chapter_rename: None,
                pending_trash: None,
                pending_exit: false,
                switch_awaiting_drain: false,
                switch_defer_budget: 0,
                typography: crate::project::load_config().typography.unwrap_or_default(),
                settings_open: false,
                immersive: false,
                reported_failure: None,
                _autosave_task: Task::ready(()),
            };
            workbench.reload_chapters(cx);
            // Keep the lore list in sync with the search box. / 搜索框驱动词条列表。
            let lore_search = workbench.lore_search.clone();
            cx.observe(&lore_search, |this, _, cx| {
                this.reload_lore(cx);
                cx.notify();
            })
            .detach();
            let drawer_search = workbench.drawer_lore_search.clone();
            cx.observe(&drawer_search, |this, _, cx| {
                this.reload_drawer_lore(cx);
                cx.notify();
            })
            .detach();
            // Materials search filters in memory at render; the tag cache
            // rebuilds on panel open and data changes, so typing only
            // re-renders. / 素材搜索在渲染时内存过滤，标签缓存随面板打开与
            // 数据增删改重建，输入仅需重绘。
            let materials_search = workbench.materials_search.clone();
            cx.observe(&materials_search, |_, _, cx| cx.notify())
                .detach();
            // Relation search filters the table on every edit; the graph keeps
            // its own focus. / 关系搜索每次输入即筛选表格，关系图保持自身焦点。
            let relation_search = workbench.relation_search.clone();
            cx.observe(&relation_search, |this, input, cx| {
                this.relation_search_value = input.read(cx).value().to_string();
                this.reload_relations(cx);
            })
            .detach();
            let timeline_search = workbench.timeline_search.clone();
            cx.observe(&timeline_search, |this, input, cx| {
                this.timeline_search_value = input.read(cx).value().to_string();
                this.reload_timeline(cx);
            })
            .detach();
            // Inline outline rename commits on Enter; Escape is handled by the
            // global interceptor. / 大纲内联重命名回车提交；Esc 由全局拦截器取消。
            let rename_input = workbench.outline_rename_input.clone();
            let rename_subscription =
                cx.subscribe_in(&rename_input, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.commit_outline_rename(window, cx);
                    }
                });
            workbench.subscriptions.push(rename_subscription);
            // Application-level keystrokes must be intercepted before the
            // focused editor consumes them; a parent key-down handler never
            // sees Ctrl+S / Ctrl+Shift+F while text input has focus.
            // / 全局快捷键必须在聚焦编辑器消费之前拦截；父级 key-down 在输入
            // 聚焦时收不到 Ctrl+S / Ctrl+Shift+F。
            let shortcut_workbench = cx.weak_entity();
            let shortcut_subscription = cx.intercept_keystrokes(move |event, window, cx| {
                let keystroke = &event.keystroke;
                // Escape leaves immersive mode — or cancels the inline outline
                // rename — only when no dialog or popup is open; those own
                // Escape first. Without this interceptor the focused editor
                // consumed Escape and the advertised exit did nothing.
                // / 仅在没有弹窗/弹层时让 Esc 退出沉浸或取消大纲内联重命名；
                // 弹窗优先。没有该拦截器时聚焦编辑器会吞掉 Esc，界面上的提示
                // 形同虚设。
                if keystroke.key == "escape" {
                    let Some(workbench) = shortcut_workbench.upgrade() else {
                        return;
                    };
                    if workbench.read(cx).outline_rename_target.is_some()
                        && !window.has_active_dialog(cx)
                    {
                        workbench.update(cx, |this, cx| this.cancel_outline_rename(cx));
                        cx.stop_propagation();
                    } else if workbench.read(cx).immersive
                        && !window.has_active_dialog(cx)
                        && !gpui_kit::base::GlobalState::is_in_deferred_context(cx)
                    {
                        workbench.update(cx, |this, cx| this.toggle_immersive(cx));
                        cx.stop_propagation();
                    }
                    return;
                }
                if !(keystroke.modifiers.control || keystroke.modifiers.platform) {
                    return;
                }
                // Dialogs own these intercepted shortcuts while open.
                // / 弹窗打开时这些被拦截的快捷键同样让位于弹窗。
                if keystroke.key.eq_ignore_ascii_case("f")
                    && keystroke.modifiers.shift
                    && !window.has_active_dialog(cx)
                {
                    if let Some(workbench) = shortcut_workbench.upgrade() {
                        workbench.update(cx, |this, cx| {
                            crate::search_dialog::open_search_dialog(this, window, cx);
                        });
                        cx.stop_propagation();
                    }
                } else if keystroke.key.eq_ignore_ascii_case("s")
                    && !keystroke.modifiers.shift
                    && !window.has_active_dialog(cx)
                    && let Some(workbench) = shortcut_workbench.upgrade()
                {
                    workbench.update(cx, |this, cx| this.manual_save(window, cx));
                    cx.stop_propagation();
                }
            });
            workbench.subscriptions.push(shortcut_subscription);
            // Autosave loop: one timer task on the GPUI executor.
            workbench._autosave_task = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(AUTOSAVE_TICK).await;
                    if this
                        .update(cx, |workbench, cx| workbench.autosave_tick(cx))
                        .is_err()
                    {
                        break;
                    }
                }
            });
            if let Some(error) = worker_error {
                workbench.status_message = format!(
                    "后台存储不可用，已回退主线程保存 / Background store unavailable: {error}"
                );
            }
            // Resume the saved session (last active chapter); without one, or
            // if the saved chapter is gone, fall back to the first chapter.
            // / 恢复已存会话（上次活动章节）；无记录或章节已不存在时回落第一章。
            let saved_active = workbench
                .project
                .store
                .get_state(SESSION_ACTIVE_KEY)
                .ok()
                .flatten();
            let resume = saved_active
                .as_deref()
                .and_then(|id| {
                    workbench
                        .chapters
                        .iter()
                        .find(|row| row.id == id && row.deleted_at.is_none())
                        .map(|row| row.id.clone())
                })
                .or_else(|| {
                    workbench
                        .chapters
                        .iter()
                        .find(|row| row.deleted_at.is_none())
                        .map(|row| row.id.clone())
                });
            if let Some(target) = resume {
                workbench.activate(&target, window, cx);
            }
            // Clear the quit-hook handle when the workbench is released.
            cx.on_release(|_, cx| {
                cx.set_global(ActiveWorkbench(None));
            })
            .detach();
            workbench
        })
    }

    /// Refreshes the chapter cache from the store.
    /// / 从存储层刷新章节缓存。
    pub fn reload_chapters(&mut self, cx: &mut Context<Self>) {
        match self.project.store.chapters() {
            Ok(rows) => self.chapters = rows,
            Err(error) => self.status_message = format!("Load chapters failed: {error}"),
        }
        match self.project.store.chapter_groups() {
            Ok(rows) => self.chapter_groups = rows,
            Err(error) => self.status_message = format!("Load volumes failed: {error}"),
        }
        if self
            .selected_chapter_group
            .as_ref()
            .is_some_and(|id| !self.chapter_groups.iter().any(|group| group.id == *id))
        {
            self.selected_chapter_group = None;
        }
        cx.notify();
    }

    /// Active adapter, if a chapter is open.
    /// / 当前激活章的适配器。
    pub fn active_adapter(&self) -> Option<&ChapterAdapter> {
        self.active.as_deref().and_then(|id| self.adapters.get(id))
    }

    fn active_adapter_mut(&mut self) -> Option<&mut ChapterAdapter> {
        self.active
            .clone()
            .and_then(|id| self.adapters.get_mut(&id))
    }

    /// Title of the active chapter for the status bar.
    /// / 状态栏展示的当前章节标题。
    pub fn active_chapter_title(&self) -> &str {
        self.active_adapter()
            .map(|adapter| adapter.title.as_str())
            .unwrap_or("—")
    }

    /// Gets or creates the adapter for a chapter, wiring the editor-event
    /// subscription into this workbench.
    /// 获取或创建章节适配器，并接线编辑器事件订阅。
    fn adapter_for(
        &mut self,
        chapter_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.adapters.contains_key(chapter_id) {
            let Some(row) = self
                .chapters
                .iter()
                .find(|row| row.id == chapter_id)
                .cloned()
            else {
                self.status_message = "章节不存在，无法打开。".to_owned();
                cx.notify();
                return false;
            };
            let persisted = match self.project.store.load(&row.document_id) {
                Ok(Some(document)) => Some(document),
                Ok(None) => {
                    self.status_message = "章节正文缺失，已停止打开以保护项目数据。".to_owned();
                    cx.notify();
                    return false;
                }
                Err(error) => {
                    self.status_message = format!("无法读取章节正文：{error}");
                    cx.notify();
                    return false;
                }
            };
            let adapter =
                ChapterAdapter::new(&row.id, &row.document_id, &row.title, persisted, window, cx);
            if let Some(failure) = &adapter.failure {
                self.status_message = format!("无法载入章节：{failure}");
                cx.notify();
                return false;
            }
            let key = row.id.clone();
            // Plain `subscribe` (not `subscribe_in`): the fold needs no window
            // handle, and event delivery must stay alive across window updates.
            let subscription = cx.subscribe(
                &adapter.editor,
                move |this: &mut Self,
                      _: Entity<gpui_kit::component::input::EditorState>,
                      event: &gpui_kit::component::input::InputEditsEvent,
                      _cx| {
                    this.on_editor_edits(key.clone(), event);
                },
            );
            self.subscriptions.push(subscription);
            self.adapters.insert(row.id.clone(), adapter);
        }
        true
    }

    /// Folds one editor event batch into the owning chapter's core document.
    /// Runs at effect-flush time; the only mutation path from editor to core.
    /// 将编辑器事件批次折算进对应章节的 core 文档；这是编辑器到 core 的唯一写入路径。
    fn on_editor_edits(
        &mut self,
        chapter_id: String,
        event: &gpui_kit::component::input::InputEditsEvent,
    ) {
        if let Some(adapter) = self.adapters.get_mut(&chapter_id) {
            let _ = adapter.handle_edits(event);
            // Surface a failure once per distinct message, never once per
            // keystroke: after a failure every event would otherwise append
            // the same reason to the status line without bound.
            // / 每种失败消息只展示一次，绝不每次按键追加。
            match &adapter.failure {
                Some(failure) => {
                    let key = (chapter_id.clone(), failure.to_string());
                    if self.reported_failure.as_ref() != Some(&key) {
                        self.status_message = format!("保存未完成 / Save pending: {failure}");
                        self.reported_failure = Some(key);
                    }
                }
                None => {
                    if self
                        .reported_failure
                        .as_ref()
                        .is_some_and(|(id, _)| id == &chapter_id)
                    {
                        self.reported_failure = None;
                    }
                }
            }
        }
        if (self.pending_switch.is_some() || self.pending_trash.is_some())
            && self.active.as_deref() == Some(chapter_id.as_str())
        {
            self.switch_awaiting_drain = false;
        }
        // The unmark flush of a pending project switch arrives through the
        // active chapter's adapter as well.
        // // 待执行的项目切换，其 unmark 刷新同样经活动章节适配器到达。
        if self.pending_exit && self.active.as_deref() == Some(chapter_id.as_str()) {
            self.switch_awaiting_drain = false;
        }
        if !event.edits().is_empty() {
            self.autosave.record_edit(Instant::now());
            // First text modification of the session arms the daily-backup
            // policy; later edits keep the original instant.
            // / 会话首次正文修改武装每日备份策略；后续编辑保留最初时刻。
            if self.session_first_modification.is_none() {
                self.session_first_modification = Some(Instant::now());
            }
        }
    }

    /// Activates a chapter immediately (no switch dance). Used at startup and
    /// right after creating a chapter (no composition can be open). Restores
    /// the chapter's saved cursor and records it as the session's last active
    /// chapter.
    /// 立即激活章节（无组合态收尾流程）；用于启动与新建章节后。恢复该章已保存
    /// 的光标，并登记为会话的上次活动章节。
    pub fn activate(&mut self, chapter_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.adapter_for(chapter_id, window, cx) {
            self.active = Some(chapter_id.to_owned());
            self.restore_active_cursor(window, cx);
            // Load this chapter's notes for the drawer and repaint highlights.
            // / 读取该章批注供抽屉使用并重画高亮。
            self.load_annotations(cx);
            self.load_active_entity_links(cx);
            // Automatic candidate indexing: no manual scan needed when the
            // chapter opens; the explicit button remains for a forced refresh.
            // / 自动候选索引：打开章节即刷新，无需手动扫描；按钮仍可强制刷新。
            self.scan_mention_candidates_silent(cx);
            if let Some((document_id, range)) = self.pending_link_nav.clone()
                && self
                    .active_adapter()
                    .is_some_and(|adapter| adapter.document_id == document_id)
                && let Some(adapter) = self.active_adapter()
            {
                adapter.navigate_to_range(range, window, cx);
                self.pending_link_nav = None;
            }
            // Hand keyboard focus to the body editor: startup, chapter switches
            // and new chapters must accept typing (and IME) without a mouse
            // click first. Link navigation above focuses the same editor again,
            // which is harmless.
            // / 把键盘焦点交给正文编辑器：启动、切章与新建章节后无需先点击即可
            // 输入（含中文输入法）；上方的链接导航会再次聚焦同一编辑器，无副作用。
            if let Some(adapter) = self.active_adapter() {
                adapter
                    .editor
                    .update(cx, |editor, cx| editor.focus(window, cx));
            }
            if self.drawer_open && self.drawer_tab == DrawerTab::History {
                self.load_history(cx);
            }
            // Session state is a resume hint only: a write failure costs the
            // next open its starting point, never document data.
            // / 会话状态仅是恢复提示：写入失败只影响下次打开的起点，不伤及正文。
            let _ = self.project.store.set_state(SESSION_ACTIVE_KEY, chapter_id);
        }
        cx.notify();
    }

    /// Restores the active chapter's saved cursor (UTF-8 byte offset) if the
    /// session recorded one.
    /// / 恢复活动章节已保存的光标（UTF-8 字节偏移），若有记录。
    fn restore_active_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document_id) = self.active_adapter().map(|a| a.document_id.clone()) else {
            return;
        };
        let Ok(Some(saved)) = self.project.store.get_state(&cursor_key(&document_id)) else {
            return;
        };
        if let Ok(offset) = saved.parse::<usize>()
            && let Some(adapter) = self.active_adapter()
        {
            adapter.set_cursor_byte_offset(offset, window, cx);
        }
    }

    /// Persists the session resume hints: the active chapter id and its
    /// current cursor offset.
    /// / 持久化会话恢复提示：活动章节 ID 与其当前光标偏移。
    fn save_session_state(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active.clone() else {
            return;
        };
        let _ = self.project.store.set_state(SESSION_ACTIVE_KEY, &active);
        if let Some(adapter) = self.adapters.get(&active)
            && let Some(offset) = adapter.cursor_byte_offset(cx)
        {
            let _ = self
                .project
                .store
                .set_state(&cursor_key(&adapter.document_id), &offset.to_string());
        }
    }

    /// Restores the active chapter's saved cursor on demand (public hook for
    /// tests and future navigation features).
    /// / 按需恢复活动章节已保存光标（公开钩子，供测试与后续导航功能使用）。
    pub fn restore_session_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_active_cursor(window, cx);
    }

    /// Sets the active chapter's cursor to a UTF-8 byte offset.
    /// / 把活动章节光标设置到 UTF-8 字节偏移。
    pub fn set_active_cursor(
        &mut self,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(adapter) = self.active_adapter() {
            adapter.set_cursor_byte_offset(offset, window, cx);
        }
    }

    /// The active chapter's cursor as a UTF-8 byte offset, if a chapter is
    /// open.
    /// / 活动章节光标的 UTF-8 字节偏移；无打开章节时为 None。
    pub fn active_cursor(&self, cx: &App) -> Option<usize> {
        self.active_adapter()
            .and_then(|adapter| adapter.cursor_byte_offset(cx))
    }

    /// Chapter switch per EDITOR-ADAPTER.md: unmark first (ends composition,
    /// keeps text), drain the pending `InputEditsEvent` flush, then flush the
    /// save before swapping editors.
    /// 按 EDITOR-ADAPTER.md 切章：先 unmark、排干事件，再保存并切换编辑器。
    pub fn switch_chapter(
        &mut self,
        chapter_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_switch.is_some()
            || self.pending_exit
            || self.pending_trash.is_some()
            || self.active.as_deref() == Some(chapter_id)
        {
            return;
        }
        self.pending_switch = Some(chapter_id.to_owned());
        self.switch_awaiting_drain = false;
        self.switch_defer_budget = 8;
        let composing = self
            .active_adapter()
            .is_some_and(|adapter| adapter.editor.read(cx).is_composing());
        if composing {
            // The unmark flush emits one event batch at the end of this
            // update; `cx.defer_in` runs after that effect cycle, so the
            // drain completes before the swap.
            let adapter = self.active_adapter_mut().expect("adapter checked above");
            adapter.set_pending_origin(EditOrigin::ImeCommit);
            let editor = adapter.editor.clone();
            editor.update(cx, |state, cx| state.unmark_text(window, cx));
            self.switch_awaiting_drain = true;
        }
        cx.defer_in(window, Self::finalize_switch);
    }

    /// Completes a pending chapter switch: flush-save the outgoing chapter,
    /// then mount the incoming one.
    /// 完成切章：先保存离开的章节，再挂载目标章节。
    fn finalize_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.pending_switch.clone() else {
            return;
        };
        if self.switch_awaiting_drain && self.switch_defer_budget > 0 {
            // The unmark event has not arrived yet; wait one more cycle.
            self.switch_defer_budget -= 1;
            cx.defer_in(window, Self::finalize_switch);
            return;
        }
        self.pending_switch = None;
        if self.switch_awaiting_drain {
            self.pending_chapter_rename = None;
            self.status_message = "输入仍在提交，请稍后重试切换。".to_owned();
            cx.notify();
            return;
        }
        // Record the outgoing chapter's cursor before the swap, so the
        // session resumes where the author left off.
        // / 切换前记录离开章节的光标，会话恢复时回到离开处。
        self.save_session_state(cx);
        self.flush_active(cx);
        if self.has_unsaved_changes() {
            self.pending_chapter_rename = None;
            self.status_message = "保存未完成，已保留当前章节。请先处理保存错误。".to_owned();
            cx.notify();
            return;
        }
        self.activate(&target, window, cx);
        // The rename queued by create_chapter_inline starts only once the new
        // chapter is actually in the editor.
        // / create_chapter_inline 排队的重命名，等新章节真正进入编辑器后再启动。
        if self.pending_chapter_rename.take().as_deref() == Some(target.as_str()) {
            self.start_chapter_rename(&target, window, cx);
        }
    }

    /// Wires the home launcher this workbench returns to on switch-project.
    /// Called by the launcher right after creating the workbench.
    /// / 接线切换项目时返回的首页启动器；由启动器在创建工作台后调用。
    pub fn set_switch_target(&mut self, target: WeakEntity<AppView>) {
        self.switch_target = Some(target);
    }

    /// Project switch (activity-bar bottom action): same flush-first pipeline
    /// as a chapter switch — unmark (ends composition, keeps text), drain the
    /// pending `InputEditsEvent` flush, flush-save — then hand the root view
    /// back to the home launcher. Dropping this workbench releases the project
    /// lock and clears every adapter (plan §3.1: one project per window).
    /// / 切换项目（活动栏底部动作）：与切章相同的“先 unmark、排干事件、再保存”
    /// 管线，随后把根视图交还首页。工作台被释放即解锁并清空全部适配器。
    pub fn switch_to_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_exit || self.pending_switch.is_some() || self.pending_trash.is_some() {
            return;
        }
        if self.switch_target.is_none() {
            // No launcher wired (e.g. tests mounting the workbench directly):
            // refuse honestly instead of leaving the project half-open.
            // / 未接线启动器（如测试直接挂载工作台）：诚实拒绝，不半开项目。
            self.status_message =
                "No home launcher wired; cannot switch projects. / 未接线首页，无法切换项目。"
                    .to_owned();
            cx.notify();
            return;
        }
        self.pending_exit = true;
        self.switch_awaiting_drain = false;
        self.switch_defer_budget = 8;
        let composing = self
            .active_adapter()
            .is_some_and(|adapter| adapter.editor.read(cx).is_composing());
        if composing {
            let adapter = self.active_adapter_mut().expect("adapter checked above");
            adapter.set_pending_origin(EditOrigin::ImeCommit);
            let editor = adapter.editor.clone();
            editor.update(cx, |state, cx| state.unmark_text(window, cx));
            self.switch_awaiting_drain = true;
        }
        cx.defer_in(window, Self::finalize_exit);
    }

    /// Completes a pending project switch: flush-save, then swap the root view
    /// to a fresh home launcher. Aborts (with a status-bar error) when the
    /// active chapter could not be persisted, so nothing is lost silently.
    /// 完成切换项目：先保存，再把根视图换成新的首页。保存失败则中止并报错，
    /// 不静默丢稿。
    fn finalize_exit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_exit {
            return;
        }
        if self.switch_awaiting_drain && self.switch_defer_budget > 0 {
            self.switch_defer_budget -= 1;
            cx.defer_in(window, Self::finalize_exit);
            return;
        }
        self.pending_exit = false;
        if self.switch_awaiting_drain {
            self.status_message = "输入仍在提交，请稍后重试切换项目。".to_owned();
            cx.notify();
            return;
        }
        // Leaving for the launcher: persist the resume hints before any
        // adapter is dropped. A failed introduction flush blocks the switch
        // too. / 返回首页：释放适配器之前先保存会话恢复提示；介绍冲刷失败
        // 同样阻止切换。
        self.save_session_state(cx);
        self.flush_all(cx);
        let blocked = self.has_unsaved_changes() || self.lore_intro_dirty(cx);
        if blocked {
            self.status_message =
                "Save pending or failed; resolve saving before switching projects. / \
                 有未保存内容或保存失败，请先处理再切换项目。"
                    .to_owned();
            cx.notify();
            return;
        }
        // Last chance to record a closing checkpoint while the project is
        // still open. / 项目仍打开时记录关闭检查点。
        self.checkpoint_all_history("close", cx);
        let Some(target) = self.switch_target.clone().and_then(|weak| weak.upgrade()) else {
            self.status_message =
                "Home launcher is gone; cannot switch projects. / 首页已不存在，无法切换项目。"
                    .to_owned();
            cx.notify();
            return;
        };
        let home = cx.new(|cx| crate::home::Home::new(window, cx, target.clone()));
        target.update(cx, |view, cx| {
            view.screen = Screen::Home(home);
            cx.notify();
        });
        // Releasing this workbench (the screen swap above drops the last
        // strong handle) fires `on_release`, which clears the quit-flush
        // registration and lets the OS drop the project lock.
        // / 上面替换屏幕后工作台被释放，on_release 清除退出保存登记，
        // // 操作系统随之释放项目锁。
    }

    /// Autosave tick on the executor task: apply completed worker saves, then
    /// enqueue a new snapshot when the debounce/force policy is due. With the
    /// worker unavailable, falls back to the synchronous path.
    /// / 执行器任务上的自动保存节拍：先应用已完成的 worker 保存，再在到期时入队
    /// 新快照；worker 不可用时回退同步路径。
    pub fn autosave_tick(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let mut changed = false;
        for adapter in self.adapters.values_mut() {
            changed |= adapter.poll_save();
        }
        // Mirror dirty buffers into recovery/ at most every RECOVERY_INTERVAL,
        // so an abnormal exit loses at most one interval instead of the session
        // since the last commit. Mirroring is best effort and never blocks
        // saving. The adapters map is keyed by chapter id, so the dirty scan
        // iterates values directly instead of looking up by document id.
        // / 至多每 RECOVERY_INTERVAL 把脏缓冲镜像进 recovery/，异常退出最多损失
        // 一个提交间隔而非上次提交后的全部会话。镜像尽力而为，绝不阻塞保存。
        // 适配器映射以章节 id 为键，因此脏扫描直接迭代值，而不是按文档 id 查找。
        for adapter in self.adapters.values() {
            if !adapter.is_dirty() {
                continue;
            }
            let mirrored_at = self.recovery_last_write.get(&adapter.document_id).copied();
            if mirrored_at
                .is_some_and(|at| now.duration_since(at) < crate::recovery::RECOVERY_INTERVAL)
            {
                continue;
            }
            let text = adapter.editor_text(cx);
            let revision = adapter.persisted_revision();
            let document_id = adapter.document_id.clone();
            let _ = crate::recovery::write_snapshot(
                &self.project.paths.root,
                &document_id,
                revision,
                &text,
            );
            self.recovery_last_write.insert(document_id, now);
            changed = true;
        }
        // Once a save lands, the mirrored file would no longer be stale; drop
        // it together with its tracker entry. / 保存落库后镜像文件不再 stale；
        // 连同记录一并清除。
        let tracked = self.recovery_last_write.keys().cloned().collect::<Vec<_>>();
        for document_id in tracked {
            let settled = self
                .adapters
                .values()
                .find(|adapter| adapter.document_id == document_id)
                .is_none_or(|adapter| !adapter.is_dirty() && !adapter.has_in_flight_save());
            if settled {
                self.recovery_last_write.remove(&document_id);
                crate::recovery::clear_snapshot(&self.project.paths.root, &document_id);
                changed = true;
            }
        }
        // A failed worker save leaves a retryable failure with unacknowledged
        // edits: re-arm the policy once so the next due tick retries it
        // instead of waiting for new input.
        // / worker 保存失败会留下可重试失败与未确认编辑：重新武装一次策略，
        // 让下一个到期节拍自动重试，而不是等待新输入。
        if !self.autosave.is_pending()
            && self.adapters.values().any(|adapter| {
                adapter.is_dirty()
                    && adapter
                        .failure
                        .as_ref()
                        .is_some_and(crate::editor_adapter::AdapterFailure::retryable)
                    && !adapter.has_in_flight_save()
            })
        {
            self.autosave.on_save_failed(now);
            changed = true;
        }
        // Repaint only when the whole-second countdown changes: the label never
        // shows decimals, so a 10 Hz repaint would buy nothing but distraction.
        // / 仅在整秒倒计时变化时重绘：标签不显示小数，10Hz 重绘只会造成干扰。
        let countdown = self.autosave.remaining(now);
        let seconds = countdown.map(|remaining| remaining.as_millis().div_ceil(1_000) as u64);
        if seconds != self.last_countdown_seconds {
            self.last_countdown_seconds = seconds;
            changed = true;
        }
        if self.autosave.due(now) {
            if let Some(worker) = &self.save_worker {
                let mut failure = None;
                let mut enqueued = false;
                for adapter in self.adapters.values_mut() {
                    match adapter.begin_save(worker) {
                        Ok(started) => enqueued |= started,
                        Err(err) => failure = Some(err),
                    }
                }
                match failure {
                    // The pending series now belongs to the in-flight save;
                    // poll_save re-arms the policy if that save fails.
                    // / 待保存序列已归属在途保存；该保存失败时 poll_save 会
                    // 重新武装策略。
                    Some(failure) => {
                        self.status_message = failure.to_string();
                        if failure.retryable() {
                            self.autosave.on_save_failed(now);
                        } else {
                            self.autosave.on_flushed();
                        }
                        changed = true;
                    }
                    None => {
                        if enqueued {
                            self.autosave.on_flushed();
                            changed = true;
                        }
                    }
                }
            } else {
                self.flush_active(cx);
                return;
            }
        }
        if changed {
            cx.notify();
        }
        self.maybe_checkpoint_history(cx);
        self.maybe_daily_backup(cx, self.session_first_modification);
    }

    /// Flushes the active chapter's pending edits to the store immediately
    /// and waits for the commit receipt. Used by manual save, chapter switch
    /// and quit. / 立即保存当前章节并等待提交回执；手动保存、切章与退出共用。
    pub fn flush_active(&mut self, cx: &mut Context<Self>) {
        let Some(chapter_id) = self.active.clone() else {
            self.autosave.on_flushed();
            cx.notify();
            return;
        };
        let Workbench {
            adapters,
            save_worker,
            project,
            status_message,
            ..
        } = self;
        // Disjoint borrows: the adapter cache vs the worker/store.
        // / 不相交借用：适配器缓存与 worker/存储。
        let result = match adapters.get_mut(&chapter_id) {
            Some(adapter) => match save_worker {
                Some(worker) => adapter.persist_blocking(worker),
                None => adapter.persist(&mut project.store),
            },
            None => Ok(()),
        };
        // The pending series is consumed only once the store acknowledged the
        // flush; a retryable failure re-arms the countdown so the autosave
        // tick retries on its own.
        // / 待保存序列仅在存储确认后才算消费；可重试失败重新武装倒计时，
        // 让自动保存节拍自行重试。
        match result {
            Ok(()) => self.autosave.on_flushed(),
            Err(failure) => {
                // Keep dirty state (the adapter did); surface the reason.
                *status_message = failure.to_string();
                if failure.retryable() {
                    self.autosave.on_save_failed(Instant::now());
                } else {
                    // A conflict or desync consumed the attempt: autosave
                    // stops until the user acts, as before.
                    // / 冲突或失配已消费本次尝试：与此前一致，自动保存暂停，
                    // 等待用户处理。
                    self.autosave.on_flushed();
                }
            }
        }
        cx.notify();
    }

    /// Whether any cached chapter still needs attention before releasing it.
    /// / 释放项目之前检查全部缓存章节。
    pub fn has_unsaved_changes(&self) -> bool {
        self.adapters.values().any(|adapter| {
            adapter.is_dirty() || adapter.failure.is_some() || adapter.has_in_flight_save()
        })
    }

    pub fn flush_all(&mut self, cx: &mut Context<Self>) {
        self.autosave.on_flushed();
        // The shared introduction has no chapter adapter; flush it alongside
        // the chapters (quit / close / project switch). / 共享介绍没有章节
        // 适配器；退出、关窗与切项目路径与章节一并冲刷。
        self.flush_lore_intro(cx);
        let Workbench {
            adapters,
            save_worker,
            project,
            status_message,
            ..
        } = self;
        for adapter in adapters.values_mut() {
            let result = match save_worker {
                Some(worker) => adapter.persist_blocking(worker),
                None => adapter.persist(&mut project.store),
            };
            if let Err(failure) = result {
                *status_message = failure.to_string();
            }
        }
        cx.notify();
    }

    /// Ends composition before a chapter can be moved to the trash.
    /// / 章节进入回收站之前完成组合输入。
    pub fn request_trash(&mut self, chapter_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_trash.is_some() || self.pending_switch.is_some() || self.pending_exit {
            return;
        }
        self.pending_trash = Some(chapter_id.to_owned());
        self.switch_awaiting_drain = false;
        self.switch_defer_budget = 8;
        if let Some(adapter) = self.active_adapter_mut()
            && adapter.editor.read(cx).is_composing()
        {
            adapter.set_pending_origin(EditOrigin::ImeCommit);
            let editor = adapter.editor.clone();
            editor.update(cx, |state, cx| state.unmark_text(window, cx));
            self.switch_awaiting_drain = true;
        }
        cx.defer_in(window, Self::finalize_trash);
    }

    fn finalize_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switch_awaiting_drain && self.switch_defer_budget > 0 {
            self.switch_defer_budget -= 1;
            cx.defer_in(window, Self::finalize_trash);
            return;
        }
        let Some(id) = self.pending_trash.take() else {
            return;
        };
        if self.switch_awaiting_drain {
            self.status_message = "输入仍在提交，未移动章节。".to_owned();
            cx.notify();
            return;
        }
        self.flush_all(cx);
        if self.has_unsaved_changes() {
            self.status_message = "保存未完成，未移动章节。请先处理保存错误。".to_owned();
            cx.notify();
            return;
        }
        self.commit_trash_chapter(&id, window, cx);
    }

    /// Refuses close while composition or persistence still needs attention.
    /// / 输入提交或保存未完成时保留窗口。
    pub fn prepare_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(adapter) = self.active_adapter_mut()
            && adapter.editor.read(cx).is_composing()
        {
            adapter.set_pending_origin(EditOrigin::ImeCommit);
            let editor = adapter.editor.clone();
            editor.update(cx, |editor, cx| editor.unmark_text(window, cx));
            self.status_message = "输入已提交，请待保存完成后再次关闭。".to_owned();
            cx.notify();
            return false;
        }
        // Closing the window is the last chance to record where the author
        // stopped.
        // / 关窗是记录作者停笔位置的最后时机。
        self.save_session_state(cx);
        self.flush_all(cx);
        // A failed introduction flush keeps its dirty snapshot and must hold
        // the window open like a failed chapter save. / 介绍冲刷失败时脏基线
        // 仍在，与章节保存失败一样阻止关窗。
        if self.has_unsaved_changes() || self.lore_intro_dirty(cx) {
            self.status_message = "保存失败，已保留窗口与正文。请检查项目目录。".to_owned();
            cx.notify();
            false
        } else {
            self.checkpoint_all_history("close", cx);
            true
        }
    }

    /// Manual save (Ctrl+S / toolbar): immediate flush. In the lore workspace
    /// the introduction is saved first. / 手动保存：立即 flush；设定工作区
    /// 先保存介绍。
    pub fn manual_save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let intro_was_dirty = self.workspace == WorkspaceKind::Lore && self.lore_intro_dirty(cx);
        if intro_was_dirty {
            self.flush_lore_intro(cx);
        }
        // Only a pending or failed save makes this Ctrl+S own the status line:
        // success then shows the same “已保存 / Saved” as retry_save and
        // replaces the stale save-related message, while unrelated notices
        // (export paths, backup results) survive a no-op save.
        // / 只有存在待存或失败内容时，本次 Ctrl+S 才接管状态栏：成功后与
        // retry_save 一致显示「已保存」并替换过期的保存相关消息；与保存无关的
        // 提示（导出路径、备份结果）在无操作保存时保留。
        let had_save_attention = self
            .active_adapter()
            .is_some_and(|adapter| adapter.is_dirty() || adapter.failure.is_some());
        self.flush_active(cx);
        let saved = self
            .active_adapter()
            .is_some_and(|adapter| !adapter.is_dirty() && adapter.failure.is_none());
        if !intro_was_dirty && saved && (had_save_attention || self.status_message.is_empty()) {
            self.status_message = "已保存 / Saved".to_owned();
        }
    }

    /// Retries every retryable save with the same expected revision. Conflicts
    /// and desyncs stay blocked; the message says which state remains.
    /// / 以同一期望版本重试可重试的保存；冲突与失配保持阻断并明确提示。
    pub fn retry_save(&mut self, cx: &mut Context<Self>) {
        self.flush_all(cx);
        let blocked = self.lore_intro_dirty(cx)
            || self
                .adapters
                .values()
                .any(|adapter| adapter.is_dirty() || adapter.failure.is_some());
        if blocked {
            self.status_message =
                "重试保存未完成，请检查项目目录或磁盘后再试 / Retry incomplete; check the \
                 project folder or disk"
                    .to_owned();
        } else {
            self.status_message = "已保存 / Saved".to_owned();
        }
        cx.notify();
    }

    /// Toggles the chapter sidebar (collapsed state kept in-session).
    /// / 收起/展开章节栏（会话内记忆）。
    pub fn toggle_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    /// Toggles immersive mode (§3.1): chrome hides, the editor and status bar
    /// stay; autosave, adapters and the pending lifecycle are untouched.
    /// / 切换沉浸模式（§3.1）：隐藏外围，正文与状态栏保留；自动保存、适配器与
    /// 待定生命周期不受影响。
    pub fn toggle_immersive(&mut self, cx: &mut Context<Self>) {
        self.immersive = !self.immersive;
        cx.notify();
    }

    /// Sets a transient status message (e.g. export result).
    /// / 设置状态栏临时消息。
    pub fn set_status_message(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.status_message = message.into();
        cx.notify();
    }

    /// Total non-whitespace character count of the active document.
    /// / 当前文档的非空白字符数。
    pub fn active_word_count(&self) -> usize {
        self.active_adapter()
            .map(|adapter| word_count(adapter.text()))
            .unwrap_or(0)
    }
}

impl Workbench {
    /// Renders the editor pane: the active chapter's prose editor centered at
    /// the recommended body width (plan §3.1: 680–820 dp).
    /// 渲染正文栏：居中、按建议正文宽度展示（计划 §3.1：680–820 dp）。
    fn render_editor_area(&self, _window: &Window, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(adapter) = self.active_adapter() else {
            return div()
                .flex_1()
                .h_full()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_4()
                .child(div().text_size(px(26.)).child("让故事从这里开始"))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.muted_foreground)
                        .child("新建一个章节，写下第一句话。"),
                )
                .child(
                    Button::new("empty-new-chapter")
                        .primary()
                        .icon(IconName::Plus)
                        .label("新建章节")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.create_chapter_inline(window, cx)
                        })),
                )
                .into_any_element();
        };
        let title = adapter.title.clone();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .v_flex()
            .overflow_hidden()
            .bg(theme.background)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_5()
                    .h(px(48.))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child("正文")
                            .child("/")
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                Button::new("toggle-annotations")
                                    .ghost()
                                    .small()
                                    .icon(IconName::MessageSquare)
                                    .label("批注")
                                    .tooltip(
                                        "批注、历史与上下文抽屉 / Annotations, history and the context drawer",
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_drawer(crate::workspace::DrawerTab::Annotations, cx);
                                    })),
                            )
                            .child(
                                Button::new("find-replace")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Search)
                                    .label("查找与替换")
                                    .tooltip("查找 Ctrl+F · 替换 Ctrl+H")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(adapter) = this.active_adapter() {
                                            adapter.editor.update(cx, |editor, cx| {
                                                editor.focus(window, cx);
                                                editor.open_search(true, cx);
                                            });
                                        }
                                    })),
                            ),
                    ),
            )
            .child(
                div().flex_1().min_h_0().flex().justify_center().child(
                    div()
                        .v_flex()
                        .w_full()
                        .max_w(px(self.typography.content_width))
                        .h_full()
                        .px_5()
                        .pt_5()
                        .pb_4()
                        .child(
                            div()
                                .flex_none()
                                .pb_4()
                                .text_size(px(26.))
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(title),
                        )
                        .child(
                            adapter
                                .editor_element()
                                .flex_1()
                                .min_h_0()
                                .font(gpui_kit::Font {
                                    family: if cfg!(target_os = "windows") {
                                        "SimSun".into()
                                    } else {
                                        "Songti SC".into()
                                    },
                                    // Plan §3.2: the prose uses a Chinese serif
                                    // fallback chain. When the primary family (or a
                                    // glyph) is missing, the list falls through
                                    // before the framework's generic stack, so the
                                    // body never renders blank.
                                    // / 计划 §3.2：正文使用中文衬线回退序列。主族名（或
                                    // 字形）缺失时依序回退，最终由框架通用回退栈兜底，
                                    // 正文不会空白。
                                    fallbacks: Some(gpui_kit::FontFallbacks::from_fonts(vec![
                                        "Songti SC".to_owned(),
                                        "SimSun".to_owned(),
                                        "Noto Serif CJK SC".to_owned(),
                                        "Source Han Serif SC".to_owned(),
                                    ])),
                                    ..Default::default()
                                })
                                .text_size(px(self.typography.font_size))
                                .line_height(relative(self.typography.line_height)),
                        )
                        // Unified motion: shared duration + bezier easing.
                        // / 统一动效：共享时长与贝塞尔缓动。
                        .with_animation(
                            gpui_kit::SharedString::from(format!(
                                "chapter-enter-{}",
                                adapter.chapter_id
                            )),
                            crate::motion::motion(),
                            |el, delta| el.opacity(delta),
                        ),
                ),
            )
            .into_any_element()
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Once per session: surface crash-recovery snapshots newer than the
        // stored text, deferred so the dialog opens after this render.
        // / 每会话一次：呈现比已存正文更新的崩溃恢复快照；延迟到本次渲染之后
        // 再开对话框。
        if !self.recovery_checked {
            self.recovery_checked = true;
            cx.defer_in(window, |this, window, cx| {
                this.check_recovery_snapshots(window, cx)
            });
        }
        // First, the one `&mut self` render step: later renders borrow `self`
        // immutably, and edition-2024 `impl Trait` captures keep those borrows
        // alive in the element variables.
        // / 先做唯一的 &mut self 渲染步骤：后续渲染不可变借用 self，且 edition
        // 2024 的 impl Trait 生命周期捕获会把借用保留在元素变量里。
        // The settings strip follows the drawer's rule: immersive hides it —
        // its only toggle sits in the hidden activity bar — and exiting
        // immersive restores it unchanged.
        // / 设置条与抽屉同规则：沉浸时隐藏（其唯一开关在被隐藏的活动栏内），
        // 退出沉浸后原样恢复。
        let settings_panel = if self.settings_open && !self.immersive {
            Some(self.render_settings_panel(window, cx))
        } else {
            None
        };
        // The top bar is the one &mut-self render step (same reason as the
        // settings panel below): later renders borrow self immutably and
        // edition-2024 impl Trait captures keep those borrows alive.
        // / 顶栏是唯一的 &mut self 渲染步骤（原因同下方设置面板）：后续渲染
        // 不可变借用 self，edition 2024 的 impl Trait 捕获会把借用保留在元素
        // 变量里。
        let top_bar = self.render_top_bar(window, cx);
        // The drawer is a second &mut-self render step (it owns the composer
        // entity); build it before the immutable editor/status renders.
        // / 抽屉是第二个 &mut self 渲染步骤（持有批注输入实体）；在不可变
        // 正文/状态渲染前构建。
        let drawer = if self.drawer_open && !self.immersive {
            Some(self.render_context_drawer(window, cx))
        } else {
            None
        };
        let theme = cx.theme().clone();
        // Immersive hides the rail and the sidebar panel entirely; a second
        // render pass after Esc restores both unchanged.
        // / 沉浸时整体隐藏导航栏与侧栏面板；Esc 后二次渲染原样恢复。
        let immersive = self.immersive;
        let activity_bar = if !immersive {
            self.render_activity_bar(cx)
        } else {
            div().into_any_element()
        };
        let panel = if immersive {
            div().into_any_element()
        } else {
            match self.workspace {
                WorkspaceKind::Writing => self.render_chapter_sidebar(window, cx),
                WorkspaceKind::Lore => self.render_lore_sidebar(window, cx),
                WorkspaceKind::Materials => self.render_materials_sidebar(window, cx),
                WorkspaceKind::Relations => self.render_relations_sidebar(cx),
                WorkspaceKind::Timeline => self.render_timeline_sidebar(cx),
            }
        };
        let editor = match self.workspace {
            WorkspaceKind::Lore => self.render_lore_detail(window, cx),
            WorkspaceKind::Materials => self.render_materials_detail(window, cx),
            WorkspaceKind::Relations => self.render_relations_detail(window, cx),
            WorkspaceKind::Timeline => self.render_timeline_detail(window, cx),
            _ => self.render_editor_area(window, &*cx),
        };
        let status_bar = self.render_status_bar(window, &*cx);
        let sidebar_open = self.sidebar_open;
        // Narrow windows drop the chapter column before squeezing the editor:
        // the drawer is the active context surface, and 240+320 dp would leave
        // the prose unusable at the 720 dp minimum. / 窄窗口先让章节栏让位，
        // 避免 240+320dp 把正文挤到不可用。
        let show_sidebar = sidebar_open
            && !immersive
            && !(drawer.is_some() && window.bounds().size.width < px(1000.));
        let chapter_panel = div().flex_none().size_full().child(panel).with_animation(
            "sidebar-enter",
            crate::motion::motion(),
            |el, delta| el.opacity(delta).pl(px((1. - delta) * 8.)),
        );

        // Row layout: activity rail, chapter panel (200–260 dp), editor and
        // optional context drawer (280–360 dp). / 行布局：活动栏、章节栏
        // （200–260dp）、正文与可选上下文抽屉（280–360dp）。
        let body = div().flex_1().min_h_0().flex().child(activity_bar).child(
            match (show_sidebar, drawer) {
                (true, Some(drawer)) => div().flex_1().min_w_0().min_h_0().child(
                    h_resizable("lorea-workbench-split-three")
                        .with_state(&self.drawer_layout_state)
                        .child(
                            resizable_panel()
                                .size(px(240.))
                                .size_range(px(200.)..px(260.))
                                .flex_none()
                                .child(chapter_panel),
                        )
                        .child(resizable_panel().child(editor))
                        .child(
                            resizable_panel()
                                .size(px(320.))
                                .size_range(px(280.)..px(360.))
                                .flex_none()
                                .child(div().size_full().child(drawer).with_animation(
                                    "drawer-enter",
                                    crate::motion::motion(),
                                    |el, delta| el.opacity(delta),
                                )),
                        ),
                ),
                (false, Some(drawer)) => div().flex_1().min_w_0().min_h_0().child(
                    h_resizable("lorea-workbench-split-drawer")
                        .with_state(&self.drawer_layout_state)
                        .child(resizable_panel().child(editor))
                        .child(
                            resizable_panel()
                                .size(px(320.))
                                .size_range(px(280.)..px(360.))
                                .flex_none()
                                .child(div().size_full().child(drawer).with_animation(
                                    "drawer-enter",
                                    crate::motion::motion(),
                                    |el, delta| el.opacity(delta),
                                )),
                        ),
                ),
                (true, None) => div().flex_1().min_w_0().min_h_0().child(
                    h_resizable("lorea-workbench-split")
                        .with_state(&self.resizable_state)
                        .child(
                            resizable_panel()
                                .size(px(240.))
                                .size_range(px(200.)..px(260.))
                                .flex_none()
                                .child(chapter_panel),
                        )
                        .child(resizable_panel().child(editor)),
                ),
                (false, None) => div().flex_1().min_w_0().min_h_0().child(editor),
            },
        );

        div()
            .v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, _window, cx| {
                    // Escape leaves immersive mode without closing the
                    // project. Bubble phase: dialogs and the editor get the
                    // first chance to consume the key.
                    // / Esc 退出沉浸模式且不关闭项目；冒泡阶段处理，弹窗与
                    // 编辑器有优先消费机会。
                    if event.keystroke.key == "escape" && this.chapter_drag_target.is_some() {
                        this.chapter_drag_target = None;
                        cx.notify();
                        cx.stop_propagation();
                    }
                }),
            )
            .child(top_bar)
            .when_some(settings_panel, |view, panel| view.child(panel))
            .child(body)
            .child(status_bar)
    }
}

impl EventEmitter<()> for Workbench {}
