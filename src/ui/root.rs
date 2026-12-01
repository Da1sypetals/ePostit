use super::settings::SettingsView;
use crate::config::{Config, SortMode};
use crate::keymap::*;
use crate::store::{Note, Store};
use chrono::{DateTime, Local};
use gpui_kit::base::IndexPath;
use gpui_kit::base::input::{InputBaseState, InputModeKind, Paste};
use gpui_kit::component::Sizable;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::input::{
    AnyInputState, Editor, EditorState, Input, InputEvent, InputState,
};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme, Icon, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cmp::Ordering;
use std::collections::HashSet;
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
const RAIL_WIDTH: f32 = 48.;
const TOOLTIP_DELAY: Duration = Duration::from_secs(1);
const PIN_MOTION: Duration = Duration::from_millis(460);

pub struct RootView {
    list_focus: FocusHandle,
    store: Store,
    notes: Vec<Note>,
    current: Option<String>,
    editor: Entity<EditorState>,
    sort: Entity<SelectState<Vec<SharedString>>>,
    sort_mode: SortMode,
    collapsed: bool,
    pinned: bool,
    // 最近一次钉住或解除的时刻,Pin 按钮动效的进度由它计算
    pin_motion_start: Option<Instant>,
    // 置顶的笔记 id,最近的在前;置顶条目排在列表最上面
    pinned_notes: Vec<String>,
    renaming: Option<String>,
    rename_input: Option<Entity<InputState>>,
    show_archived: bool,
    hovered_row: Option<String>,
    row_bounds: Vec<(Option<String>, Bounds<Pixels>)>,
    search_input: Entity<InputState>,
    search_query: String,
    search_matches: HashSet<String>,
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
            notes: Vec::new(),
            current: None,
            editor,
            sort,
            sort_mode: cx.global::<Config>().sort,
            collapsed: cx.global::<Config>().sidebar_collapsed,
            pinned: false,
            pin_motion_start: None,
            pinned_notes: Vec::new(),
            renaming: None,
            rename_input: None,
            show_archived: false,
            hovered_row: None,
            row_bounds: Vec::new(),
            search_input,
            search_query: String::new(),
            search_matches: HashSet::new(),
            copied_line: None,
            settings: None,
            dirty: false,
            save_gen: 0,
            hide_requests: 0,
            _subscriptions: subscriptions,
        };
        this.notes = this.store.scan();
        // 恢复上次的置顶顺序,文件已删除或已归档的条目不再参与置顶
        let saved_pins = cx.global::<Config>().pinned_notes.clone();
        this.pinned_notes = saved_pins
            .iter()
            .filter(|id| {
                this.notes
                    .iter()
                    .any(|n| &n.id == *id && !n.archived)
            })
            .cloned()
            .collect();
        if this.pinned_notes != saved_pins {
            this.persist_pinned(cx);
        }
        this.sort_notes();
        let first = this.notes.first().map(|n| n.id.clone());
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

    /// 窗口失焦时立即保存当前笔记,窗口正常保持显示
    fn on_activation_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() {
            self.flush_save(cx);
        }
    }

    fn note(&self, id: &str) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    /// 置顶的笔记排在其余笔记前面,置顶之间按钉住的先后排序,最近的在前
    fn sort_notes(&mut self) {
        let mode = self.sort_mode;
        let pinned = self.pinned_notes.clone();
        let rank = |id: &str| pinned.iter().position(|p| p == id);
        self.notes.sort_by(|a, b| match (rank(&a.id), rank(&b.id)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => match mode {
                SortMode::LastEdited => b.modified.cmp(&a.modified),
                SortMode::Created => b.created.cmp(&a.created),
                SortMode::Title => a.title.cmp(&b.title),
            },
        });
    }

    /// 切换笔记:先保存当前,再载入目标正文;设置面板随之退出,
    /// 点的就是当前笔记时同样退出面板回到编辑器
    fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() {
            self.focus_editor(window, cx);
        }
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

    pub fn create_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() {
            self.focus_editor(window, cx);
        }
        self.flush_save(cx);
        let note = self.store.create();
        let id = note.id.clone();
        self.notes.push(note);
        self.sort_notes();
        self.editor.update(cx, |s, cx| s.set_value("", window, cx));
        self.current = Some(id);
        self.dirty = false;
        self.focus_editor(window, cx);
        cx.notify();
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
        self.sort_notes();
        self.refresh_search_matches();
    }

    /// 搜索词变化时重算匹配集合:标题或正文命中即展示
    fn on_search_change(&mut self, cx: &mut Context<Self>) {
        self.search_query = self.search_input.read(cx).value().to_string();
        self.refresh_search_matches();
        cx.notify();
    }

    fn refresh_search_matches(&mut self) {
        self.search_matches.clear();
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
    }

    fn note_matches(&self, id: &str) -> bool {
        self.search_query.is_empty() || self.search_matches.contains(id)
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
        self.sort_notes();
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

    /// 笔记置顶:钉住后排到列表最上面,解除后回到排序中的原位置
    fn toggle_note_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self.pinned_notes.iter().position(|p| p == id) {
            self.pinned_notes.remove(pos);
        } else {
            self.pinned_notes.insert(0, id.to_string());
        }
        self.sort_notes();
        self.persist_pinned(cx);
        cx.notify();
    }

    /// 置顶列表写入配置,重启后按同样的顺序恢复
    fn persist_pinned(&self, cx: &mut Context<Self>) {
        let config = cx.global_mut::<Config>();
        config.pinned_notes = self.pinned_notes.clone();
        config.save();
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
        // 改名输入框仍在 NoteList 上下文里,提交时的 Enter 会再次命中
        // enter -> RenameNote 绑定,已在改名中时忽略
        if self.renaming.is_some() {
            return;
        }
        let Some(id) = self.current.clone() else {
            return;
        };
        if self.note(&id).is_some_and(|n| n.archived) {
            return;
        }
        let title = self.note(&id).expect("rename note").title.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        input.update(cx, |s, cx| s.select_all(window, cx));
        let focus = input.read(cx).focus_handle(cx).clone();
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        cx.subscribe_in(&input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_rename(window, cx);
            }
        })
        .detach();
        self.renaming = Some(id);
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
        let Some(id) = self.renaming.take() else {
            return;
        };
        let title = self
            .rename_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if !title.is_empty() {
            let store = &self.store;
            let note = self
                .notes
                .iter_mut()
                .find(|n| n.id == id)
                .expect("commit rename");
            store.rename(note, &title);
        }
        self.rename_input = None;
        self.sort_notes();
        self.refresh_search_matches();
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    /// 归档切换只改写 front matter;当前笔记被归档后编辑器锁定
    fn toggle_archive(&mut self, id: &str, cx: &mut Context<Self>) {
        let store = &self.store;
        let note = self
            .notes
            .iter_mut()
            .find(|n| n.id == id)
            .expect("archive note");
        let archived = !note.archived;
        store.set_archived(note, archived);
        // 归档条目进入归档区,不再参与置顶
        if archived {
            self.pinned_notes.retain(|p| p != id);
            self.sort_notes();
            self.persist_pinned(cx);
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
        if self.pinned_notes.iter().any(|p| p == id) {
            self.pinned_notes.retain(|p| p != id);
            self.persist_pinned(cx);
        }
        if self.renaming.as_deref() == Some(id) {
            self.renaming = None;
            self.rename_input = None;
        }
        if self.current.as_deref() == Some(id) {
            self.current = None;
            let next = self
                .notes
                .iter()
                .find(|n| !n.archived)
                .map(|n| n.id.clone());
            match next {
                Some(id) => self.open_note(&id, window, cx),
                None => self.create_note(window, cx),
            }
        }
        cx.notify();
    }

    fn toggle_archived_section(&mut self, cx: &mut Context<Self>) {
        self.show_archived = !self.show_archived;
        cx.notify();
    }

    /// 删除等布局变化让条目移到静止的鼠标下方时 on_hover 不会再派发,
    /// 每帧按 prepaint 拿到的子元素位置重算鼠标下的条目
    fn reconcile_hovered_row(
        &mut self,
        row_ids: &[Option<String>],
        bounds: &[Bounds<Pixels>],
        window: &Window,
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
            cx.notify();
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
    fn note_pin_button(&self, ix: usize, note_id: &str, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let pinned = self.pinned_notes.iter().any(|p| p == note_id);
        let icon = Icon::default()
            .data(PIN_SVG)
            .size_3p5()
            .text_color(if pinned {
                t.accent_foreground
            } else {
                t.foreground
            });
        let note_id = note_id.to_string();
        self.row_button_with(
            ("pin", ix),
            icon,
            if pinned { "Unpin" } else { "Pin" },
            move |this, _, cx| this.toggle_note_pin(&note_id, cx),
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

    fn render_note_row(
        &self,
        ix: usize,
        note: &Note,
        cx: &Context<Self>,
    ) -> impl IntoElement + 'static {
        let t = cx.theme();
        let id = note.id.clone();
        let archived = note.archived;
        let pinned = self.pinned_notes.iter().any(|p| p == &note.id);
        let hovered = self.hovered_row.as_deref() == Some(note.id.as_str());
        let selected = self.current.as_deref() == Some(note.id.as_str());
        let renaming = self.renaming.as_deref() == Some(note.id.as_str());
        let rename_input = self.rename_input.clone();
        let hover_id = id.clone();
        let archive_id = id.clone();
        let delete_id = id.clone();
        h_flex()
            .id(("note", ix))
            .relative()
            .px_4()
            .w_full()
            .h(px(54.))
            .flex_shrink_0()
            .items_center()
            .cursor_pointer()
            .when(selected, |this| this.bg(t.list_active))
            .when(!selected, |this| this.hover(|s| s.bg(t.list_hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.click_count >= 2 {
                        this.begin_rename(window, cx);
                    } else {
                        this.open_note(&id, window, cx);
                        this.list_focus.focus(window, cx);
                    }
                }),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let was = this.hovered_row.as_deref() == Some(hover_id.as_str());
                if *hovered != was {
                    this.hovered_row = hovered.then(|| hover_id.clone());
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
                                .gap_1()
                                .items_center()
                                .child(self.row_button(
                                    ("archive", ix),
                                    if archived { UNARCHIVE_SVG } else { ARCHIVE_SVG },
                                    if archived { "Unarchive" } else { "Archive" },
                                    move |this, _, cx| this.toggle_archive(&archive_id, cx),
                                    cx,
                                ))
                                .child(if archived {
                                    self.row_button(
                                        ("delete", ix),
                                        DELETE_SVG,
                                        "Delete",
                                        move |this, window, cx| {
                                            this.request_delete(&delete_id, window, cx)
                                        },
                                        cx,
                                    )
                                } else {
                                    self.note_pin_button(ix, &note.id, cx)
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

        let mut rows: Vec<AnyElement> = Vec::with_capacity(self.notes.len() + 2);
        let mut row_ids: Vec<Option<String>> = Vec::with_capacity(self.notes.len() + 2);
        for (ix, note) in self
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.archived && self.note_matches(&n.id))
        {
            row_ids.push(Some(note.id.clone()));
            rows.push(self.render_note_row(ix, note, &*cx).into_any_element());
        }
        let archived: Vec<_> = self
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.archived && self.note_matches(&n.id))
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
                for (ix, note) in archived {
                    row_ids.push(Some(note.id.clone()));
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
                                    .child(self.render_note_row(ix, note, &*cx).into_any_element()),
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
                if let Some(id) = this.current.clone() {
                    this.request_delete(&id, window, cx);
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
    use super::{PIN_MOTION, RootView, pin_pose};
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
        cx.update(|_, cx| assert_eq!(view.read(cx).pinned_notes, [id.clone()]));
        cx.update(|_, cx| {
            view.update(cx, |this, cx| this.toggle_archive(&id, cx));
        });
        cx.update(|_, cx| assert!(view.read(cx).pinned_notes.is_empty()));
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
        cx.update(|_, cx| assert!(view.read(cx).pinned_notes.is_empty()));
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
        assert_eq!(saved.pinned_notes, [id]);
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
            pinned_notes: vec![a.id.clone(), b.id.clone(), "missing".into()],
            ..Default::default()
        };
        config.save();

        let (view, cx) = harness_with(cx, &dir, Config::load_from(&config.path));
        cx.update(|_, cx| {
            let this = view.read(cx);
            assert_eq!(this.pinned_notes, [a.id.clone(), b.id.clone()]);
            let order: Vec<&str> = this.notes.iter().map(|n| n.id.as_str()).collect();
            assert_eq!(order, [a.id.as_str(), b.id.as_str()]);
        });
        // 清理后的列表写回配置
        let saved = Config::load_from(&config.path);
        assert_eq!(saved.pinned_notes, [a.id, b.id]);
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
                .find(|(id, _)| id.as_deref() == Some(note_b.as_str()))
                .expect("note b row bounds");
            bounds.center()
        });
        cx.simulate_mouse_move(point, None, Modifiers::none());
        cx.cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(view.read(cx).hovered_row.as_deref(), Some(note_b.as_str())));
        // 删除 B 后鼠标保持不动,A 上移进入鼠标下方
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.delete_note(&note_b, window, cx));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(view.read(cx).hovered_row.as_deref(), Some(note_a.as_str())));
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
}
