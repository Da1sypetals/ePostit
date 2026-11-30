mod applog;
mod config;
mod hotkey;
mod keymap;
mod login_item;
mod store;
mod theme;
mod tray;
mod ui;

use config::Config;
use gpui_kit::*;
use store::Store;
use ui::RootView;

/// 跨模块共享的应用状态
pub struct Shared {
    pub window: Option<AnyWindowHandle>,
    pub root: Option<WeakEntity<RootView>>,
}

impl Global for Shared {}

pub fn shared_root(cx: &App) -> Option<Entity<RootView>> {
    cx.global::<Shared>()
        .root
        .as_ref()
        .and_then(|r| r.upgrade())
}

/// 请求隐藏应用;headless 测试平台没有真实窗口可隐藏,只记录请求
pub fn request_hide(cx: &mut App) {
    applog::line("request_hide");
    if !cfg!(test) {
        cx.hide();
    }
}

/// 唤起并聚焦窗口:鼠标与窗口在同一块显示器时保持原位并排到最前,
/// 在不同显示器时把窗口居中到鼠标所在显示器并排到最前;
/// EPOSTIT_NO_ACTIVATE 下只把窗口排到最前,不激活应用
pub fn show_window(cx: &mut App) {
    let Some(handle) = cx.global::<Shared>().window else {
        return;
    };
    let _ = cx.update_window(handle, |_, window, cx| {
        if no_activate() {
            unhide_without_activation();
            order_window_front(window);
        } else {
            reposition_for_mouse_screen(window);
            activate_app();
            window.activate_window();
        }
        if let Some(root) = shared_root(cx) {
            root.update(cx, |r, cx| r.focus_active(window, cx));
        }
    });
}

/// 显示窗口并新建一条笔记
pub fn new_note(cx: &mut App) {
    let Some(handle) = cx.global::<Shared>().window else {
        return;
    };
    let _ = cx.update_window(handle, |_, window, cx| {
        if no_activate() {
            unhide_without_activation();
            order_window_front(window);
        } else {
            reposition_for_mouse_screen(window);
            activate_app();
            window.activate_window();
        }
        if let Some(root) = shared_root(cx) {
            root.update(cx, |r, cx| r.create_note(window, cx));
        }
    });
}

/// 在 Finder 中打开笔记目录
pub fn open_storage(cx: &mut App) {
    let dir = cx.global::<Config>().notes_dir.clone();
    std::process::Command::new("open")
        .arg(dir)
        .spawn()
        .expect("open notes dir");
}

/// 置顶:钉住时把窗口层级提到浮动层,解除时恢复普通层级。
/// 浮动层高于其他应用的全部普通窗口,窗口不会被旁边点击的窗口盖住
#[cfg(target_os = "macos")]
pub fn set_window_floating(window: &mut Window, floating: bool) {
    use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel, NSView};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let nsview: &NSView = unsafe { &*appkit.ns_view.as_ptr().cast::<NSView>() };
    if let Some(nswindow) = nsview.window() {
        nswindow.setLevel(if floating {
            NSFloatingWindowLevel
        } else {
            NSNormalWindowLevel
        });
    }
}

#[cfg(not(target_os = "macos"))]
pub fn set_window_floating(_: &mut Window, _: bool) {}

fn main() {
    enforce_single_instance();
    applog::init();
    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    app.run(|cx| {
        gpui_kit::init(cx);
        let config = Config::load();
        std::fs::create_dir_all(&config.notes_dir).expect("create notes dir");
        let store = Store::new(config.notes_dir.clone());
        cx.set_global(config.clone());
        theme::apply(cx);
        keymap::bind(cx);
        disable_titlebar_double_click();

        let (window, root) = gpui_kit::open_window(window_options(cx), cx, |window, cx| {
            hide_traffic_lights(window);
            persist_window_frame(window);
            let view = cx.new(|cx| RootView::new(store, window, cx));
            // 窗口关闭请求一律拒绝:隐藏仅在开启 Escape 隐藏选项后由手动按下 Escape 触发
            window.on_window_should_close(cx, |_, _| false);
            view
        })
        .expect("open window");

        cx.set_global(Shared {
            window: Some(window),
            root: Some(root.downgrade()),
        });

        hotkey::install(cx, &config.hotkey);
        if !test_isolation() {
            tray::install(cx);
        }
        set_accessory();
        if !no_activate() && !start_hidden() {
            activate_app();
        }
    });
}

fn window_options(cx: &App) -> WindowOptions {
    // EPOSTIT_DISPLAY_ID:e2e 测试把窗口创建到指定显示器(不可见虚拟屏)
    let display_id = std::env::var("EPOSTIT_DISPLAY_ID")
        .ok()
        .map(|v| DisplayId::from(v.parse::<u64>().expect("EPOSTIT_DISPLAY_ID")));
    WindowOptions {
        display_id,
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            display_id,
            size(px(880.), px(560.)),
            cx,
        ))),
        focus: !no_activate() && !start_hidden(),
        show: !start_hidden(),
        titlebar: Some(TitlebarOptions {
            title: Some("ePostit".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_min_size: Some(size(px(600.), px(400.))),
        kind: WindowKind::Normal,
        is_movable: true,
        is_resizable: true,
        ..Default::default()
    }
}

/// 单实例:存在同 bundle id 的其他进程时激活它并退出,
/// 避免两个实例同时注册全局热键后各自 toggle 互相抵消
#[cfg(target_os = "macos")]
fn enforce_single_instance() {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
    if test_isolation() {
        return;
    }
    use objc2_foundation::NSBundle;
    let Some(bundle_id) = NSBundle::mainBundle().bundleIdentifier() else {
        return;
    };
    let me = NSRunningApplication::currentApplication().processIdentifier();
    for app in NSRunningApplication::runningApplicationsWithBundleIdentifier(&bundle_id).iter() {
        if app.processIdentifier() == me {
            continue;
        }
        app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
        std::process::exit(0);
    }
}

#[cfg(not(target_os = "macos"))]
fn enforce_single_instance() {}

/// 激活应用(菜单栏应用唤起窗口的强制激活路径);
/// 先同步 unhide:activateWithOptions 的解除隐藏异步生效,
/// 隐藏状态下执行的 makeKeyAndOrderFront 对窗口无效
#[cfg(target_os = "macos")]
pub fn activate_app() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationOptions, NSRunningApplication};
    let mtm = unsafe { MainThreadMarker::new_unchecked() };
    NSApplication::sharedApplication(mtm).unhide(None);
    NSRunningApplication::currentApplication().activateWithOptions(
        NSApplicationActivationOptions::ActivateAllWindows
            | NSApplicationActivationOptions::ActivateIgnoringOtherApps,
    );
    unsafe { set_front_process() };
}

/// Carbon SetFrontProcessWithOptions: 全局热键唤起的无 bundle 进程需要这条路径才能拿到前台
#[cfg(target_os = "macos")]
unsafe fn set_front_process() {
    #[repr(C)]
    struct ProcessSerialNumber {
        high_long_of_psn: u32,
        low_long_of_psn: u32,
    }
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn GetCurrentProcess(psn: *mut ProcessSerialNumber) -> i32;
        fn SetFrontProcessWithOptions(psn: *const ProcessSerialNumber, options: u32) -> i32;
    }
    // kSetFrontProcessCausedByUser: 以用户发起的语义把进程带到前台,
    // 否则系统会把焦点还给之前的前台应用,唤起后瞬间失焦又被自动隐藏
    const K_SET_FRONT_PROCESS_CAUSED_BY_USER: u32 = 2;
    let mut psn = ProcessSerialNumber {
        high_long_of_psn: 0,
        low_long_of_psn: 0,
    };
    unsafe {
        GetCurrentProcess(&mut psn);
        SetFrontProcessWithOptions(&psn, K_SET_FRONT_PROCESS_CAUSED_BY_USER);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn activate_app() {}

/// EPOSTIT_DATA_DIR:e2e 测试以独立数据目录运行第二实例,
/// 配置、笔记、日志与正式实例完全隔离
fn test_isolation() -> bool {
    std::env::var_os("EPOSTIT_DATA_DIR").is_some()
}

/// EPOSTIT_NO_ACTIVATE:唤起只把窗口排序到前,不激活应用,
/// e2e 测试期间不抢占用户前台焦点
fn no_activate() -> bool {
    std::env::var_os("EPOSTIT_NO_ACTIVATE").is_some()
}

/// EPOSTIT_START_HIDDEN:启动时窗口不显示、不激活,
/// 安装脚本用它拉起新实例,重启过程全程零画面
fn start_hidden() -> bool {
    std::env::var_os("EPOSTIT_START_HIDDEN").is_some()
}

/// 不激活应用地把窗口排到最前
#[cfg(target_os = "macos")]
fn order_window_front(window: &mut Window) {
    use objc2::msg_send;
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let nsview: &NSView = unsafe { &*appkit.ns_view.as_ptr().cast::<NSView>() };
    if let Some(nswindow) = nsview.window() {
        unsafe {
            let _: () = msg_send![&*nswindow, orderFrontRegardless];
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn order_window_front(_: &mut Window) {}

/// NSApplication.unhideWithoutActivation:解除隐藏状态但不取得前台
#[cfg(target_os = "macos")]
fn unhide_without_activation() {
    use objc2::{MainThreadMarker, msg_send};
    use objc2_app_kit::NSApplication;
    let mtm = unsafe { MainThreadMarker::new_unchecked() };
    let app = NSApplication::sharedApplication(mtm);
    unsafe {
        let _: () = msg_send![&app, unhideWithoutActivation];
    }
}

#[cfg(not(target_os = "macos"))]
fn unhide_without_activation() {}

/// NSWindow frame autosave:窗口位置跨启动保留,
/// setFrameAutosaveName 会就地应用已保存的位置;
/// 隔离模式跳过,autosave 域按 bundle id 共享,测试实例不能写入
#[cfg(target_os = "macos")]
fn persist_window_frame(window: &mut Window) {
    use objc2_app_kit::NSView;
    use objc2_foundation::NSString;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if test_isolation() {
        return;
    }
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let nsview: &NSView = unsafe { &*appkit.ns_view.as_ptr().cast::<NSView>() };
    if let Some(nswindow) = nsview.window() {
        nswindow.setFrameAutosaveName(&NSString::from_str("ePostitMain"));
    }
}

#[cfg(not(target_os = "macos"))]
fn persist_window_frame(_: &mut Window) {}

/// 隐藏窗口左上角的红绿灯按钮
#[cfg(target_os = "macos")]

fn hide_traffic_lights(window: &mut Window) {
    use objc2_app_kit::{NSView, NSWindowButton};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let nsview: &NSView = unsafe { &*appkit.ns_view.as_ptr().cast::<NSView>() };
    let Some(nswindow) = nsview.window() else {
        return;
    };
    for kind in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(button) = nswindow.standardWindowButton(kind) {
            button.setHidden(true);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn hide_traffic_lights(_: &mut Window) {}

/// 禁用标题栏双击放大:在本应用 defaults 域写 AppleActionOnDoubleClick = None,
/// 覆盖全局域设置,只对 ePostit 生效
#[cfg(target_os = "macos")]
fn disable_titlebar_double_click() {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let key = NSString::from_str("AppleActionOnDoubleClick");
        let value = NSString::from_str("None");
        let _: () = msg_send![&*defaults, setObject: &*value, forKey: &*key];
    }
}

#[cfg(not(target_os = "macos"))]
fn disable_titlebar_double_click() {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ScreenRect {
    frame: Rect,
    visible_frame: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn contains_half_open(self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    fn contains_closed(self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.width && y >= self.y && y <= self.y + self.height
    }

    fn intersection_area(self, other: Rect) -> f64 {
        let left = self.x.max(other.x);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = self.y.max(other.y);
        let top = (self.y + self.height).min(other.y + other.height);
        (right - left).max(0.0) * (top - bottom).max(0.0)
    }
}

fn screen_index_for_point(screens: &[ScreenRect], x: f64, y: f64) -> Option<usize> {
    screens
        .iter()
        .position(|s| s.frame.contains_half_open(x, y))
        .or_else(|| screens.iter().position(|s| s.frame.contains_closed(x, y)))
}

fn screen_index_for_window(screens: &[ScreenRect], window_frame: Rect) -> Option<usize> {
    screens
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.frame.intersection_area(window_frame)))
        .filter(|(_, area)| *area > 0.0)
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(i, _)| i)
}

/// 鼠标与窗口在同一显示器时返回 None,保持窗口原位;
/// 鼠标与窗口在不同显示器(或窗口不在任何显示器内)时返回鼠标所在显示器可见区域居中的原点
fn target_origin_for_mouse_screen(
    screens: &[ScreenRect],
    mouse: (f64, f64),
    window_frame: Rect,
) -> Option<(f64, f64)> {
    let mouse_idx = screen_index_for_point(screens, mouse.0, mouse.1)?;
    if screen_index_for_window(screens, window_frame) == Some(mouse_idx) {
        return None;
    }
    let vf = screens[mouse_idx].visible_frame;
    Some((
        vf.x + (vf.width - window_frame.width) / 2.0,
        vf.y + (vf.height - window_frame.height) / 2.0,
    ))
}

/// 鼠标与窗口不在同一显示器时,把窗口移动到鼠标所在显示器的可见区域中央;
/// 在同一显示器或找不到含鼠标的显示器时保持窗口原位
#[cfg(target_os = "macos")]
fn reposition_for_mouse_screen(window: &mut Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen, NSView};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let nsview: &NSView = unsafe { &*appkit.ns_view.as_ptr().cast::<NSView>() };
    let Some(nswindow) = nsview.window() else {
        return;
    };
    let mtm = unsafe { MainThreadMarker::new_unchecked() };
    let screens: Vec<ScreenRect> = NSScreen::screens(mtm)
        .iter()
        .map(|screen| {
            let f = screen.frame();
            let vf = screen.visibleFrame();
            ScreenRect {
                frame: Rect {
                    x: f.origin.x,
                    y: f.origin.y,
                    width: f.size.width,
                    height: f.size.height,
                },
                visible_frame: Rect {
                    x: vf.origin.x,
                    y: vf.origin.y,
                    width: vf.size.width,
                    height: vf.size.height,
                },
            }
        })
        .collect();
    let wf = nswindow.frame();
    let window_frame = Rect {
        x: wf.origin.x,
        y: wf.origin.y,
        width: wf.size.width,
        height: wf.size.height,
    };
    let mouse = NSEvent::mouseLocation();
    if let Some((x, y)) = target_origin_for_mouse_screen(&screens, (mouse.x, mouse.y), window_frame)
    {
        nswindow.setFrameOrigin(objc2_foundation::NSPoint::new(x, y));
    }
}

#[cfg(not(target_os = "macos"))]
fn reposition_for_mouse_screen(_: &mut Window) {}

/// 隐藏 Dock 图标,成为菜单栏常驻应用
#[cfg(target_os = "macos")]
fn set_accessory() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    let mtm = unsafe { MainThreadMarker::new_unchecked() };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
}

#[cfg(not(target_os = "macos"))]
fn set_accessory() {}

#[cfg(test)]
mod tests {
    use super::{Rect, ScreenRect, target_origin_for_mouse_screen};

    fn two_screens() -> [ScreenRect; 2] {
        [
            ScreenRect {
                frame: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1920.0,
                    height: 1080.0,
                },
                visible_frame: Rect {
                    x: 0.0,
                    y: 40.0,
                    width: 1920.0,
                    height: 1015.0,
                },
            },
            ScreenRect {
                frame: Rect {
                    x: 1920.0,
                    y: 0.0,
                    width: 2560.0,
                    height: 1440.0,
                },
                visible_frame: Rect {
                    x: 1920.0,
                    y: 0.0,
                    width: 2560.0,
                    height: 1415.0,
                },
            },
        ]
    }

    #[test]
    fn same_screen_keeps_window_position() {
        let screens = two_screens();
        let window = Rect {
            x: 100.0,
            y: 200.0,
            width: 880.0,
            height: 560.0,
        };
        assert_eq!(
            target_origin_for_mouse_screen(&screens, (1500.0, 500.0), window),
            None
        );
    }

    #[test]
    fn different_screen_centers_on_mouse_screen() {
        let screens = two_screens();
        let window = Rect {
            x: 100.0,
            y: 200.0,
            width: 880.0,
            height: 560.0,
        };
        let target = target_origin_for_mouse_screen(&screens, (2200.0, 700.0), window);
        assert_eq!(
            target,
            Some((1920.0 + (2560.0 - 880.0) / 2.0, (1415.0 - 560.0) / 2.0))
        );
    }

    #[test]
    fn straddling_window_uses_majority_screen() {
        let screens = two_screens();
        // 窗口跨两屏,主体(680px)在左屏,小部分(200px)在右屏
        let window = Rect {
            x: 1240.0,
            y: 200.0,
            width: 880.0,
            height: 560.0,
        };
        // 鼠标在左屏:与窗口主体同屏,保持原位
        assert_eq!(
            target_origin_for_mouse_screen(&screens, (500.0, 500.0), window),
            None
        );
        // 鼠标在右屏:与窗口主体不同屏,居中到右屏
        assert_eq!(
            target_origin_for_mouse_screen(&screens, (2500.0, 500.0), window),
            Some((1920.0 + (2560.0 - 880.0) / 2.0, (1415.0 - 560.0) / 2.0))
        );
    }

    #[test]
    fn offscreen_window_centers_on_mouse_screen() {
        let screens = two_screens();
        let window = Rect {
            x: -2000.0,
            y: 200.0,
            width: 880.0,
            height: 560.0,
        };
        let target = target_origin_for_mouse_screen(&screens, (500.0, 500.0), window);
        assert_eq!(
            target,
            Some(((1920.0 - 880.0) / 2.0, 40.0 + (1015.0 - 560.0) / 2.0))
        );
    }
}
