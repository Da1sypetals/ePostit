use gpui_kit::*;

gpui_kit::actions!(
    epostit,
    [
        HandleEscape,
        NewNote,
        QuitApp,
        ToggleSidebar,
        TogglePin,
        BlockWindowClose,
        RenameNote,
        DeleteNote,
        SmartCut,
        SmartCopy,
        SmartPaste,
        DeleteLine,
        DuplicateLine,
        MoveLineUp,
        MoveLineDown,
    ]
);

pub const APP_CONTEXT: &str = "Epostit";
pub const LIST_CONTEXT: &str = "NoteList";

/// 应用自身上下文加上列表/菜单的上下文。编辑器 Escape 由编辑器自身分层处理:
/// 先退出搜索、多光标等状态,无可退出状态时向上传播到 APP_CONTEXT
const CONTEXTS: [&str; 3] = [APP_CONTEXT, LIST_CONTEXT, "List"];

pub fn bind(cx: &mut App) {
    for ctx in CONTEXTS {
        cx.bind_keys([
            KeyBinding::new("escape", HandleEscape, Some(ctx)),
            KeyBinding::new("cmd-q", QuitApp, Some(ctx)),
        ]);
    }
    // 在 Input 上下文覆盖编辑器默认绑定(后注册生效)
    cx.bind_keys([
        KeyBinding::new("cmd-x", SmartCut, Some("Input")),
        KeyBinding::new("cmd-c", SmartCopy, Some("Input")),
        KeyBinding::new("cmd-v", SmartPaste, Some("Input")),
        KeyBinding::new("cmd-shift-k", DeleteLine, Some("Input")),
        KeyBinding::new("cmd-shift-d", DuplicateLine, Some("Input")),
        KeyBinding::new("alt-up", MoveLineUp, Some("Input")),
        KeyBinding::new("alt-down", MoveLineDown, Some("Input")),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-d", gpui_kit::base::input::Delete, Some("Input")),
    ]);
    // 侧栏列表焦点下的动作
    cx.bind_keys([
        KeyBinding::new("enter", RenameNote, Some(LIST_CONTEXT)),
        KeyBinding::new("cmd-backspace", DeleteNote, Some(LIST_CONTEXT)),
    ]);
    cx.bind_keys([KeyBinding::new("cmd-b", ToggleSidebar, Some(APP_CONTEXT))]);
    cx.bind_keys([KeyBinding::new("cmd-p", TogglePin, Some(APP_CONTEXT))]);
    // 关闭窗口的快捷键在本应用内没有对应动作,绑定后按键被消费掉,
    // 不再落到系统的关闭菜单项
    cx.bind_keys([KeyBinding::new("cmd-w", BlockWindowClose, None)]);
}
