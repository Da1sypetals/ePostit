use super::settings::SettingsView;
use crate::config::{Config, SortMode};
use crate::keymap::*;
use crate::store::{Folder, Note, Store};
use chrono::{DateTime, Local};
use gpui_kit::base::IndexPath;
use gpui_kit::base::StyledExt;
use gpui_kit::base::input::{InputBaseState, InputModeKind, Paste};
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants};
use gpui_kit::component::input::{
    AnyInputState, Editor, EditorState, Input, InputEvent, InputState,
};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme, Icon, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;
use std::ops::Range;
use std::time::{Duration, Instant};

const EDIT_SVG: &[u8] = include_bytes!("../../assets/icons/edit.svg");
const BREADCRUMBS_SVG: &[u8] = include_bytes!("../../assets/icons/breadcrumbs.svg");
const BREADCRUMBS_LEFT_SVG: &[u8] = include_bytes!("../../assets/icons/breadcrumbs-left.svg");
const ARCHIVE_SVG: &[u8] = include_bytes!("../../assets/icons/archive.svg");
const UNARCHIVE_SVG: &[u8] = include_bytes!("../../assets/icons/unarchive.svg");
const DELETE_SVG: &[u8] = include_bytes!("../../assets/icons/delete.svg");
const CROSS_SVG: &[u8] = include_bytes!("../../assets/icons/cross.svg");
const LOCK_SVG: &[u8] = include_bytes!("../../assets/icons/lock.svg");
const SETTINGS_SVG: &[u8] = include_bytes!("../../assets/icons/settings.svg");
const PIN_SVG: &[u8] = include_bytes!("../../assets/icons/pin.svg");
const CORNER_SVG: &[u8] = include_bytes!("../../assets/icons/corner.svg");
const FOLDER_SVG: &[u8] = include_bytes!("../../assets/icons/folder.svg");
const FOLDER_OPEN_SVG: &[u8] = include_bytes!("../../assets/icons/folder-open.svg");
const FOLDER_PLUS_SVG: &[u8] = include_bytes!("../../assets/icons/folder-plus.svg");
const PLUS_SVG: &[u8] = include_bytes!("../../assets/icons/plus.svg");
const CHEVRON_RIGHT_SVG: &[u8] = include_bytes!("../../assets/icons/chevron-right.svg");
const CHEVRON_DOWN_SVG: &[u8] = include_bytes!("../../assets/icons/chevron-down.svg");
const RAIL_WIDTH: f32 = 48.;
const TOOLTIP_DELAY: Duration = Duration::from_secs(1);
const PIN_MOTION: Duration = Duration::from_millis(460);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowTarget {
    Note(String),
    Folder(String),
}

#[derive(Clone, Debug)]
struct DraggedNote {
    id: String,
    title: String,
    folder_id: Option<String>,
}

struct DragPreview {
    title: String,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        div()
            .px_3()
            .py_1p5()
            .rounded_md()
            .bg(t.list_active)
            .border_1()
            .border_color(t.sidebar_border)
            .text_sm()
            .text_color(t.foreground)
            .child(self.title.clone())
    }
}

pub struct RootView {
    list_focus: FocusHandle,
    store: Store,
    folders: Vec<Folder>,
    notes: Vec<Note>,
    /// 编辑器当前打开的笔记 id
    current: Option<String>,
    /// 侧栏当前选中且接收 Enter / Cmd+Backspace 动作的条目
    selected_row: Option<RowTarget>,
    editor: Entity<EditorState>,
    sort: Entity<SelectState<Vec<SharedString>>>,
    sort_mode: SortMode,
    collapsed: bool,
    pinned: bool,
    // 最近一次钉住或解除的时刻,Pin 按钮动效的进度由它计算
    pin_motion_start: Option<Instant>,
    // 顶层置顶条目 id(含顶层笔记与文件夹),最近的在前
    pinned_top: Vec<String>,
    // 各文件夹内已置顶笔记 id,最近的在前
    pinned_in_folder: HashMap<String, Vec<String>>,
    // 用户手动收起的文件夹 id
    collapsed_folders: HashSet<String>,
    renaming: Option<RowTarget>,
    rename_input: Option<Entity<InputState>>,
    show_archived: bool,
    hovered_row: Option<RowTarget>,
    row_bounds: Vec<(Option<RowTarget>, Bounds<Pixels>)>,
    search_input: Entity<InputState>,
    search_query: String,
    search_matches: HashSet<String>,
    search_folder_matches: HashSet<String>,
    // 空选区复制/剪切整行写入剪贴板的文本,粘贴时按文本匹配决定整行粘贴
    copied_line: Option<String>,
    settings: Option<Entity<SettingsView>>,
    dirty: bool,
    save_gen: u64,
    hide_requests: u64,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for RootView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.list_focus.clone()
    }
}

impl RootView {
    pub fn new(store: Store, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("markdown")
                .line_number(false)
                .soft_wrap(true)
                .searchable(true)
                .placeholder("Start writing…")
        });
        let sort = cx.new(|cx| {
            SelectState::new(
                SortMode::LABELS.map(SharedString::from).to_vec(),
                Some(IndexPath::default().row(sort_index(cx.global::<Config>().sort))),
                window,
                cx,
            )
        });

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));

        let subscriptions = vec![
            cx.subscribe_in(&editor, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.on_editor_change(window, cx);
                }
            }),
            cx.subscribe_in(&search_input, window, |this, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.on_search_change(cx);
                }
            }),
            cx.subscribe_in(&sort, window, |this, _, ev, _, cx| {
                if let SelectEvent::Confirm(Some(value)) = ev {
                    this.set_sort(SortMode::from_label(value.as_ref()), cx);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.on_activation_change(window, cx)
            }),
        ];

        let mut this = Self {
            list_focus: cx.focus_handle(),
            store,
            folders: Vec::new(),
            notes: Vec::new(),
            current: None,
            selected_row: None,
            editor,
            sort,
            sort_mode: cx.global::<Config>().sort,
            collapsed: cx.global::<Config>().sidebar_collapsed,
            pinned: false,
            pin_motion_start: None,
            pinned_top: Vec::new(),
            pinned_in_folder: HashMap::new(),
            collapsed_folders: HashSet::new(),
            renaming: None,
            rename_input: None,
            show_archived: false,
            hovered_row: None,
            row_bounds: Vec::new(),
            search_input,
            search_query: String::new(),
            search_matches: HashSet::new(),
            search_folder_matches: HashSet::new(),
            copied_line: None,
            settings: None,
            dirty: false,
            save_gen: 0,
            hide_requests: 0,
            _subscriptions: subscriptions,
        };
        let (folders, notes) = this.store.scan();
        this.folders = folders;
        this.notes = notes;
        this.restore_sidebar_state(cx);
        this.sort_all();
        let first = this.first_active_note_id();
        match first {
            Some(id) => this.open_note(&id, window, cx),
            None => this.create_note(window, cx),
        }
        let editor = this.editor.clone();
        window.defer(cx, move |window, cx| {
            let focus = editor.read(cx).focus_handle(cx).clone();
            focus.focus(window, cx);
        });
        this
    }

    /// 恢复置顶顺序与折叠状态,清理已删除、已归档或已移走的条目 id
    fn restore_sidebar_state(&mut self, cx: &mut Context<Self>) {
        let cfg = cx.global::<Config>().clone();
        let valid_top = |id: &str| {
            self.folders.iter().any(|f| f.id == id)
                || self
                    .notes
                    .iter()
                    .any(|n| n.id == id && n.folder_id.is_none() && !n.archived)
        };
        let pinned_top: Vec<String> = cfg
            .pinned_top
            .iter()
            .filter(|id| valid_top(id))
            .cloned()
            .collect();
        let mut pinned_in_folder: HashMap<String, Vec<String>> = HashMap::new();
        for (folder_id, ids) in &cfg.pinned_in_folder {
            if !self.folders.iter().any(|f| &f.id == folder_id) {
                continue;
            }
            let filtered: Vec<String> = ids
                .iter()
                .filter(|id| {
                    self.notes.iter().any(|n| {
                        &n.id == *id
                            && n.folder_id.as_deref() == Some(folder_id.as_str())
                            && !n.archived
                    })
                })
                .cloned()
                .collect();
            if !filtered.is_empty() {
                pinned_in_folder.insert(folder_id.clone(), filtered);
            }
        }
        let collapsed_folders: HashSet<String> = cfg
            .collapsed_folders
            .iter()
            .filter(|id| self.folders.iter().any(|f| &f.id == *id))
            .cloned()
            .collect();
        let changed = pinned_top != cfg.pinned_top
            || pinned_in_folder != cfg.pinned_in_folder
            || {
                let saved: HashSet<String> = cfg.collapsed_folders.iter().cloned().collect();
                collapsed_folders != saved
            };
        self.pinned_top = pinned_top;
        self.pinned_in_folder = pinned_in_folder;
        self.collapsed_folders = collapsed_folders;
        if changed {
            self.persist_sidebar_state(cx);
        }
    }

    fn persist_sidebar_state(&self, cx: &mut Context<Self>) {
        let config = cx.global_mut::<Config>();
        config.pinned_top = self.pinned_top.clone();
        config.pinned_in_folder = self.pinned_in_folder.clone();
        let mut collapsed: Vec<String> = self.collapsed_folders.iter().cloned().collect();
        collapsed.sort();
        config.collapsed_folders = collapsed;
        config.save();
    }

    /// 窗口失焦时立即保存当前笔记,窗口正常保持显示
    fn on_activation_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() {
            self.flush_save(cx);
        }
    }

    fn note(&self, id: &str) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    /// 刷新每个文件夹的 modified 时间:取内部笔记最大值,空文件夹回退到创建时间
    fn refresh_folder_modified(&mut self) {
        for folder in &mut self.folders {
            let max_mod = self
                .notes
                .iter()
                .filter(|n| n.folder_id.as_deref() == Some(folder.id.as_str()))
                .map(|n| n.modified)
                .max();
            folder.modified = max_mod.unwrap_or(folder.created);
        }
    }

    fn compare_entries(
        mode: SortMode,
        pinned: &[String],
        a: (&str, &str, DateTime<Local>, DateTime<Local>),
        b: (&str, &str, DateTime<Local>, DateTime<Local>),
    ) -> Ordering {
        let rank = |id: &str| pinned.iter().position(|p| p == id);
        match (rank(a.0), rank(b.0)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => match mode {
                SortMode::LastEdited => b.3.cmp(&a.3),
                SortMode::Created => b.2.cmp(&a.2),
                SortMode::Title => a.1.cmp(b.1),
            },
        }
    }

    /// 重算文件夹 modified 并按当前规则排序全部文件夹与笔记
    fn sort_all(&mut self) {
        self.refresh_folder_modified();
        let mode = self.sort_mode;
        let pinned_top = self.pinned_top.clone();
        self.folders.sort_by(|a, b| {
            Self::compare_entries(
                mode,
                &pinned_top,
                (&a.id, &a.title, a.created, a.modified),
                (&b.id, &b.title, b.created, b.modified),
            )
        });
        let pinned_in_folder = self.pinned_in_folder.clone();
        self.notes.sort_by(|a, b| match (&a.folder_id, &b.folder_id) {
            (None, None) => Self::compare_entries(
                mode,
                &pinned_top,
                (&a.id, &a.title, a.created, a.modified),
                (&b.id, &b.title, b.created, b.modified),
            ),
            (Some(fa), Some(fb)) if fa == fb => {
                let pins = pinned_in_folder.get(fa).map(Vec::as_slice).unwrap_or(&[]);
                Self::compare_entries(
                    mode,
                    pins,
                    (&a.id, &a.title, a.created, a.modified),
                    (&b.id, &b.title, b.created, b.modified),
                )
            }
            _ => match mode {
                SortMode::LastEdited => b.modified.cmp(&a.modified),
                SortMode::Created => b.created.cmp(&a.created),
                SortMode::Title => a.title.cmp(&b.title),
            },
        });
    }

    /// 返回按顶层规则混排后的未归档顶层笔记与文件夹
    fn sorted_top_items(&self) -> Vec<RowTarget> {
        let mut items: Vec<(RowTarget, &str, &str, DateTime<Local>, DateTime<Local>)> = Vec::new();
        for f in &self.folders {
            items.push((
                RowTarget::Folder(f.id.clone()),
                f.id.as_str(),
                f.title.as_str(),
                f.created,
                f.modified,
            ));
        }
        for n in self
            .notes
            .iter()
            .filter(|n| n.folder_id.is_none() && !n.archived)
        {
            items.push((
                RowTarget::Note(n.id.clone()),
                n.id.as_str(),
                n.title.as_str(),
                n.created,
                n.modified,
            ));
        }
        let mode = self.sort_mode;
        let pinned = &self.pinned_top;
        items.sort_by(|a, b| {
            Self::compare_entries(
                mode,
                pinned,
                (a.1, a.2, a.3, a.4),
                (b.1, b.2, b.3, b.4),
            )
        });
        items.into_iter().map(|i| i.0).collect()
    }

    /// 返回指定文件夹内按置顶优先 + 全局 SortMode 排序后的笔记
    fn sorted_folder_notes(&self, folder_id: &str) -> Vec<&Note> {
        let mut items: Vec<&Note> = self
            .notes
            .iter()
            .filter(|n| n.folder_id.as_deref() == Some(folder_id) && !n.archived)
            .collect();
        let mode = self.sort_mode;
        let pins = self
            .pinned_in_folder
            .get(folder_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        items.sort_by(|a, b| {
            Self::compare_entries(
                mode,
                pins,
                (&a.id, &a.title, a.created, a.modified),
                (&b.id, &b.title, b.created, b.modified),
            )
        });
        items
    }

    fn first_active_note_id(&self) -> Option<String> {
        for item in self.sorted_top_items() {
            match item {
                RowTarget::Note(id) => return Some(id),
                RowTarget::Folder(fid) => {
                    if let Some(n) = self.sorted_folder_notes(&fid).first() {
                        return Some(n.id.clone());
                    }
                }
            }
        }
        self.notes
            .iter()
            .find(|n| !n.archived)
            .map(|n| n.id.clone())
    }

    fn is_note_pinned(&self, note: &Note) -> bool {
        match &note.folder_id {
            None => self.pinned_top.iter().any(|p| p == &note.id),
            Some(fid) => self
                .pinned_in_folder
                .get(fid)
                .is_some_and(|list| list.iter().any(|p| p == &note.id)),
        }
    }

    fn is_folder_pinned(&self, folder_id: &str) -> bool {
        self.pinned_top.iter().any(|p| p == folder_id)
    }

    /// 切换笔记:先保存当前,再载入目标正文;设置面板随之退出,
    /// 点的就是当前笔记时同样退出面板回到编辑器
    fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() {
            self.focus_editor(window, cx);
        }
        self.selected_row = Some(RowTarget::Note(id.to_string()));
        if self.current.as_deref() == Some(id) {
            cx.notify();
            return;
        }
        self.flush_save(cx);
        let note = self.note(id).expect("open note");
        let body = self.store.body(note);
        self.editor
            .update(cx, |s, cx| s.set_value(body, window, cx));
        self.current = Some(id.to_string());
        self.dirty = false;
        cx.notify();
    }

    /// 在顶层新建一条笔记
    pub fn create_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() {
            self.focus_editor(window, cx);
        }
        self.flush_save(cx);
        let note = self.store.create();
        let id = note.id.clone();
        self.notes.push(note);
        self.sort_all();
        self.editor.update(cx, |s, cx| s.set_value("", window, cx));
        self.current = Some(id.clone());
        self.selected_row = Some(RowTarget::Note(id));
        self.dirty = false;
        self.focus_editor(window, cx);
        cx.notify();
    }

    /// 在指定文件夹内新建一条笔记并展开该文件夹
    pub fn create_note_in_folder(
        &mut self,
        folder_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.take().is_some() {
            self.focus_editor(window, cx);
        }
        self.flush_save(cx);
        let folder = self.folder(folder_id).expect("folder for new note").clone();
        let note = self.store.create_in_folder(&folder);
        let id = note.id.clone();
        self.notes.push(note);
        if self.collapsed_folders.remove(folder_id) {
            self.persist_sidebar_state(cx);
        }
        self.sort_all();
        self.refresh_search_matches();
        self.editor.update(cx, |s, cx| s.set_value("", window, cx));
        self.current = Some(id.clone());
        self.selected_row = Some(RowTarget::Note(id));
        self.dirty = false;
        self.focus_editor(window, cx);
        cx.notify();
    }

    /// 新建一个文件夹并进入改名状态
    pub fn create_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.store.create_folder("New Folder");
        let id = folder.id.clone();
        self.folders.push(folder);
        self.sort_all();
        self.refresh_search_matches();
        self.selected_row = Some(RowTarget::Folder(id.clone()));
        self.begin_rename_target(RowTarget::Folder(id), window, cx);
    }

    /// 把当前正文写回文件并刷新排序
    pub fn flush_save(&mut self, cx: &mut App) {
        if !self.dirty {
            return;
        }
        let Some(id) = self.current.clone() else {
            return;
        };
        let body = self.editor.read(cx).value().to_string();
        let store = &self.store;
        let note = self
            .notes
            .iter_mut()
            .find(|n| n.id == id)
            .expect("save note");
        store.save(note, &body);
        self.dirty = false;
        self.sort_all();
        self.refresh_search_matches();
    }

    /// 搜索词变化时重算匹配集合:标题或正文命中的笔记,以及名称命中的文件夹
    fn on_search_change(&mut self, cx: &mut Context<Self>) {
        self.search_query = self.search_input.read(cx).value().to_string();
        self.refresh_search_matches();
        cx.notify();
    }

    fn refresh_search_matches(&mut self) {
        self.search_matches.clear();
        self.search_folder_matches.clear();
        if self.search_query.is_empty() {
            return;
        }
        let query = self.search_query.to_lowercase();
        for note in &self.notes {
            if note.title.to_lowercase().contains(&query)
                || self.store.body(note).to_lowercase().contains(&query)
            {
                self.search_matches.insert(note.id.clone());
            }
        }
        for folder in &self.folders {
            if folder.title.to_lowercase().contains(&query) {
                self.search_folder_matches.insert(folder.id.clone());
            }
        }
    }

    fn note_matches(&self, id: &str) -> bool {
        self.search_query.is_empty() || self.search_matches.contains(id)
    }

    fn folder_matches(&self, id: &str) -> bool {
        self.search_folder_matches.contains(id)
    }

    /// set_value 静默写入不发 Change 事件,查询状态需手动同步
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.search_query.clear();
        self.refresh_search_matches();
        cx.notify();
    }

    fn is_search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    }

    fn is_searching(&self, window: &Window, cx: &App) -> bool {
        !self.collapsed && (!self.search_query.is_empty() || self.is_search_focused(window, cx))
    }

    /// 退出左侧搜索:清空关键词并在焦点位于搜索框时把焦点移回当前面板
    fn exit_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_focused = self.is_search_focused(window, cx);
        self.clear_search(window, cx);
        if was_focused {
            self.focus_active(window, cx);
        }
    }

    fn on_editor_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dirty = true;
        self.save_gen += 1;
        let generation = self.save_gen;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            this.update_in(cx, |this, _, cx| {
                if this.save_gen == generation && this.dirty {
                    this.flush_save(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn set_sort(&mut self, mode: SortMode, cx: &mut Context<Self>) {
        self.sort_mode = mode;
        cx.global_mut::<Config>().sort = mode;
        cx.global::<Config>().save();
        self.sort_all();
        cx.notify();
    }

    fn hide(&mut self, cx: &mut Context<Self>) {
        self.renaming = None;
        self.rename_input = None;
        self.flush_save(cx);
        self.hide_requests += 1;
        crate::request_hide(cx);
    }

    /// 钉住后窗口置于浮动层,解除时恢复普通层级;
    /// 每次切换都从头播放 Pin 按钮的动效
    fn toggle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        self.pin_motion_start = Some(cx.background_executor().now());
        crate::set_window_floating(window, self.pinned);
        cx.notify();
    }

    /// 笔记置顶:顶层笔记在顶层置顶,文件夹内笔记在该文件夹内部置顶
    fn toggle_note_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(folder_id) = self.note(id).map(|n| n.folder_id.clone()) else {
            return;
        };
        match folder_id {
            None => {
                if let Some(pos) = self.pinned_top.iter().position(|p| p == id) {
                    self.pinned_top.remove(pos);
                } else {
                    self.pinned_top.insert(0, id.to_string());
                }
            }
            Some(fid) => {
                let list = self.pinned_in_folder.entry(fid.clone()).or_default();
                if let Some(pos) = list.iter().position(|p| p == id) {
                    list.remove(pos);
                } else {
                    list.insert(0, id.to_string());
                }
                if list.is_empty() {
                    self.pinned_in_folder.remove(&fid);
                }
            }
        }
        self.sort_all();
        self.persist_sidebar_state(cx);
        cx.notify();
    }

    /// 文件夹整体置顶或解除置顶
    fn toggle_folder_pin(&mut self, folder_id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self.pinned_top.iter().position(|p| p == folder_id) {
            self.pinned_top.remove(pos);
        } else {
            self.pinned_top.insert(0, folder_id.to_string());
        }
        self.sort_all();
        self.persist_sidebar_state(cx);
        cx.notify();
    }

    fn toggle_folder_collapsed(&mut self, folder_id: &str, cx: &mut Context<Self>) {
        if !self.collapsed_folders.remove(folder_id) {
            self.collapsed_folders.insert(folder_id.to_string());
        }
        self.persist_sidebar_state(cx);
        cx.notify();
    }

    /// 移动笔记到指定文件夹或顶层(None);已置顶笔记延续置顶到目标层级头部
    fn move_note_to_folder(
        &mut self,
        note_id: &str,
        target_folder_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some((old_folder, archived)) = self
            .note(note_id)
            .map(|n| (n.folder_id.clone(), n.archived))
        else {
            return;
        };
        if archived || old_folder.as_deref() == target_folder_id {
            return;
        }
        if self.current.as_deref() == Some(note_id) && self.dirty {
            self.flush_save(cx);
        }
        let target_folder = target_folder_id.map(|fid| self.folder(fid).expect("target folder").clone());

        let was_pinned = match &old_folder {
            None => {
                if let Some(pos) = self.pinned_top.iter().position(|p| p == note_id) {
                    self.pinned_top.remove(pos);
                    true
                } else {
                    false
                }
            }
            Some(fid) => {
                let removed = if let Some(list) = self.pinned_in_folder.get_mut(fid) {
                    if let Some(pos) = list.iter().position(|p| p == note_id) {
                        list.remove(pos);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if self.pinned_in_folder.get(fid).is_some_and(Vec::is_empty) {
                    self.pinned_in_folder.remove(fid);
                }
                removed
            }
        };

        let store = &self.store;
        let note = self
            .notes
            .iter_mut()
            .find(|n| n.id == note_id)
            .expect("note to move");
        store.move_note(note, target_folder.as_ref());

        if was_pinned {
            match target_folder_id {
                None => self.pinned_top.insert(0, note_id.to_string()),
                Some(fid) => {
                    self.pinned_in_folder
                        .entry(fid.to_string())
                        .or_default()
                        .insert(0, note_id.to_string());
                }
            }
        }

        self.sort_all();
        self.refresh_search_matches();
        self.persist_sidebar_state(cx);
        cx.notify();
    }

    /// Pin 按钮动效的进度,取值 0..=1,1 表示静止
    fn pin_progress(&self, cx: &App) -> f32 {
        if cx.reduce_motion() {
            return 1.;
        }
        let Some(start) = self.pin_motion_start else {
            return 1.;
        };
        let elapsed = cx.background_executor().now() - start;
        (elapsed.as_secs_f32() / PIN_MOTION.as_secs_f32()).min(1.)
    }

    /// 设置面板替换编辑器区域;已打开时保持现状。
    /// 编辑器卸载后它的 FocusHandle 不再接收按键,焦点移到
    /// 根元素始终持有的 list_focus,Escape 才能到达动作层
    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_none() {
            self.settings = Some(cx.new(|cx| SettingsView::new(window, cx)));
        }
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.editor.read(cx).focus_handle(cx).clone();
        focus.focus(window, cx);
    }

    /// 唤起时聚焦当前面板:设置打开时编辑器不在树上,
    /// 聚焦它的 FocusHandle 会让按键无处派发
    pub fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.list_focus.focus(window, cx);
        } else {
            self.focus_editor(window, cx);
        }
    }

    fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .selected_row
            .clone()
            .or_else(|| self.current.clone().map(RowTarget::Note));
        let Some(target) = target else {
            return;
        };
        // 文件夹只通过右键菜单改名
        if matches!(target, RowTarget::Folder(_)) {
            return;
        }
        self.begin_rename_target(target, window, cx);
    }

    fn begin_rename_target(
        &mut self,
        target: RowTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 改名输入框仍在 NoteList 上下文里,提交时的 Enter 会再次命中
        // enter -> RenameNote 绑定,已在改名中时忽略
        if self.renaming.is_some() {
            return;
        }
        let title = match &target {
            RowTarget::Note(id) => {
                let Some(note) = self.note(id) else {
                    return;
                };
                if note.archived {
                    return;
                }
                note.title.clone()
            }
            RowTarget::Folder(id) => {
                let Some(folder) = self.folder(id) else {
                    return;
                };
                folder.title.clone()
            }
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        input.update(cx, |s, cx| s.select_all(window, cx));
        let focus = input.read(cx).focus_handle(cx).clone();
        let target_check = target.clone();
        let view = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let still_active = view
                .upgrade()
                .is_some_and(|v| v.read(cx).renaming.as_ref() == Some(&target_check));
            if still_active {
                focus.focus(window, cx);
            }
        });
        let input_entity = input.clone();
        cx.subscribe_in(&input, window, move |this, _, ev, window, cx| {
            let still_same = this
                .rename_input
                .as_ref()
                .is_some_and(|cur| cur.entity_id() == input_entity.entity_id());
            if still_same && matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_rename(window, cx);
            }
        })
        .detach();
        self.renaming = Some(target);
        self.rename_input = Some(input);
        cx.notify();
    }

    /// 退出改名状态,标题保持不变
    fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_none() {
            return;
        }
        self.renaming = None;
        self.rename_input = None;
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.renaming.take() else {
            return;
        };
        let title = self
            .rename_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if !title.is_empty() {
            let store = &self.store;
            match target {
                RowTarget::Note(id) => {
                    let note = self
                        .notes
                        .iter_mut()
                        .find(|n| n.id == id)
                        .expect("commit note rename");
                    store.rename(note, &title);
                }
                RowTarget::Folder(id) => {
                    let folder = self
                        .folders
                        .iter_mut()
                        .find(|f| f.id == id)
                        .expect("commit folder rename");
                    store.rename_folder(folder, &title);
                }
            }
        }
        self.rename_input = None;
        self.sort_all();
        self.refresh_search_matches();
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    /// 归档切换只改写 front matter;文件夹内笔记归档时同步移到顶层并取消置顶
    fn toggle_archive(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(old_folder) = self.note(id).map(|n| n.folder_id.clone()) else {
            return;
        };
        if self.current.as_deref() == Some(id) && self.dirty {
            self.flush_save(cx);
        }
        let store = &self.store;
        let note = self
            .notes
            .iter_mut()
            .find(|n| n.id == id)
            .expect("archive note");
        let archived = !note.archived;
        store.set_archived(note, archived);
        if archived {
            self.pinned_top.retain(|p| p != id);
            if let Some(fid) = old_folder {
                if let Some(list) = self.pinned_in_folder.get_mut(&fid) {
                    list.retain(|p| p != id);
                    if list.is_empty() {
                        self.pinned_in_folder.remove(&fid);
                    }
                }
            }
            self.persist_sidebar_state(cx);
        }
        self.sort_all();
        self.refresh_search_matches();
        cx.notify();
    }

    fn request_delete_target(
        &mut self,
        target: RowTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            RowTarget::Note(id) => self.request_delete(&id, window, cx),
            RowTarget::Folder(id) => self.request_delete_folder(&id, window, cx),
        }
    }

    /// 删除文件夹先弹确认框;非空文件夹额外提供释放笔记到顶层或全部移入回收站两个选项
    fn request_delete_folder(
        &mut self,
        folder_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = self.folder(folder_id).expect("delete folder");
        let count = self
            .notes
            .iter()
            .filter(|n| n.folder_id.as_deref() == Some(folder_id))
            .count();
        let title = folder.title.clone();
        let fid = folder_id.to_string();
        let view = cx.entity();
        if count == 0 {
            window.open_alert_dialog(cx, move |alert, _, _| {
                let view = view.clone();
                let fid = fid.clone();
                alert
                    .title("Delete folder?")
                    .description(format!("\"{title}\" will be moved to trash."))
                    .show_cancel(true)
                    .ok_text("Delete")
                    .ok_variant(ButtonVariant::Danger)
                    .on_ok(move |_, window, cx| {
                        view.update(cx, |this, cx| this.delete_folder(&fid, false, window, cx));
                        true
                    })
            });
            return;
        }
        window.open_dialog(cx, move |dialog, _, _| {
            let view_cancel = view.clone();
            let view_keep = view.clone();
            let view_all = view.clone();
            let fid_keep = fid.clone();
            let fid_all = fid.clone();
            let note_word = if count == 1 { "note" } else { "notes" };
            dialog
                .title("Delete folder?")
                .child(div().text_sm().child(format!(
                    "\"{title}\" contains {count} {note_word}. Choose what to do with them."
                )))
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("cancel-delete-folder")
                                .label("Cancel")
                                .on_click(move |_, window, cx| {
                                    let _ = &view_cancel;
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("dissolve-folder")
                                .label("Move notes to top level")
                                .on_click(move |_, window, cx| {
                                    view_keep.update(cx, |this, cx| {
                                        this.delete_folder(&fid_keep, false, window, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("delete-folder-all")
                                .label("Delete all")
                                .danger()
                                .on_click(move |_, window, cx| {
                                    view_all.update(cx, |this, cx| {
                                        this.delete_folder(&fid_all, true, window, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    fn delete_folder(
        &mut self,
        folder_id: &str,
        delete_notes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(folder) = self.folder(folder_id).cloned() else {
            return;
        };
        let member_ids: Vec<String> = self
            .notes
            .iter()
            .filter(|n| n.folder_id.as_deref() == Some(folder_id))
            .map(|n| n.id.clone())
            .collect();
        let current_in_folder = self
            .current
            .as_deref()
            .is_some_and(|cid| member_ids.iter().any(|mid| mid == cid));
        if current_in_folder {
            if delete_notes {
                self.dirty = false;
            } else {
                self.flush_save(cx);
            }
        }
        let folder_pins = self.pinned_in_folder.remove(folder_id).unwrap_or_default();
        if delete_notes {
            for id in &member_ids {
                if let Some(note) = self.note(id) {
                    self.store.trash(note);
                }
            }
            self.notes
                .retain(|n| n.folder_id.as_deref() != Some(folder_id));
        } else {
            for id in &member_ids {
                let store = &self.store;
                let note = self
                    .notes
                    .iter_mut()
                    .find(|n| &n.id == id)
                    .expect("release note");
                store.move_note(note, None);
            }
            // 原文件夹内已置顶的笔记按原有顺序移入顶层置顶头部
            for id in folder_pins.into_iter().rev() {
                if member_ids.iter().any(|mid| mid == &id) {
                    self.pinned_top.insert(0, id);
                }
            }
        }
        self.store.trash_folder_shell(&folder);
        self.folders.retain(|f| f.id != folder_id);
        self.pinned_top.retain(|p| p != folder_id);
        self.collapsed_folders.remove(folder_id);
        if matches!(&self.renaming, Some(RowTarget::Folder(id)) if id == folder_id)
            || (delete_notes
                && matches!(&self.renaming, Some(RowTarget::Note(id)) if member_ids.contains(id)))
        {
            self.renaming = None;
            self.rename_input = None;
        }
        if matches!(&self.selected_row, Some(RowTarget::Folder(id)) if id == folder_id)
            || (delete_notes
                && matches!(&self.selected_row, Some(RowTarget::Note(id)) if member_ids.contains(id)))
        {
            self.selected_row = None;
        }
        self.sort_all();
        self.refresh_search_matches();
        self.persist_sidebar_state(cx);
        if delete_notes && current_in_folder {
            self.current = None;
            match self.first_active_note_id() {
                Some(id) => self.open_note(&id, window, cx),
                None => self.create_note(window, cx),
            }
        }
        cx.notify();
    }

    /// 归档笔记直接删除,普通笔记先弹确认框
    fn request_delete(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.note(id).expect("delete note");
        if note.archived {
            self.delete_note(id, window, cx);
            return;
        }
        let title = note.title.clone();
        let view = cx.entity();
        let id = id.to_string();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let id = id.clone();
            alert
                .title("Delete note?")
                .description(format!("\"{title}\" will be moved to trash."))
                .show_cancel(true)
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| this.delete_note(&id, window, cx));
                    true
                })
        });
    }

    fn delete_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.note(id).expect("delete note").clone();
        self.store.trash(&note);
        self.notes.retain(|n| n.id != id);
        let mut pin_changed = false;
        if self.pinned_top.iter().any(|p| p == id) {
            self.pinned_top.retain(|p| p != id);
            pin_changed = true;
        }
        if let Some(fid) = &note.folder_id {
            if let Some(list) = self.pinned_in_folder.get_mut(fid) {
                if list.iter().any(|p| p == id) {
                    list.retain(|p| p != id);
                    pin_changed = true;
                }
                if list.is_empty() {
                    self.pinned_in_folder.remove(fid);
                }
            }
        }
        if pin_changed {
            self.persist_sidebar_state(cx);
        }
        if matches!(&self.renaming, Some(RowTarget::Note(rid)) if rid == id) {
            self.renaming = None;
            self.rename_input = None;
        }
        if matches!(&self.selected_row, Some(RowTarget::Note(sid)) if sid == id) {
            self.selected_row = None;
        }
        self.sort_all();
        self.refresh_search_matches();
        if self.current.as_deref() == Some(id) {
            self.current = None;
            match self.first_active_note_id() {
                Some(next_id) => self.open_note(&next_id, window, cx),
                None => self.create_note(window, cx),
            }
        }
        cx.notify();
    }

    fn toggle_archived_section(&mut self, cx: &mut Context<Self>) {
        self.show_archived = !self.show_archived;
        cx.notify();
    }

    /// 删除、归档等布局变化让条目移到静止的鼠标下方时 on_hover 不会再派发,
    /// 每帧按 prepaint 拿到的子元素位置重算鼠标下的条目;
    /// prepaint 期间 draw_phase 非 None,直接 cx.notify() 不会调度下一帧,
    /// 因此通过 window.defer 推迟到本帧结束后通知重绘
    fn reconcile_hovered_row(
        &mut self,
        row_ids: &[Option<RowTarget>],
        bounds: &[Bounds<Pixels>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mouse = window.mouse_position();
        self.row_bounds = row_ids
            .iter()
            .cloned()
            .zip(bounds.iter().copied())
            .collect();
        let hovered = self
            .row_bounds
            .iter()
            .find(|(id, b)| id.is_some() && b.contains(&mouse))
            .and_then(|(id, _)| id.clone());
        if self.hovered_row != hovered {
            self.hovered_row = hovered;
            let view = cx.entity().downgrade();
            window.defer(cx, move |_, cx| {
                view.update(cx, |_, cx| cx.notify()).ok();
            });
        }
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.collapsed = !self.collapsed;
        cx.global_mut::<Config>().sidebar_collapsed = self.collapsed;
        cx.global::<Config>().save();
        cx.notify();
    }

    /// 侧栏图标按钮:图标颜色与正文一致,悬停显示底色
    fn icon_button(
        &self,
        id: &'static str,
        svg: &'static [u8],
        tooltip: &'static str,
        on: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let icon = Icon::default()
            .data(svg)
            .size_4()
            .text_color(cx.theme().foreground);
        self.icon_button_with(id, icon, tooltip, on, cx)
    }

    /// 图标由调用方构造
    fn icon_button_with(
        &self,
        id: &'static str,
        icon: Icon,
        tooltip: &'static str,
        on: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme();
        div()
            .id(id)
            .p_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|s| s.bg(t.sidebar_accent))
            .child(icon)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| on(this, window, cx)),
            )
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip).build(window, cx)
            })
            .tooltip_show_delay(TOOLTIP_DELAY)
    }

    /// Pin 按钮:钉住时图标取强调色,提示文字切换为 Unpin;
    /// 动效进行期间每帧按进度重算图标姿态
    fn pin_button(&self, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let progress = self.pin_progress(cx);
        if progress < 1. {
            window.request_animation_frame();
        }
        let pose = pin_pose(self.pinned, progress);
        let icon = Icon::default()
            .data(PIN_SVG)
            .size_4()
            .text_color(if pose.accent {
                t.accent_foreground
            } else {
                t.foreground
            })
            .transform(
                Transformation::translate(point(px(0.), px(pose.shift)))
                    .with_rotation(radians(pose.tilt))
                    .with_scaling(size(pose.scale, pose.scale)),
            );
        self.icon_button_with(
            "pin",
            icon,
            if self.pinned { "Unpin" } else { "Pin" },
            |this, window, cx| this.toggle_pin(window, cx),
            cx,
        )
    }

    /// 条目内悬停显示的操作按钮,点击不向下冒泡到条目
    fn row_button(
        &self,
        id: impl Into<ElementId>,
        svg: &'static [u8],
        tooltip: &'static str,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let icon = Icon::default()
            .data(svg)
            .size_3p5()
            .text_color(cx.theme().foreground);
        self.row_button_with(id, icon, tooltip, on, cx)
    }

    /// 条目按钮,图标由调用方构造
    fn row_button_with(
        &self,
        id: impl Into<ElementId>,
        icon: Icon,
        tooltip: &'static str,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme();
        div()
            .id(id)
            .p_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|s| s.bg(t.sidebar_accent))
            .child(icon)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    on(this, window, cx);
                }),
            )
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip).build(window, cx)
            })
            .tooltip_show_delay(TOOLTIP_DELAY)
    }

    /// 条目上的置顶按钮:置顶时取强调色,提示文字切换为 Unpin
    fn note_pin_button(&self, note: &Note, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let pinned = self.is_note_pinned(note);
        let icon = Icon::default()
            .data(PIN_SVG)
            .size_3p5()
            .text_color(if pinned {
                t.accent_foreground
            } else {
                t.foreground
            });
        let note_id = note.id.clone();
        let btn_id = SharedString::from(format!("pin-{}", note.id));
        self.row_button_with(
            btn_id,
            icon,
            if pinned { "Unpin" } else { "Pin" },
            move |this, _, cx| this.toggle_note_pin(&note_id, cx),
            cx,
        )
    }

    fn folder_pin_button(&self, folder_id: &str, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let pinned = self.is_folder_pinned(folder_id);
        let icon = Icon::default()
            .data(PIN_SVG)
            .size_3p5()
            .text_color(if pinned {
                t.accent_foreground
            } else {
                t.foreground
            });
        let fid = folder_id.to_string();
        let btn_id = SharedString::from(format!("folder-pin-{folder_id}"));
        self.row_button_with(
            btn_id,
            icon,
            if pinned { "Unpin" } else { "Pin" },
            move |this, _, cx| this.toggle_folder_pin(&fid, cx),
            cx,
        )
    }

    /// 对当前聚焦的输入组件执行整行操作
    fn line_op(&mut self, window: &mut Window, cx: &mut Context<Self>, op: LineOp) {
        let Some(input) = window.focused_input(cx) else {
            return;
        };
        let copied = match input {
            AnyInputState::Editor(e) => e.update(cx, |s, cx| run_line_op(s, window, cx, op)),
            AnyInputState::Textarea(e) => e.update(cx, |s, cx| run_line_op(s, window, cx, op)),
            AnyInputState::Input(e) => e.update(cx, |s, cx| run_line_op(s, window, cx, op)),
            AnyInputState::Otp(_) => None,
        };
        if let Some((copied, is_line)) = copied {
            self.copied_line = is_line.then_some(copied);
        }
    }

    /// 行拷贝的内容粘贴到当前行上方,其余情况交给输入组件的默认粘贴
    fn smart_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clip = cx.read_from_clipboard().and_then(|item| item.text());
        let line_paste = clip.as_deref().is_some_and(|text| {
            self.copied_line.as_deref() == Some(text) && text.find('\n') == Some(text.len() - 1)
        });
        let Some(input) = window.focused_input(cx) else {
            return;
        };
        let mut done = false;
        if line_paste {
            let text = clip.unwrap();
            done = match input {
                AnyInputState::Editor(e) => {
                    e.update(cx, |s, cx| paste_line_above(s, window, cx, &text))
                }
                AnyInputState::Textarea(e) => {
                    e.update(cx, |s, cx| paste_line_above(s, window, cx, &text))
                }
                AnyInputState::Input(e) => {
                    e.update(cx, |s, cx| paste_line_above(s, window, cx, &text))
                }
                AnyInputState::Otp(_) => false,
            };
        }
        if !done {
            window.dispatch_action(Box::new(Paste), cx);
        }
    }

    fn render_folder_row(
        &self,
        folder: &Folder,
        expanded: bool,
        contains_current: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + 'static {
        let t = cx.theme();
        let id = folder.id.clone();
        let row_id = SharedString::from(format!("folder-{id}"));
        let chevron_elem_id = SharedString::from(format!("folder-chevron-{id}"));
        let new_note_elem_id = SharedString::from(format!("folder-new-note-{id}"));
        let delete_elem_id = SharedString::from(format!("folder-delete-{id}"));
        let pinned = self.is_folder_pinned(&id);
        let hovered = matches!(&self.hovered_row, Some(RowTarget::Folder(h)) if h == &id);
        let selected = matches!(&self.selected_row, Some(RowTarget::Folder(s)) if s == &id);
        let renaming = matches!(&self.renaming, Some(RowTarget::Folder(r)) if r == &id);
        let rename_input = self.rename_input.clone();
        let highlight_bg = t.accent.opacity(0.25);

        let click_id = id.clone();
        let hover_id = id.clone();
        let chevron_id = id.clone();
        let new_note_id = id.clone();
        let delete_id = id.clone();
        let drop_id = id.clone();
        let drag_check_id = id.clone();

        let menu_view = cx.entity().downgrade();
        let menu_id = id.clone();

        let row = h_flex()
            .id(row_id)
            .relative()
            .px_3()
            .w_full()
            .h(px(40.))
            .flex_shrink_0()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .when(selected, |this| this.bg(t.list_active))
            .when(!selected && !expanded && contains_current, |this| {
                this.bg(t.list_active.opacity(0.45))
            })
            .when(!selected, |this| this.hover(|s| s.bg(t.list_hover)))
            .drag_over::<DraggedNote>(move |style, drag, _, _| {
                if drag.folder_id.as_deref() != Some(drag_check_id.as_str()) {
                    style.bg(highlight_bg)
                } else {
                    style
                }
            })
            .on_drop::<DraggedNote>(cx.listener(move |this, drag: &DraggedNote, _, cx| {
                this.move_note_to_folder(&drag.id, Some(&drop_id), cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.selected_row = Some(RowTarget::Folder(click_id.clone()));
                    this.toggle_folder_collapsed(&click_id, cx);
                    this.list_focus.focus(window, cx);
                }),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let target = RowTarget::Folder(hover_id.clone());
                let was = this.hovered_row.as_ref() == Some(&target);
                if *hovered != was {
                    this.hovered_row = hovered.then_some(target);
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id(chevron_elem_id)
                    .flex_shrink_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.selected_row = Some(RowTarget::Folder(chevron_id.clone()));
                            this.toggle_folder_collapsed(&chevron_id, cx);
                            this.list_focus.focus(window, cx);
                        }),
                    )
                    .child(
                        Icon::default()
                            .data(if expanded {
                                CHEVRON_DOWN_SVG
                            } else {
                                CHEVRON_RIGHT_SVG
                            })
                            .size_3p5()
                            .text_color(t.muted_foreground),
                    ),
            )
            .child(
                Icon::default()
                    .data(if expanded {
                        FOLDER_OPEN_SVG
                    } else {
                        FOLDER_SVG
                    })
                    .size_4()
                    .flex_shrink_0()
                    .text_color(t.foreground),
            )
            .map(|this| {
                if renaming {
                    let input = rename_input.unwrap();
                    this.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .child(Input::new(&input).w_full()),
                    )
                } else {
                    this.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_medium()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(folder.title.clone()),
                    )
                    .when(hovered, |this| {
                        this.child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_0p5()
                                .items_center()
                                .child(self.row_button(
                                    new_note_elem_id,
                                    PLUS_SVG,
                                    "New note in folder",
                                    move |this, window, cx| {
                                        this.create_note_in_folder(&new_note_id, window, cx);
                                    },
                                    cx,
                                ))
                                .child(self.folder_pin_button(&id, cx))
                                .child(self.row_button(
                                    delete_elem_id,
                                    DELETE_SVG,
                                    "Delete folder",
                                    move |this, window, cx| {
                                        this.request_delete_folder(&delete_id, window, cx);
                                    },
                                    cx,
                                )),
                        )
                    })
                }
            })
            .when(pinned, |this| {
                this.child(
                    div().absolute().top_0().left_0().child(
                        Icon::default()
                            .data(CORNER_SVG)
                            .with_size(px(18.))
                            .text_color(t.foreground.opacity(0.18)),
                    ),
                )
            });

        row.context_menu(move |menu, _, cx| {
            let v1 = menu_view.clone();
            let v2 = menu_view.clone();
            let v3 = menu_view.clone();
            let v4 = menu_view.clone();
            let fid1 = menu_id.clone();
            let fid2 = menu_id.clone();
            let fid3 = menu_id.clone();
            let fid4 = menu_id.clone();
            let is_pinned = menu_view
                .upgrade()
                .is_some_and(|v| v.read(cx).is_folder_pinned(&menu_id));
            menu.item(PopupMenuItem::new("New note in folder").on_click(move |_, window, cx| {
                v1.update(cx, |this, cx| this.create_note_in_folder(&fid1, window, cx))
                    .ok();
            }))
            .item(
                PopupMenuItem::new(if is_pinned { "Unpin" } else { "Pin" }).on_click(
                    move |_, _, cx| {
                        v2.update(cx, |this, cx| this.toggle_folder_pin(&fid2, cx))
                            .ok();
                    },
                ),
            )
            .item(PopupMenuItem::new("Rename").on_click(move |_, window, cx| {
                v3.update(cx, |this, cx| {
                    this.selected_row = Some(RowTarget::Folder(fid3.clone()));
                    this.begin_rename_target(RowTarget::Folder(fid3.clone()), window, cx);
                })
                .ok();
            }))
            .separator()
            .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                v4.update(cx, |this, cx| this.request_delete_folder(&fid4, window, cx))
                    .ok();
            }))
        })
    }

    fn render_note_row(
        &self,
        note: &Note,
        cx: &Context<Self>,
    ) -> impl IntoElement + 'static {
        let t = cx.theme();
        let id = note.id.clone();
        let row_id = SharedString::from(format!("note-{id}"));
        let archive_elem_id = SharedString::from(format!("archive-{id}"));
        let delete_elem_id = SharedString::from(format!("delete-{id}"));
        let archived = note.archived;
        let in_folder = note.folder_id.is_some();
        let pinned = self.is_note_pinned(note);
        let hovered = matches!(&self.hovered_row, Some(RowTarget::Note(h)) if h == &id);
        let selected = self.current.as_deref() == Some(id.as_str())
            && !matches!(&self.selected_row, Some(RowTarget::Folder(_)));
        let renaming = matches!(&self.renaming, Some(RowTarget::Note(r)) if r == &id);
        let rename_input = self.rename_input.clone();
        let hover_id = id.clone();
        let archive_id = id.clone();
        let delete_id = id.clone();
        let drag_note = DraggedNote {
            id: id.clone(),
            title: note.title.clone(),
            folder_id: note.folder_id.clone(),
        };
        let highlight_bg = t.accent.opacity(0.18);
        let menu_view = cx.entity().downgrade();
        let menu_id = id.clone();
        let folders_for_menu: Vec<(String, String)> = self
            .folders
            .iter()
            .filter(|f| note.folder_id.as_deref() != Some(f.id.as_str()))
            .map(|f| (f.id.clone(), f.title.clone()))
            .collect();

        let row = h_flex()
            .id(row_id)
            .relative()
            .pl_4()
            .pr_3()
            .w_full()
            .h(px(54.))
            .flex_shrink_0()
            .items_center()
            .cursor_pointer()
            .when(selected, |this| this.bg(t.list_active))
            .when(!selected, |this| this.hover(|s| s.bg(t.list_hover)))
            .when(!archived && !renaming, |this| {
                this.on_drag(drag_note, |drag, _, _, cx| {
                    cx.new(|_| DragPreview {
                        title: drag.title.clone(),
                    })
                })
            })
            .when(!archived && !in_folder, |this| {
                this.drag_over::<DraggedNote>(move |style, drag, _, _| {
                    if drag.folder_id.is_some() {
                        style.bg(highlight_bg)
                    } else {
                        style
                    }
                })
                .on_drop::<DraggedNote>(cx.listener(|this, drag: &DraggedNote, _, cx| {
                    if drag.folder_id.is_some() {
                        this.move_note_to_folder(&drag.id, None, cx);
                    }
                }))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.click_count >= 2 {
                        this.selected_row = Some(RowTarget::Note(id.clone()));
                        this.begin_rename_target(RowTarget::Note(id.clone()), window, cx);
                    } else {
                        this.open_note(&id, window, cx);
                        this.list_focus.focus(window, cx);
                    }
                }),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let target = RowTarget::Note(hover_id.clone());
                let was = this.hovered_row.as_ref() == Some(&target);
                if *hovered != was {
                    this.hovered_row = hovered.then_some(target);
                    cx.notify();
                }
            }))
            .map(|this| {
                if renaming {
                    let input = rename_input.unwrap();
                    this.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .child(Input::new(&input).w_full()),
                    )
                } else {
                    this.child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .justify_center()
                            .child(
                                div()
                                    .text_sm()
                                    .w_full()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(note.title.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(rel_time(note.modified)),
                            ),
                    )
                    .when(hovered, |this| {
                        this.child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_0p5()
                                .items_center()
                                .map(|flex| {
                                    if archived {
                                        flex.child(self.row_button(
                                            archive_elem_id,
                                            UNARCHIVE_SVG,
                                            "Unarchive",
                                            move |this, _, cx| {
                                                this.toggle_archive(&archive_id, cx)
                                            },
                                            cx,
                                        ))
                                        .child(self.row_button(
                                            delete_elem_id,
                                            DELETE_SVG,
                                            "Delete",
                                            move |this, window, cx| {
                                                this.request_delete(&delete_id, window, cx)
                                            },
                                            cx,
                                        ))
                                    } else {
                                        flex.child(self.note_pin_button(note, cx)).child(
                                            self.row_button(
                                                archive_elem_id,
                                                ARCHIVE_SVG,
                                                "Archive",
                                                move |this, _, cx| {
                                                    this.toggle_archive(&archive_id, cx)
                                                },
                                                cx,
                                            ),
                                        )
                                    }
                                }),
                        )
                    })
                }
            })
            // 置顶条目左上角的三角标记,斜线左上方加深
            .when(pinned, |this| {
                this.child(
                    div().absolute().top_0().left_0().child(
                        Icon::default()
                            .data(CORNER_SVG)
                            .with_size(px(18.))
                            .text_color(t.foreground.opacity(0.18)),
                    ),
                )
            });

        row.context_menu(move |mut menu, _, _| {
            if archived {
                let v1 = menu_view.clone();
                let v2 = menu_view.clone();
                let id1 = menu_id.clone();
                let id2 = menu_id.clone();
                return menu
                    .item(PopupMenuItem::new("Unarchive").on_click(move |_, _, cx| {
                        v1.update(cx, |this, cx| this.toggle_archive(&id1, cx)).ok();
                    }))
                    .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                        v2.update(cx, |this, cx| this.request_delete(&id2, window, cx))
                            .ok();
                    }));
            }
            let v_pin = menu_view.clone();
            let id_pin = menu_id.clone();
            menu = menu.item(
                PopupMenuItem::new(if pinned { "Unpin" } else { "Pin" }).on_click(
                    move |_, _, cx| {
                        v_pin
                            .update(cx, |this, cx| this.toggle_note_pin(&id_pin, cx))
                            .ok();
                    },
                ),
            );
            if in_folder {
                let v_top = menu_view.clone();
                let id_top = menu_id.clone();
                menu = menu.item(PopupMenuItem::new("Move to top level").on_click(
                    move |_, _, cx| {
                        v_top
                            .update(cx, |this, cx| {
                                this.move_note_to_folder(&id_top, None, cx)
                            })
                            .ok();
                    },
                ));
            }
            for (fid, ftitle) in &folders_for_menu {
                let v_mv = menu_view.clone();
                let id_mv = menu_id.clone();
                let target_fid = fid.clone();
                menu = menu.item(
                    PopupMenuItem::new(format!("Move to \"{ftitle}\"")).on_click(
                        move |_, _, cx| {
                            v_mv.update(cx, |this, cx| {
                                this.move_note_to_folder(&id_mv, Some(&target_fid), cx)
                            })
                            .ok();
                        },
                    ),
                );
            }
            let v_arch = menu_view.clone();
            let id_arch = menu_id.clone();
            let v_del = menu_view.clone();
            let id_del = menu_id.clone();
            menu.separator()
                .item(PopupMenuItem::new("Archive").on_click(move |_, _, cx| {
                    v_arch
                        .update(cx, |this, cx| this.toggle_archive(&id_arch, cx))
                        .ok();
                }))
                .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                    v_del
                        .update(cx, |this, cx| this.request_delete(&id_del, window, cx))
                        .ok();
                }))
        })
    }
}

/// Pin 图标在动效某一时刻的姿态
#[derive(Clone, Copy, Debug, PartialEq)]
struct PinPose {
    // 竖直位移,单位 px,向下为正
    shift: f32,
    // 旋转角,单位弧度
    tilt: f32,
    scale: f32,
    // 图标取强调色
    accent: bool,
}

/// progress 取值 0..=1。
/// 钉住:图钉抬起并倾斜,加速扎下,扎到底的瞬间换成强调色,再回弹一次归位;
/// 解除:图钉被拔起,左右摆动,摆幅逐渐衰减,回到原位
fn pin_pose(pinned: bool, progress: f32) -> PinPose {
    let t = progress.clamp(0., 1.);
    if !pinned {
        return PinPose {
            shift: -2.5 * (PI * t).sin(),
            tilt: 0.38 * (4. * PI * t).sin() * (1. - t).powi(2),
            scale: 1.,
            accent: false,
        };
    }
    if t < 0.4 {
        let u = 1. - (1. - t / 0.4).powi(3);
        PinPose {
            shift: -3. * u,
            tilt: -0.3 * u,
            scale: 1. + 0.08 * u,
            accent: false,
        }
    } else if t < 0.6 {
        let u = ((t - 0.4) / 0.2).powi(2);
        PinPose {
            shift: -3. + 4.5 * u,
            tilt: -0.3 * (1. - u),
            scale: 1.08 - 0.16 * u,
            accent: false,
        }
    } else {
        let u = (t - 0.6) / 0.4;
        let rebound = (1. - u).powi(2) * (1.5 * PI * u).cos();
        PinPose {
            shift: 1.5 * rebound,
            tilt: 0.,
            scale: 1. - 0.08 * rebound,
            accent: true,
        }
    }
}

fn sort_index(mode: SortMode) -> usize {
    match mode {
        SortMode::LastEdited => 0,
        SortMode::Created => 1,
        SortMode::Title => 2,
    }
}

fn rel_time(t: DateTime<Local>) -> String {
    let secs = (Local::now() - t).num_seconds().max(0);
    if secs < 60 {
        "now".into()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86400 {
        format!("{}h", secs / 3600)
    } else if secs < 86400 * 30 {
        format!("{}d", secs / 86400)
    } else {
        t.format("%Y-%m-%d").to_string()
    }
}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let collapsed = self.collapsed;
        let sidebar_width = cx.global::<Config>().sidebar_width;
        // 展开时指向收起方向,收起时指向展开方向
        let toggle_icon = if collapsed {
            BREADCRUMBS_SVG
        } else {
            BREADCRUMBS_LEFT_SVG
        };

        let searching = !self.search_query.is_empty();
        let mut rows: Vec<AnyElement> = Vec::with_capacity(self.notes.len() + self.folders.len() + 2);
        let mut row_ids: Vec<Option<RowTarget>> =
            Vec::with_capacity(self.notes.len() + self.folders.len() + 2);
        let top_items = self.sorted_top_items();
        for item in top_items {
            match item {
                RowTarget::Note(id) => {
                    if !self.note_matches(&id) {
                        continue;
                    }
                    let note = self.note(&id).expect("top note");
                    row_ids.push(Some(RowTarget::Note(id.clone())));
                    rows.push(self.render_note_row(note, &*cx).into_any_element());
                }
                RowTarget::Folder(fid) => {
                    let folder = self.folder(&fid).expect("folder");
                    let all_children = self.sorted_folder_notes(&fid);
                    let folder_hit = self.folder_matches(&fid);
                    let visible_children: Vec<&Note> = if !searching || folder_hit {
                        all_children
                    } else {
                        all_children
                            .into_iter()
                            .filter(|n| self.note_matches(&n.id))
                            .collect()
                    };
                    if searching && !folder_hit && visible_children.is_empty() {
                        continue;
                    }
                    // 搜索命中时临时展开,不改写持久化的 collapsed_folders
                    let expanded = if searching {
                        true
                    } else {
                        !self.collapsed_folders.contains(&fid)
                    };
                    let contains_current = self.current.as_deref().is_some_and(|cid| {
                        self.notes.iter().any(|n| {
                            n.id == cid && n.folder_id.as_deref() == Some(fid.as_str())
                        })
                    });
                    row_ids.push(Some(RowTarget::Folder(fid.clone())));
                    rows.push(
                        self.render_folder_row(folder, expanded, contains_current, &*cx)
                            .into_any_element(),
                    );
                    if expanded {
                        if visible_children.is_empty() {
                            let drop_empty_fid = fid.clone();
                            let drag_check_fid = fid.clone();
                            let highlight_bg = t.accent.opacity(0.2);
                            row_ids.push(None);
                            rows.push(
                                h_flex()
                                    .w_full()
                                    .h(px(34.))
                                    .flex_shrink_0()
                                    .items_center()
                                    .drag_over::<DraggedNote>(move |style, drag, _, _| {
                                        if drag.folder_id.as_deref()
                                            != Some(drag_check_fid.as_str())
                                        {
                                            style.bg(highlight_bg)
                                        } else {
                                            style
                                        }
                                    })
                                    .on_drop::<DraggedNote>(cx.listener(
                                        move |this, drag: &DraggedNote, _, cx| {
                                            this.move_note_to_folder(
                                                &drag.id,
                                                Some(&drop_empty_fid),
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(
                                        div()
                                            .w(px(3.))
                                            .h_full()
                                            .ml(px(14.))
                                            .flex_shrink_0()
                                            .bg(t.sidebar_border),
                                    )
                                    .child(
                                        div()
                                            .pl_3()
                                            .text_xs()
                                            .text_color(t.muted_foreground)
                                            .child("Empty folder"),
                                    )
                                    .into_any_element(),
                            );
                        } else {
                            for note in visible_children {
                                let drop_child_fid = fid.clone();
                                row_ids.push(Some(RowTarget::Note(note.id.clone())));
                                rows.push(
                                    h_flex()
                                        .w_full()
                                        .h(px(54.))
                                        .flex_shrink_0()
                                        .on_drop::<DraggedNote>(cx.listener(
                                            move |this, drag: &DraggedNote, _, cx| {
                                                this.move_note_to_folder(
                                                    &drag.id,
                                                    Some(&drop_child_fid),
                                                    cx,
                                                );
                                            },
                                        ))
                                        .child(
                                            div()
                                                .w(px(14.))
                                                .h_full()
                                                .flex_shrink_0()
                                                .flex()
                                                .justify_end()
                                                .child(
                                                    div()
                                                        .w(px(2.))
                                                        .h_full()
                                                        .bg(t.sidebar_border),
                                                ),
                                        )
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                self.render_note_row(note, &*cx)
                                                    .into_any_element(),
                                            ),
                                        )
                                        .into_any_element(),
                                );
                            }
                        }
                    }
                }
            }
        }
        let archived: Vec<&Note> = self
            .notes
            .iter()
            .filter(|n| n.archived && self.note_matches(&n.id))
            .collect();
        if !archived.is_empty() {
            // 展开后此行保留,归档条目列在它下面
            row_ids.push(None);
            rows.push(
                div()
                    .id("archived-toggle")
                    .px_4()
                    .h(px(36.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(t.selection)
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.sidebar_accent_foreground)
                            .child(format!(
                                "{} {} archived notes",
                                if self.show_archived { "Hide" } else { "Show" },
                                archived.len()
                            )),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.toggle_archived_section(cx)),
                    )
                    .into_any_element(),
            );
            if self.show_archived {
                // 深色竖条放进每行的包装里,行成为列表的直接子元素
                for note in archived {
                    row_ids.push(Some(RowTarget::Note(note.id.clone())));
                    rows.push(
                        h_flex()
                            .w_full()
                            .h(px(54.))
                            .flex_shrink_0()
                            .child(div().w(px(10.)).h_full().flex_shrink_0().bg(t.list_active))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.render_note_row(note, &*cx).into_any_element()),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        let rows_view = cx.entity().downgrade();

        let sidebar = v_flex()
            .w(px(if collapsed { RAIL_WIDTH } else { sidebar_width }))
            .h_full()
            .flex_shrink_0()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.sidebar_border)
            .when(collapsed, |this| {
                this.items_center()
                    .pt_3()
                    .gap_2()
                    .window_control_area(WindowControlArea::Drag)
                    .child(self.icon_button(
                        "toggle-sidebar",
                        toggle_icon,
                        "Toggle sidebar",
                        |this, _, cx| this.toggle_sidebar(cx),
                        cx,
                    ))
                    .child(self.icon_button(
                        "new-note",
                        EDIT_SVG,
                        "New note",
                        |this, window, cx| this.create_note(window, cx),
                        cx,
                    ))
                    .child(self.icon_button(
                        "settings",
                        SETTINGS_SVG,
                        "Settings",
                        |this, window, cx| this.open_settings(window, cx),
                        cx,
                    ))
                    .child(self.pin_button(window, cx))
            })
            .when(!collapsed, |this| {
                this.child(
                    v_flex()
                        .id("note-list")
                        .key_context(LIST_CONTEXT)
                        .track_focus(&self.list_focus)
                        .size_full()
                        .child(
                            h_flex()
                                .id("sidebar-header")
                                .px_4()
                                .py_4()
                                .items_center()
                                .justify_between()
                                .window_control_area(WindowControlArea::Drag)
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(self.icon_button(
                                            "new-note",
                                            EDIT_SVG,
                                            "New note",
                                            |this, window, cx| this.create_note(window, cx),
                                            cx,
                                        ))
                                        .child(self.icon_button(
                                            "new-folder",
                                            FOLDER_PLUS_SVG,
                                            "New folder",
                                            |this, window, cx| this.create_folder(window, cx),
                                            cx,
                                        ))
                                        .child(self.icon_button(
                                            "settings",
                                            SETTINGS_SVG,
                                            "Settings",
                                            |this, window, cx| this.open_settings(window, cx),
                                            cx,
                                        ))
                                        .child(self.pin_button(window, cx)),
                                )
                                .child(self.icon_button(
                                    "toggle-sidebar",
                                    toggle_icon,
                                    "Toggle sidebar",
                                    |this, _, cx| this.toggle_sidebar(cx),
                                    cx,
                                )),
                        )
                        .child(
                            h_flex()
                                .px_4()
                                .pb_2()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child("Sort by"),
                                )
                                .child(Select::new(&self.sort).small().w(px(128.))),
                        )
                        .child(
                            h_flex()
                                .px_4()
                                .pb_2()
                                .items_center()
                                .gap_1()
                                .child(Input::new(&self.search_input).small().w_full())
                                .when(!self.search_query.is_empty(), |this| {
                                    this.child(self.row_button(
                                        "clear-search",
                                        CROSS_SVG,
                                        "Clear search",
                                        |this, window, cx| this.clear_search(window, cx),
                                        cx,
                                    ))
                                }),
                        )
                        .child(
                            v_flex()
                                .on_children_prepainted(move |bounds, window, cx| {
                                    rows_view
                                        .update(cx, |this, cx| {
                                            this.reconcile_hovered_row(
                                                &row_ids, &bounds, window, cx,
                                            )
                                        })
                                        .ok();
                                })
                                .on_drop::<DraggedNote>(cx.listener(
                                    |this, drag: &DraggedNote, _, cx| {
                                        if drag.folder_id.is_some() {
                                            this.move_note_to_folder(&drag.id, None, cx);
                                        }
                                    },
                                ))
                                .id("rows")
                                .flex_1()
                                .overflow_y_scrollbar()
                                .children(rows),
                        ),
                )
            });

        // Editor 元素每帧把 disabled 写回状态,锁定标记由渲染驱动;
        // 设置面板打开时编辑器区域整个换成 SettingsView
        let settings_open = self.settings.is_some();
        let editor_disabled = self
            .current
            .as_ref()
            .and_then(|id| self.note(id))
            .is_some_and(|n| n.archived);
        let editor_area = div()
            .relative()
            .flex_1()
            .h_full()
            .bg(t.background)
            .child(
                div()
                    .id("drag-strip")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h_8()
                    .window_control_area(WindowControlArea::Drag),
            )
            // 归档笔记查看时左下角显示锁定标记
            .when(!settings_open && editor_disabled, |this| {
                this.child(
                    div().absolute().bottom_4().left_4().child(
                        Icon::default()
                            .data(LOCK_SVG)
                            .size_3p5()
                            .text_color(t.muted_foreground),
                    ),
                )
            })
            .child(if let Some(settings) = self.settings.clone() {
                div()
                    .id("settings-pane")
                    .h_full()
                    .w_full()
                    .child(settings)
                    .into_any_element()
            } else {
                div()
                    .h_full()
                    .w_full()
                    .px_4()
                    .pt_4()
                    .child(
                        Editor::new(&self.editor)
                            .h_full()
                            .w_full()
                            .bordered(false)
                            .appearance(false)
                            .disabled(editor_disabled)
                            .font(crate::theme::app_font())
                            .text_size(px(15.)),
                    )
                    .into_any_element()
            });

        h_flex()
            .key_context(APP_CONTEXT)
            .track_focus(&self.list_focus)
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .font(crate::theme::app_font())
            .on_action(cx.listener(|this, _: &HandleEscape, window, cx| {
                // 逐层退出窗口内部状态:改名 -> 左侧搜索 -> 钉住;
                // 无内部状态且设置开启 Escape 隐藏时才隐藏窗口
                if this.renaming.is_some() {
                    this.cancel_rename(window, cx);
                } else if this.is_searching(window, cx) {
                    this.exit_search(window, cx);
                } else if this.pinned {
                    this.toggle_pin(window, cx);
                } else if cx.global::<Config>().hide_on_escape {
                    this.hide(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &TogglePin, window, cx| this.toggle_pin(window, cx)))
            .on_action(cx.listener(|_, _: &BlockWindowClose, _, cx| cx.stop_propagation()))
            .on_action(cx.listener(|this, _: &NewNote, window, cx| this.create_note(window, cx)))
            .on_action(cx.listener(|this, _: &QuitApp, _, cx| {
                this.flush_save(cx);
                cx.quit();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(
                cx.listener(|this, _: &RenameNote, window, cx| this.begin_rename(window, cx)),
            )
            .on_action(cx.listener(|this, _: &DeleteNote, window, cx| {
                let target = this
                    .selected_row
                    .clone()
                    .or_else(|| this.current.clone().map(RowTarget::Note));
                if let Some(target) = target {
                    this.request_delete_target(target, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SmartCut, window, cx| {
                this.line_op(window, cx, LineOp::SmartCut)
            }))
            .on_action(cx.listener(|this, _: &SmartCopy, window, cx| {
                this.line_op(window, cx, LineOp::SmartCopy)
            }))
            .on_action(cx.listener(|this, _: &SmartPaste, window, cx| this.smart_paste(window, cx)))
            .on_action(cx.listener(|this, _: &DeleteLine, window, cx| {
                this.line_op(window, cx, LineOp::DeleteLine)
            }))
            .on_action(cx.listener(|this, _: &DuplicateLine, window, cx| {
                this.line_op(window, cx, LineOp::DuplicateLine)
            }))
            .on_action(cx.listener(|this, _: &MoveLineUp, window, cx| {
                this.line_op(window, cx, LineOp::MoveLine(true))
            }))
            .on_action(cx.listener(|this, _: &MoveLineDown, window, cx| {
                this.line_op(window, cx, LineOp::MoveLine(false))
            }))
            .child(sidebar)
            .child(editor_area)
    }
}

// ---------- 整行操作 ----------

#[derive(Clone, Copy)]
enum LineOp {
    SmartCut,
    SmartCopy,
    DeleteLine,
    DuplicateLine,
    MoveLine(bool), // true = 上移
}

/// 各行起点的 byte 偏移(行范围含行尾换行符)
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    starts
}

fn line_range(starts: &[usize], text_len: usize, line: usize) -> Range<usize> {
    let start = starts[line];
    let end = starts.get(line + 1).copied().unwrap_or(text_len);
    start..end
}

fn line_of_offset(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .bytes()
        .filter(|b| *b == b'\n')
        .count()
}

fn line_text<'a>(text: &'a str, range: Range<usize>) -> &'a str {
    text[range].trim_end_matches(['\n', '\r'])
}

/// 返回值为复制/剪切写入剪贴板的内容,is_line 表示来自空选区整行操作
fn run_line_op<M: InputModeKind>(
    state: &mut InputBaseState<M>,
    window: &mut Window,
    cx: &mut Context<InputBaseState<M>>,
    op: LineOp,
) -> Option<(String, bool)> {
    let text = state.text().to_string();
    let starts = line_starts(&text);
    let len_lines = starts.len();
    let cursor = state.cursor().min(text.len());
    let line = line_of_offset(&text, cursor);
    match op {
        LineOp::SmartCut => {
            if state.selected_range().is_empty() {
                let mut range = line_range(&starts, text.len(), line);
                let copied = format!("{}\n", line_text(&text, range.clone()));
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                if range.end == text.len() && range.start > 0 && line == len_lines - 1 {
                    // 最后一行没有换行符,连带删除上一行的换行符
                    range.start -= 1;
                }
                state.set_selected_range(range, cx);
                state.replace("", window, cx);
                Some((copied, true))
            } else {
                let copied = state.selected_text().to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                state.replace("", window, cx);
                Some((copied, false))
            }
        }
        LineOp::SmartCopy => {
            let (copied, is_line) = if state.selected_range().is_empty() {
                // 无选区时复制整行内容加一个换行符,最后一行也补换行符
                let range = line_range(&starts, text.len(), line);
                (format!("{}\n", line_text(&text, range)), true)
            } else {
                (state.selected_text().to_string(), false)
            };
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            Some((copied, is_line))
        }
        LineOp::DeleteLine => {
            let mut range = line_range(&starts, text.len(), line);
            if range.end == text.len() && range.start > 0 && line == len_lines - 1 {
                // 最后一行没有换行符,连带吃掉上一行的换行符
                range.start -= 1;
            }
            state.set_selected_range(range, cx);
            state.replace("", window, cx);
            None
        }
        LineOp::DuplicateLine => {
            let range = line_range(&starts, text.len(), line);
            let content = line_text(&text, range.clone());
            let ends_with_nl = range.end < text.len();
            state.set_selected_range(range.end..range.end, cx);
            if ends_with_nl {
                state.insert(format!("{content}\n"), window, cx);
            } else {
                state.insert(format!("\n{content}"), window, cx);
            }
            None
        }
        LineOp::MoveLine(up) => {
            let target = if up {
                line.checked_sub(1)
            } else {
                (line + 1 < len_lines).then_some(line + 1)
            };
            let Some(target) = target else {
                return None;
            };
            let cur = line_range(&starts, text.len(), line);
            let tgt = line_range(&starts, text.len(), target);
            let content = line_text(&text, cur.clone()).to_string();
            let target_content = line_text(&text, tgt.clone());
            let offset = cursor - cur.start;
            let (span, new_text, new_cursor) = if up {
                let trailing = if line + 1 < len_lines { "\n" } else { "" };
                (
                    tgt.start..cur.end,
                    format!("{content}\n{target_content}{trailing}"),
                    tgt.start + offset,
                )
            } else {
                let trailing = if target + 1 < len_lines { "\n" } else { "" };
                (
                    cur.start..tgt.end,
                    format!("{target_content}\n{content}{trailing}"),
                    cur.start + target_content.len() + 1 + offset,
                )
            };
            state.set_selected_range(span, cx);
            state.replace(new_text, window, cx);
            state.set_selected_range(new_cursor..new_cursor, cx);
            None
        }
    }
}

/// 行粘贴:整行内容插到光标所在行的行首,原行下移,光标保持原列
fn paste_line_above<M: InputModeKind>(
    state: &mut InputBaseState<M>,
    window: &mut Window,
    cx: &mut Context<InputBaseState<M>>,
    text: &str,
) -> bool {
    if !state.is_editable() || !state.is_multi_line() || !state.selected_range().is_empty() {
        return false;
    }
    let doc = state.text().to_string();
    let starts = line_starts(&doc);
    let cursor = state.cursor().min(doc.len());
    let pos = starts[line_of_offset(&doc, cursor)];
    state.set_selected_range(pos..pos, cx);
    state.replace(text, window, cx);
    let restored = cursor + text.len();
    state.set_selected_range(restored..restored, cx);
    true
}

#[cfg(test)]
mod tests {
    use super::{PIN_MOTION, RootView, RowTarget, pin_pose};
    use crate::config::{Config, SortMode};
    use crate::keymap::{
        DeleteLine, DeleteNote, DuplicateLine, MoveLineDown, MoveLineUp, NewNote, RenameNote,
        SmartCopy, SmartCut, SmartPaste,
    };
    use crate::store::Store;
    use gpui_kit::component::WindowExt;
    use gpui_kit::{
        AppContext, Entity, Focusable, Modifiers, TestAppContext, VisualTestContext, WindowOptions,
    };
    use std::path::PathBuf;
    use std::time::Duration;

    fn notes_dir(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-notes")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn note_files(dir: &PathBuf) -> Vec<(PathBuf, String)> {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
            .collect();
        files.sort();
        files
            .into_iter()
            .map(|p| (p.clone(), std::fs::read_to_string(&p).unwrap()))
            .collect()
    }

    fn harness<'a>(
        cx: &'a mut TestAppContext,
        dir: &PathBuf,
    ) -> (Entity<RootView>, &'a mut VisualTestContext) {
        harness_with(
            cx,
            dir,
            Config {
                notes_dir: dir.clone(),
                path: dir.join("config.toml"),
                ..Default::default()
            },
        )
    }

    fn harness_with<'a>(
        cx: &'a mut TestAppContext,
        dir: &PathBuf,
        config: Config,
    ) -> (Entity<RootView>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(config);
            crate::theme::apply(cx);
            crate::keymap::bind(cx);
        });
        let dir2 = dir.clone();
        let (handle, view) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| RootView::new(Store::new(dir2), window, cx))
            })
            .expect("open test window")
        });
        let cx = VisualTestContext::from_window(handle, cx).into_mut();
        cx.cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (view, cx)
    }

    fn set_hide_on_escape(cx: &mut VisualTestContext, enabled: bool) {
        cx.update(|_, cx| {
            cx.global_mut::<Config>().hide_on_escape = enabled;
        });
    }

    fn set_editor(view: &Entity<RootView>, cx: &mut VisualTestContext, text: &str) {
        let text = text.to_string();
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.editor
                    .update(cx, |s, cx| s.set_value(text, window, cx));
            })
        });
    }

    fn set_cursor(view: &Entity<RootView>, cx: &mut VisualTestContext, offset: usize) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.editor
                    .update(cx, |s, cx| s.set_selected_range(offset..offset, cx));
            })
        });
    }

    fn editor_value(view: &Entity<RootView>, cx: &mut VisualTestContext) -> String {
        cx.update(|_, cx| view.read(cx).editor.read(cx).value().to_string())
    }

    fn note_titles(view: &Entity<RootView>, cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| {
            view.read(cx)
                .notes
                .iter()
                .map(|n| n.title.clone())
                .collect()
        })
    }

    fn pin_note(view: &Entity<RootView>, cx: &mut VisualTestContext, title: &str) {
        let title = title.to_string();
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                let id = this
                    .notes
                    .iter()
                    .find(|n| n.title == title)
                    .expect("note to pin")
                    .id
                    .clone();
                this.toggle_note_pin(&id, cx);
            });
        });
    }

    #[test]
    fn typing_saves_after_debounce() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("typing_saves");
        let (_view, cx) = harness(cx, &dir);
        cx.simulate_input("hello headless");
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.cx.run_until_parked();
        let files = note_files(&dir);
        assert_eq!(files.len(), 1);
        assert!(files[0].1.contains("hello headless"));
    }

    #[test]
    fn escape_does_not_hide_by_default() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("escape_default");
        let (view, cx) = harness(cx, &dir);
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 0));
    }

    #[test]
    fn escape_hides_and_flushes_immediately_when_enabled() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("escape");
        let (view, cx) = harness(cx, &dir);
        set_hide_on_escape(cx, true);
        cx.simulate_input("pending text");
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 1));
        assert!(note_files(&dir)[0].1.contains("pending text"));
    }

    #[test]
    fn escape_exits_sidebar_search_when_focused() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("escape_search_focused");
        let (view, cx) = harness(cx, &dir);
        set_hide_on_escape(cx, true);
        let note_a = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.dispatch_action(NewNote);
        let note_b = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                let store = &this.store;
                let note = this
                    .notes
                    .iter_mut()
                    .find(|n| n.id == note_a)
                    .expect("note a");
                store.rename(note, "Alpha target");
            });
        });

        type_search(&view, cx, "Alpha");
        cx.update(|window, cx| {
            let this = view.read(cx);
            assert!(this.is_search_focused(window, cx));
            assert!(this.note_matches(&note_a));
            assert!(!this.note_matches(&note_b));
        });

        // 第一次 Escape 退出左侧搜索并清空关键词,不隐藏窗口
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            let this = view.read(cx);
            assert!(this.search_query.is_empty());
            assert!(this.search_input.read(cx).value().is_empty());
            assert!(!this.is_search_focused(window, cx));
            assert!(this.note_matches(&note_a) && this.note_matches(&note_b));
            assert_eq!(this.hide_requests, 0);
        });

        // 第二次 Escape 在开启设置的情况下才隐藏窗口
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 1));
    }

    #[test]
    fn escape_exits_empty_focused_search_box_without_hiding() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("escape_search_empty");
        let (view, cx) = harness(cx, &dir);
        set_hide_on_escape(cx, true);
        cx.update(|window, cx| {
            let focus = view.read(cx).search_input.read(cx).focus_handle(cx).clone();
            focus.focus(window, cx);
        });
        cx.update(|window, cx| assert!(view.read(cx).is_search_focused(window, cx)));

        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            let this = view.read(cx);
            assert!(!this.is_search_focused(window, cx));
            assert_eq!(this.hide_requests, 0);
        });

        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 1));
    }

    #[test]
    fn escape_exits_sidebar_search_when_editor_focused() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("escape_search_unfocused");
        let (view, cx) = harness(cx, &dir);
        type_search(&view, cx, "needle");
        // 点击正文切回编辑器,但左侧搜索词仍在生效
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.focus_editor(window, cx));
        });
        cx.update(|window, cx| {
            let this = view.read(cx);
            assert!(!this.is_search_focused(window, cx));
            assert_eq!(this.search_query, "needle");
        });

        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.search_query.is_empty());
            assert!(this.search_input.read(cx).value().is_empty());
            assert_eq!(this.hide_requests, 0);
        });
        // 默认未开启 Escape 隐藏时,继续按 Escape 依然不隐藏
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 0));
    }

    #[test]
    fn new_note_creates_second_untitled() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("new_note");
        let (view, cx) = harness(cx, &dir);
        cx.dispatch_action(NewNote);
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert_eq!(this.notes.len(), 2);
            assert!(this.notes.iter().all(|n| n.title == "Untitled"));
        });
        assert_eq!(note_files(&dir).len(), 2);
    }

    #[test]
    fn pinned_notes_stay_on_top_in_pin_order() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("note_pin_order");
        let (view, cx) = harness(cx, &dir);
        cx.dispatch_action(NewNote);
        cx.dispatch_action(NewNote);
        let ids: Vec<String> =
            cx.update(|_, cx| view.read(cx).notes.iter().map(|n| n.id.clone()).collect());
        for (id, title) in ids.iter().zip(["Alpha", "Beta", "Gamma"]) {
            cx.update(|_, cx| {
                view.update(cx, |this, _| {
                    let store = &this.store;
                    let note = this.notes.iter_mut().find(|n| &n.id == id).expect("note");
                    store.rename(note, title);
                });
            });
        }
        cx.update(|_, cx| view.update(cx, |this, cx| this.set_sort(SortMode::Title, cx)));
        assert_eq!(note_titles(&view, cx), ["Alpha", "Beta", "Gamma"]);

        pin_note(&view, cx, "Gamma");
        assert_eq!(note_titles(&view, cx), ["Gamma", "Alpha", "Beta"]);
        // 后钉住的排在最前
        pin_note(&view, cx, "Beta");
        assert_eq!(note_titles(&view, cx), ["Beta", "Gamma", "Alpha"]);
        // 解除置顶后回到标题排序中的原位置
        pin_note(&view, cx, "Beta");
        assert_eq!(note_titles(&view, cx), ["Gamma", "Alpha", "Beta"]);
        pin_note(&view, cx, "Gamma");
        assert_eq!(note_titles(&view, cx), ["Alpha", "Beta", "Gamma"]);
    }

    #[test]
    fn archiving_pinned_note_clears_pin() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("note_pin_archive");
        let (view, cx) = harness(cx, &dir);
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_note_pin(&id, cx));
        });
        cx.update(|_, cx| assert_eq!(view.read(cx).pinned_top, [id.clone()]));
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&id, cx));
        });
        cx.update(|_, cx| assert!(view.read(cx).pinned_top.is_empty()));
    }

    #[test]
    fn deleting_pinned_note_clears_pin() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("note_pin_delete");
        let (view, cx) = harness(cx, &dir);
        cx.dispatch_action(NewNote);
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_note_pin(&id, cx));
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.delete_note(&id, window, cx));
        });
        cx.update(|_, cx| assert!(view.read(cx).pinned_top.is_empty()));
    }

    #[test]
    fn pinning_writes_config() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("note_pin_persist");
        let (view, cx) = harness(cx, &dir);
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_note_pin(&id, cx));
        });
        let saved = Config::load_from(&dir.join("config.toml"));
        assert_eq!(saved.pinned_top, [id]);
    }

    #[test]
    fn startup_restores_pinned_order_from_config() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("note_pin_restore");
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone());
        let a = store.create();
        let b = store.create();
        let config = Config {
            notes_dir: dir.clone(),
            path: dir.join("config.toml"),
            // 先钉 a 后钉 b,a 在前;不存在的 id 应在启动时丢弃
            pinned_top: vec![a.id.clone(), b.id.clone(), "missing".into()],
            ..Default::default()
        };
        config.save();

        let (view, cx) = harness_with(cx, &dir, Config::load_from(&config.path));
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert_eq!(this.pinned_top, [a.id.clone(), b.id.clone()]);
            let order: Vec<&str> = this.notes.iter().map(|n| n.id.as_str()).collect();
            assert_eq!(order, [a.id.as_str(), b.id.as_str()]);
        });
        // 清理后的列表写回配置
        let saved = Config::load_from(&config.path);
        assert_eq!(saved.pinned_top, [a.id, b.id]);
    }

    #[test]
    fn rename_rewrites_front_matter() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("rename_ui");
        let (view, cx) = harness(cx, &dir);
        let path = note_files(&dir)[0].0.clone();
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.list_focus.focus(window, cx));
        });
        cx.dispatch_action(RenameNote);
        cx.cx.run_until_parked();
        cx.update(|_, cx| assert!(view.read(cx).renaming.is_some()));
        cx.simulate_input("Renamed Note");
        cx.simulate_keystrokes("enter");
        cx.cx.run_until_parked();

        let files = note_files(&dir);
        assert_eq!(files[0].0, path);
        assert!(files[0].1.contains("title: Renamed Note"));
        cx.update(|_, cx| assert!(view.read(cx).renaming.is_none()));
    }

    #[test]
    fn escape_while_renaming_cancels_then_hides() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("escape_rename");
        let (view, cx) = harness(cx, &dir);
        set_hide_on_escape(cx, true);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.list_focus.focus(window, cx));
        });
        cx.dispatch_action(RenameNote);
        cx.cx.run_until_parked();
        cx.update(|_, cx| assert!(view.read(cx).renaming.is_some()));
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert!(view.read(cx).renaming.is_none()));
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 0));
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 1));
    }

    #[test]
    fn cmd_p_toggles_pin() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("pin_toggle");
        let (view, cx) = harness(cx, &dir);
        cx.simulate_keystrokes("cmd-p");
        cx.update(|_, cx| assert!(view.read(cx).pinned));
        cx.simulate_keystrokes("cmd-p");
        cx.update(|_, cx| assert!(!view.read(cx).pinned));
    }

    #[test]
    fn pinned_escape_unpins_then_hides() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("pin_escape");
        let (view, cx) = harness(cx, &dir);
        set_hide_on_escape(cx, true);
        cx.update(|window, cx| view.update(cx, |this, cx| this.toggle_pin(window, cx)));
        // 第一次 Escape 解除钉住,窗口保留
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(!this.pinned);
            assert_eq!(this.hide_requests, 0);
        });
        // 第二次 Escape 隐藏窗口
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 1));
    }

    #[test]
    fn escape_cancels_rename_then_search_then_pin_then_hides() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("pin_escape_rename_search");
        let (view, cx) = harness(cx, &dir);
        set_hide_on_escape(cx, true);
        type_search(&view, cx, "Unt");
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.toggle_pin(window, cx);
                this.list_focus.focus(window, cx);
                this.begin_rename(window, cx);
            });
        });
        cx.update(|_, cx| assert!(view.read(cx).renaming.is_some()));
        // 1: 取消改名
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.renaming.is_none());
            assert_eq!(this.search_query, "Unt");
            assert!(this.pinned);
            assert_eq!(this.hide_requests, 0);
        });
        // 2: 退出左侧搜索
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.search_query.is_empty());
            assert!(this.pinned);
            assert_eq!(this.hide_requests, 0);
        });
        // 3: 解除钉住
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(!this.pinned);
            assert_eq!(this.hide_requests, 0);
        });
        // 4: 隐藏窗口
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 1));
    }

    #[test]
    fn every_pin_toggle_restarts_button_motion() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("pin_motion");
        let (view, cx) = harness(cx, &dir);
        cx.update(|_, cx| assert_eq!(view.read(cx).pin_progress(cx), 1.));
        // 快捷键钉住:动效从头开始,时间走完后静止
        cx.simulate_keystrokes("cmd-p");
        cx.update(|_, cx| assert_eq!(view.read(cx).pin_progress(cx), 0.));
        cx.executor().advance_clock(PIN_MOTION / 2);
        cx.update(|_, cx| {
            let progress = view.read(cx).pin_progress(cx);
            assert!((progress - 0.5).abs() < 1e-3);
        });
        cx.executor().advance_clock(PIN_MOTION);
        cx.update(|_, cx| assert_eq!(view.read(cx).pin_progress(cx), 1.));
        // Escape 解除钉住同样从头播放
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(!this.pinned);
            assert_eq!(this.pin_progress(cx), 0.);
        });
        // 动效进行中再次切换,进度回到开头
        cx.executor().advance_clock(PIN_MOTION / 2);
        cx.update(|window, cx| view.update(cx, |this, cx| this.toggle_pin(window, cx)));
        cx.update(|_, cx| assert_eq!(view.read(cx).pin_progress(cx), 0.));
        // 动效期间绘制窗口不出错
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[test]
    fn pin_pose_starts_and_ends_at_rest() {
        for pinned in [true, false] {
            let start = pin_pose(pinned, 0.);
            let end = pin_pose(pinned, 1.);
            for pose in [start, end] {
                assert!(pose.shift.abs() < 1e-4);
                assert!(pose.tilt.abs() < 1e-4);
                assert!((pose.scale - 1.).abs() < 1e-4);
            }
            assert!(!start.accent);
            assert_eq!(end.accent, pinned);
        }
    }

    #[test]
    fn pin_pose_is_continuous() {
        // 相邻两帧(按 120Hz 计)之间姿态没有跳变
        let steps = (PIN_MOTION.as_secs_f32() * 120.) as usize;
        for pinned in [true, false] {
            for i in 0..steps {
                let a = pin_pose(pinned, i as f32 / steps as f32);
                let b = pin_pose(pinned, (i + 1) as f32 / steps as f32);
                assert!((a.shift - b.shift).abs() < 1., "shift at step {i}");
                assert!((a.tilt - b.tilt).abs() < 0.1, "tilt at step {i}");
                assert!((a.scale - b.scale).abs() < 0.03, "scale at step {i}");
            }
        }
    }

    #[test]
    fn pin_pose_takes_accent_color_at_impact() {
        // 扎到底之前保持正文色,扎到底时图钉位于最低点
        assert!(!pin_pose(true, 0.59).accent);
        let impact = pin_pose(true, 0.6);
        assert!(impact.accent);
        assert!((impact.shift - 1.5).abs() < 1e-4);
    }

    #[test]
    fn cmd_w_does_not_hide() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("cmd_w");
        let (view, cx) = harness(cx, &dir);
        cx.simulate_keystrokes("cmd-w");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 0));
    }

    #[test]
    fn settings_is_view_state_escape_hides_when_enabled() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("settings_pane");
        let (view, cx) = harness(cx, &dir);
        set_hide_on_escape(cx, true);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.open_settings(window, cx));
        });
        cx.update(|_, cx| assert!(view.read(cx).settings.is_some()));
        // 设置只是编辑器区域的内容,开启 Escape 隐藏后 Escape 直接隐藏窗口
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 1));
    }

    #[test]
    fn wake_with_settings_open_keeps_escape_working() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("settings_wake");
        let (view, cx) = harness(cx, &dir);
        set_hide_on_escape(cx, true);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.open_settings(window, cx));
        });
        // 设置打开时 Escape 隐藏,设置作为视图状态保留
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 1));
        // 唤起时 show_window 聚焦当前面板
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.focus_active(window, cx));
        });
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).hide_requests, 2));
    }

    #[test]
    fn clicking_current_note_exits_settings() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("settings_back");
        let (view, cx) = harness(cx, &dir);
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.open_settings(window, cx));
        });
        cx.update(|_, cx| assert!(view.read(cx).settings.is_some()));
        // 设置打开时点当前笔记,回到编辑器且正文仍是该笔记
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.open_note(&id, window, cx));
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.settings.is_none());
            assert_eq!(this.current.as_deref(), Some(id.as_str()));
        });
    }

    #[test]
    fn delete_note_moves_to_trash() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("delete_note");
        let (view, cx) = harness(cx, &dir);
        cx.dispatch_action(NewNote);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.list_focus.focus(window, cx));
        });
        let removed = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        // 确认按钮走的就是 delete_note
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.delete_note(&removed, window, cx));
        });
        assert!(!dir.join(format!("{removed}.md")).exists());
        assert!(dir.join(".trash").join(format!("{removed}.md")).exists());
        cx.update(|_, cx| assert_eq!(view.read(cx).notes.len(), 1));
    }

    #[test]
    fn archive_toggle_writes_front_matter() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("archive_toggle");
        let (view, cx) = harness(cx, &dir);
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&id, cx));
        });
        cx.update(|_, cx| assert!(view.read(cx).note(&id).unwrap().archived));
        assert!(note_files(&dir)[0].1.contains("archived: true"));
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&id, cx));
        });
        cx.update(|_, cx| assert!(!view.read(cx).note(&id).unwrap().archived));
        assert!(note_files(&dir)[0].1.contains("archived: false"));
    }

    #[test]
    fn archived_note_is_readonly() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("archived_readonly");
        let (view, cx) = harness(cx, &dir);
        set_editor(&view, cx, "archived body");
        cx.update(|_, cx| {
            view.update(cx, |this, _| this.dirty = false);
        });
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&id, cx));
        });
        // disabled 由 Editor 元素渲染时写回状态
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|_, cx| {
            assert!(!view.read(cx).editor.read(cx).is_editable());
        });
        cx.simulate_input("no edits");
        assert_eq!(editor_value(&view, cx), "archived body");
        // 归档笔记不允许改名
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.begin_rename(window, cx));
        });
        cx.update(|_, cx| assert!(view.read(cx).renaming.is_none()));
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&id, cx));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|_, cx| {
            assert!(view.read(cx).editor.read(cx).is_editable());
        });
    }

    #[test]
    fn archived_note_deletes_without_dialog() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("archived_delete");
        let (view, cx) = harness(cx, &dir);
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&id, cx));
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.request_delete(&id, window, cx));
        });
        assert!(dir.join(".trash").join(format!("{id}.md")).exists());
        cx.update(|window, cx| assert!(!window.has_active_dialog(cx)));
        cx.update(|_, cx| assert!(view.read(cx).notes.iter().all(|n| n.id != id)));
    }

    #[test]
    fn active_note_delete_opens_dialog() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("active_delete_dialog");
        let (view, cx) = harness(cx, &dir);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.list_focus.focus(window, cx));
        });
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.dispatch_action(DeleteNote);
        cx.update(|window, cx| assert!(window.has_active_dialog(cx)));
        // 确认前笔记不动
        assert!(dir.join(format!("{id}.md")).exists());
        cx.update(|_, cx| assert!(view.read(cx).note(&id).is_some()));
        cx.update(|window, cx| window.close_all_dialogs(cx));
    }

    #[test]
    fn archived_section_expand_collapse() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("archived_section");
        let (view, cx) = harness(cx, &dir);
        let id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.dispatch_action(NewNote);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&id, cx));
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(!this.show_archived);
            assert_eq!(this.notes.iter().filter(|n| n.archived).count(), 1);
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archived_section(cx));
        });
        cx.update(|_, cx| {
            assert!(view.read(cx).show_archived);
            view.update(cx, |this, cx| this.toggle_archived_section(cx));
            assert!(!view.read(cx).show_archived);
        });
    }

    #[test]
    fn hover_follows_row_after_delete() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("hover_after_delete");
        let (view, cx) = harness(cx, &dir);
        // B 创建在后,按最后编辑排序排在最上面一行
        let note_a = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.dispatch_action(NewNote);
        let note_b = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let point = cx.update(|_, cx| {
            let this = view.read(cx);
            assert_eq!(
                this.notes.first().map(|n| n.id.as_str()),
                Some(note_b.as_str())
            );
            let (_, bounds) = this
                .row_bounds
                .iter()
                .find(|(id, _)| matches!(id, Some(RowTarget::Note(nid)) if nid == &note_b))
                .expect("note b row bounds");
            bounds.center()
        });
        cx.simulate_mouse_move(point, None, Modifiers::none());
        cx.cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).hovered_row,
                Some(RowTarget::Note(note_b.clone()))
            )
        });
        // 删除 B 后鼠标保持不动,A 上移进入鼠标下方
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.delete_note(&note_b, window, cx));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).hovered_row,
                Some(RowTarget::Note(note_a.clone()))
            )
        });
    }

    #[test]
    fn hover_follows_row_after_archive_click() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("hover_after_archive_click");
        let (view, cx) = harness(cx, &dir);
        let note_a = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.dispatch_action(NewNote);
        let note_b = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let (b_center, b_bounds) = cx.update(|_, cx| {
            let this = view.read(cx);
            let (_, bounds) = this
                .row_bounds
                .iter()
                .find(|(id, _)| matches!(id, Some(RowTarget::Note(nid)) if nid == &note_b))
                .expect("note b bounds");
            (bounds.center(), *bounds)
        });
        cx.simulate_mouse_move(b_center, None, Modifiers::none());
        cx.cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).hovered_row,
                Some(RowTarget::Note(note_b.clone()))
            );
        });

        // 模拟点击 B 最右侧的归档按钮位置
        let archive_pt = gpui_kit::point(
            b_bounds.right() - gpui_kit::px(23.),
            b_bounds.center().y,
        );
        cx.simulate_mouse_move(archive_pt, None, Modifiers::none());
        cx.cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        // 订阅通知发生在点击之前:
        // 第 1 次通知来自 toggle_archive;
        // 第 2 次通知必须由归档后的 prepaint -> reconcile_hovered_row 推迟触发,确保下一帧画出按钮
        let notified = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let notified_c = notified.clone();
        let _sub = cx.update(|_, cx| {
            cx.observe(&view, move |_, _| {
                notified_c.set(notified_c.get() + 1);
            })
        });
        cx.simulate_mouse_down(archive_pt, gpui_kit::MouseButton::Left, Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.cx.run_until_parked();

        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.note(&note_b).unwrap().archived);
            assert_eq!(this.hovered_row, Some(RowTarget::Note(note_a.clone())));
            assert!(
                notified.get() >= 2,
                "expected toggle_archive and reconcile_hovered_row to both notify, got {}",
                notified.get()
            );
        });
    }

    #[test]
    fn delete_line() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("delete_line");
        let (view, cx) = harness(cx, &dir);
        set_editor(&view, cx, "one\ntwo\nthree");
        set_cursor(&view, cx, 4);
        cx.dispatch_action(DeleteLine);
        assert_eq!(editor_value(&view, cx), "one\nthree");
    }

    #[test]
    fn duplicate_line() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("duplicate_line");
        let (view, cx) = harness(cx, &dir);
        set_editor(&view, cx, "one\ntwo\nthree");
        set_cursor(&view, cx, 4);
        cx.dispatch_action(DuplicateLine);
        assert_eq!(editor_value(&view, cx), "one\ntwo\ntwo\nthree");
    }

    #[test]
    fn smart_cut_copies_line() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("smart_cut");
        let (view, cx) = harness(cx, &dir);
        set_editor(&view, cx, "one\ntwo\nthree");
        set_cursor(&view, cx, 4);
        cx.dispatch_action(SmartCut);
        assert_eq!(editor_value(&view, cx), "one\nthree");
        let item = cx.read_from_clipboard().expect("clipboard item");
        assert_eq!(item.text(), Some("two\n".to_string()));
        // 剪切最后一行连带删掉上一行的换行符
        set_editor(&view, cx, "one\ntwo");
        set_cursor(&view, cx, 5);
        cx.dispatch_action(SmartCut);
        assert_eq!(editor_value(&view, cx), "one");
        let item = cx.read_from_clipboard().expect("clipboard item");
        assert_eq!(item.text(), Some("two\n".to_string()));
    }

    #[test]
    fn smart_copy_copies_line() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("smart_copy");
        let (view, cx) = harness(cx, &dir);
        set_editor(&view, cx, "one\ntwo\nthree");
        set_cursor(&view, cx, 4);
        cx.dispatch_action(SmartCopy);
        // 正文不动,剪贴板拿到整行
        assert_eq!(editor_value(&view, cx), "one\ntwo\nthree");
        let item = cx.read_from_clipboard().expect("clipboard item");
        assert_eq!(item.text(), Some("two\n".to_string()));
        // 最后一行没有换行符也补一个
        set_cursor(&view, cx, 10);
        cx.dispatch_action(SmartCopy);
        let item = cx.read_from_clipboard().expect("clipboard item");
        assert_eq!(item.text(), Some("three\n".to_string()));
        // 有选区时按选区复制
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.editor
                    .update(cx, |s, cx| s.set_selected_range(4..7, cx));
            })
        });
        cx.dispatch_action(SmartCopy);
        let item = cx.read_from_clipboard().expect("clipboard item");
        assert_eq!(item.text(), Some("two".to_string()));
    }

    #[test]
    fn line_paste_inserts_above_current_line() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("line_paste");
        let (view, cx) = harness(cx, &dir);
        set_editor(&view, cx, "one\ntwo\nthree");
        set_cursor(&view, cx, 4);
        cx.dispatch_action(SmartCopy);
        // 光标移到第三行中间,粘贴的整行插到该行上方,光标列保持不变
        set_cursor(&view, cx, 10);
        cx.dispatch_action(SmartPaste);
        assert_eq!(editor_value(&view, cx), "one\ntwo\ntwo\nthree");
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.editor.update(cx, |s, _| assert_eq!(s.cursor(), 14));
            })
        });
        // 有选区时走普通粘贴:选区内容被替换
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.editor
                    .update(cx, |s, cx| s.set_selected_range(0..3, cx));
            })
        });
        cx.dispatch_action(SmartPaste);
        assert_eq!(editor_value(&view, cx), "two\n\ntwo\ntwo\nthree");
    }

    fn type_search(view: &Entity<RootView>, cx: &mut VisualTestContext, text: &str) {
        cx.update(|window, cx| {
            let focus = view.read(cx).search_input.read(cx).focus_handle(cx).clone();
            focus.focus(window, cx);
        });
        cx.simulate_input(text);
        cx.cx.run_until_parked();
    }

    #[test]
    fn search_filters_by_title_and_body() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("search");
        let (view, cx) = harness(cx, &dir);
        let note_a = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.dispatch_action(NewNote);
        let note_b = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        // A 标题命中 needle,B 正文命中 special
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                let store = &this.store;
                let note = this
                    .notes
                    .iter_mut()
                    .find(|n| n.id == note_a)
                    .expect("note a");
                store.rename(note, "Foo needle title");
            });
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.focus_editor(window, cx));
        });
        cx.simulate_input("special body");
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.cx.run_until_parked();

        type_search(&view, cx, "needle");
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.note_matches(&note_a));
            assert!(!this.note_matches(&note_b));
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.clear_search(window, cx));
        });
        type_search(&view, cx, "special");
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(!this.note_matches(&note_a));
            assert!(this.note_matches(&note_b));
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.clear_search(window, cx));
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.search_query.is_empty());
            assert!(this.note_matches(&note_a) && this.note_matches(&note_b));
        });
    }

    #[test]
    fn move_line_up_and_down() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("move_line");
        let (view, cx) = harness(cx, &dir);
        set_editor(&view, cx, "one\ntwo\nthree");
        set_cursor(&view, cx, 4);
        cx.dispatch_action(MoveLineDown);
        assert_eq!(editor_value(&view, cx), "one\nthree\ntwo");
        set_cursor(&view, cx, 10);
        cx.dispatch_action(MoveLineUp);
        assert_eq!(editor_value(&view, cx), "one\ntwo\nthree");
    }

    #[test]
    fn ctrl_d_deletes_character_after_cursor() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("ctrl_d_delete");
        let (view, cx) = harness(cx, &dir);
        set_editor(&view, cx, "abcd");
        set_cursor(&view, cx, 1);
        cx.simulate_keystrokes("ctrl-d");
        assert_eq!(editor_value(&view, cx), "acd");
    }

    #[test]
    fn folder_archive_moves_note_to_top_level_and_clears_pin() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("folder_archive_top");
        let (view, cx) = harness(cx, &dir);
        let fid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                this.folders[0].id.clone()
            })
        });
        let nid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_note_in_folder(&fid, window, cx);
                this.current.clone().unwrap()
            })
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.toggle_note_pin(&nid, cx);
                assert_eq!(
                    this.pinned_in_folder.get(&fid),
                    Some(&vec![nid.clone()])
                );
                assert!(this.pinned_top.is_empty());
            });
        });
        // 归档前写入未落盘内容,验证 flush_save 后再移动路径
        set_editor(&view, cx, "dirty before archive");
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.dirty = true;
                this.toggle_archive(&nid, cx);
            });
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            let note = this.note(&nid).unwrap();
            assert!(note.archived);
            assert!(note.folder_id.is_none());
            assert_eq!(note.path, dir.join(format!("{nid}.md")));
            assert!(this.pinned_in_folder.is_empty());
            assert!(this.pinned_top.is_empty());
            assert!(this.store.body(note).contains("dirty before archive"));
        });
        // 取消归档后仍留在顶层且不恢复置顶
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&nid, cx));
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            let note = this.note(&nid).unwrap();
            assert!(!note.archived);
            assert!(note.folder_id.is_none());
            assert!(this.pinned_top.is_empty());
            assert!(this.pinned_in_folder.is_empty());
        });
    }

    #[test]
    fn folder_pin_and_inner_note_pin_are_independent() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("folder_pin_independent");
        let (view, cx) = harness(cx, &dir);
        let top_note = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        let fid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                this.folders[0].id.clone()
            })
        });
        let (n1, n2) = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_note_in_folder(&fid, window, cx);
                let a = this.current.clone().unwrap();
                this.create_note_in_folder(&fid, window, cx);
                let b = this.current.clone().unwrap();
                let store = &this.store;
                store.rename(this.notes.iter_mut().find(|n| n.id == a).unwrap(), "Alpha");
                store.rename(this.notes.iter_mut().find(|n| n.id == b).unwrap(), "Beta");
                this.set_sort(SortMode::Title, cx);
                (a, b)
            })
        });
        // 置顶 n2 只影响文件夹内部顺序,不置顶文件夹
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.toggle_note_pin(&n2, cx);
                let inner: Vec<&str> = this
                    .sorted_folder_notes(&fid)
                    .iter()
                    .map(|n| n.id.as_str())
                    .collect();
                assert_eq!(inner, [n2.as_str(), n1.as_str()]);
                assert!(!this.is_folder_pinned(&fid));
                assert!(this.pinned_top.is_empty());
            });
        });
        // 顶层混合置顶顺序:先钉 top_note,再钉 folder -> folder 在前
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.toggle_note_pin(&top_note, cx);
                this.toggle_folder_pin(&fid, cx);
                assert_eq!(
                    this.sorted_top_items(),
                    vec![
                        RowTarget::Folder(fid.clone()),
                        RowTarget::Note(top_note.clone()),
                    ]
                );
                // 取消文件夹置顶后,内部笔记仍保持置顶
                this.toggle_folder_pin(&fid, cx);
                assert_eq!(
                    this.pinned_in_folder.get(&fid),
                    Some(&vec![n2.clone()])
                );
            });
        });
    }

    #[test]
    fn moving_pinned_note_carries_pin_to_target() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("folder_move_pin");
        let (view, cx) = harness(cx, &dir);
        let top_note = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        let (f1, f2) = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                let a = this.folders[0].id.clone();
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                let b = this
                    .folders
                    .iter()
                    .find(|f| f.id != a)
                    .unwrap()
                    .id
                    .clone();
                (a, b)
            })
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.toggle_note_pin(&top_note, cx);
                assert_eq!(this.pinned_top, [top_note.clone()]);
                this.move_note_to_folder(&top_note, Some(&f1), cx);
                assert!(this.pinned_top.is_empty());
                assert_eq!(this.pinned_in_folder.get(&f1), Some(&vec![top_note.clone()]));
                this.move_note_to_folder(&top_note, Some(&f2), cx);
                assert!(!this.pinned_in_folder.contains_key(&f1));
                assert_eq!(this.pinned_in_folder.get(&f2), Some(&vec![top_note.clone()]));
                this.move_note_to_folder(&top_note, None, cx);
                assert!(!this.pinned_in_folder.contains_key(&f2));
                assert_eq!(this.pinned_top, [top_note.clone()]);
            });
        });
    }

    #[test]
    fn delete_folder_dissolve_and_delete_all() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("folder_delete_modes");
        let (view, cx) = harness(cx, &dir);
        let fid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                this.folders[0].id.clone()
            })
        });
        let nid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_note_in_folder(&fid, window, cx);
                let id = this.current.clone().unwrap();
                this.toggle_note_pin(&id, cx);
                id
            })
        });
        // 解散文件夹:笔记移到顶层且延续置顶,current 保持不变
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.delete_folder(&fid, false, window, cx);
            });
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.folders.is_empty());
            assert_eq!(this.current.as_deref(), Some(nid.as_str()));
            assert!(this.note(&nid).unwrap().folder_id.is_none());
            assert_eq!(this.pinned_top, [nid.clone()]);
        });

        // 删除全部:文件夹与内部笔记一并移入 .trash,并切换到其他笔记
        let fid2 = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                this.folders[0].id.clone()
            })
        });
        let nid2 = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_note_in_folder(&fid2, window, cx);
                this.current.clone().unwrap()
            })
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.delete_folder(&fid2, true, window, cx);
            });
        });
        assert!(dir.join(".trash").join(format!("{nid2}.md")).exists());
        assert!(dir.join(".trash").join(&fid2).exists());
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.folders.is_empty());
            assert!(this.note(&nid2).is_none());
            assert!(this.current.is_some());
        });
    }

    #[test]
    fn search_temporarily_expands_collapsed_folder_without_persisting() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("folder_search_expand");
        let (view, cx) = harness(cx, &dir);
        let fid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                let id = this.folders[0].id.clone();
                let store = &this.store;
                store.rename_folder(this.folders.iter_mut().find(|f| f.id == id).unwrap(), "Secret");
                id
            })
        });
        let nid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_note_in_folder(&fid, window, cx);
                let id = this.current.clone().unwrap();
                let store = &this.store;
                store.rename(this.notes.iter_mut().find(|n| n.id == id).unwrap(), "HiddenNote");
                this.toggle_folder_collapsed(&fid, cx);
                id
            })
        });
        cx.update(|_, cx| assert!(view.read(cx).collapsed_folders.contains(&fid)));
        type_search(&view, cx, "Hidden");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.note_matches(&nid));
            // 持久化的 collapsed_folders 不被搜索改写
            assert!(this.collapsed_folders.contains(&fid));
        });
        let saved = Config::load_from(&dir.join("config.toml"));
        assert!(saved.collapsed_folders.contains(&fid));
    }

    #[test]
    fn keyboard_rename_and_delete_target_selected_folder() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("folder_keyboard_target");
        let (view, cx) = harness(cx, &dir);
        let note_id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        let fid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                let id = this.folders[0].id.clone();
                this.selected_row = Some(RowTarget::Folder(id.clone()));
                this.list_focus.focus(window, cx);
                id
            })
        });
        // 文件夹只通过右键菜单改名,Enter 不进入文件夹改名,也不改动背后的 current 笔记
        cx.dispatch_action(RenameNote);
        cx.cx.run_until_parked();
        cx.update(|_, cx| {
            assert!(view.read(cx).renaming.is_none());
        });
        // 通过右键菜单入口触发文件夹改名
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.begin_rename_target(RowTarget::Folder(fid.clone()), window, cx);
            });
            window.draw(cx).clear(cx);
        });
        cx.cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).renaming,
                Some(RowTarget::Folder(fid.clone()))
            );
        });
        cx.simulate_input("RenamedFolder");
        cx.simulate_keystrokes("enter");
        cx.cx.run_until_parked();
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert_eq!(this.folder(&fid).unwrap().title, "RenamedFolder");
            assert_eq!(this.note(&note_id).unwrap().title, "Untitled");
        });
        // 双击文件夹行不进入改名
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let folder_center = cx.update(|_, cx| {
            view.read(cx)
                .row_bounds
                .iter()
                .find(|(id, _)| matches!(id, Some(RowTarget::Folder(f)) if f == &fid))
                .expect("folder bounds")
                .1
                .center()
        });
        cx.simulate_click(folder_center, Modifiers::none());
        cx.simulate_click(folder_center, Modifiers::none());
        cx.cx.run_until_parked();
        cx.update(|_, cx| {
            assert!(view.read(cx).renaming.is_none());
        });
        // 空文件夹按 Cmd+Backspace 同样弹出确认框,确认前文件夹与 current 笔记均保留
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.selected_row = Some(RowTarget::Folder(fid.clone()));
                this.list_focus.focus(window, cx);
            });
        });
        cx.dispatch_action(DeleteNote);
        cx.update(|window, cx| {
            assert!(window.has_active_dialog(cx));
            let this = view.read(cx);
            assert!(this.folder(&fid).is_some());
            assert!(this.note(&note_id).is_some());
            window.close_all_dialogs(cx);
        });
        // 确认删除后文件夹移除,current 笔记不受影响
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.delete_folder(&fid, false, window, cx);
            });
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert!(this.folders.is_empty());
            assert!(this.note(&note_id).is_some());
        });
        // 非空文件夹按 Cmd+Backspace 弹出确认框
        let fid2 = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                let id = this.folders[0].id.clone();
                this.create_note_in_folder(&id, window, cx);
                this.selected_row = Some(RowTarget::Folder(id.clone()));
                this.list_focus.focus(window, cx);
                id
            })
        });
        cx.dispatch_action(DeleteNote);
        cx.update(|window, cx| {
            assert!(window.has_active_dialog(cx));
            assert!(view.read(cx).folder(&fid2).is_some());
            window.close_all_dialogs(cx);
        });
    }

    #[test]
    fn editing_note_updates_folder_modified_sort_order() {
        let cx = &mut TestAppContext::single();
        let dir = notes_dir("folder_modified_sort");
        let (view, cx) = harness(cx, &dir);
        let top_note = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        let fid = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.create_folder(window, cx);
                this.cancel_rename(window, cx);
                let id = this.folders[0].id.clone();
                this.create_note_in_folder(&id, window, cx);
                // 把顶层笔记时间设到更晚,确认它先排在前面
                let later = chrono::Local::now() + chrono::Duration::seconds(10);
                this.notes
                    .iter_mut()
                    .find(|n| n.id == top_note)
                    .unwrap()
                    .modified = later;
                this.sort_all();
                id
            })
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert_eq!(this.sorted_top_items()[0], RowTarget::Note(top_note.clone()));
        });
        // 保存文件夹内笔记时,将其 modified 推进到比顶层笔记更晚
        let inner_id = cx.update(|_, cx| view.read(cx).current.clone().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                let newer = chrono::Local::now() + chrono::Duration::seconds(20);
                this.notes
                    .iter_mut()
                    .find(|n| n.id == inner_id)
                    .unwrap()
                    .modified = newer;
                this.sort_all();
            });
        });
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert_eq!(this.sorted_top_items()[0], RowTarget::Folder(fid));
        });
    }
}
