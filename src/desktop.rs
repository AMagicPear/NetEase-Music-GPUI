mod deep_link;
#[cfg(target_os = "macos")]
mod dock;
mod tray;

use anyhow::anyhow;
use gpui::*;
use tray_icon::TrayIcon;

use crate::playback::PlaybackController;
use crate::state::library::MusicLibrary;
use crate::ui::shell::MainWindow;

pub use deep_link::handle_open_urls;

pub const APP_NAME: &str = "网易云音乐";
pub const APP_ID: &str = "dev.netease-music-gpui";

/// 单实例子窗口槽位，统一由全局 `Desktop` 管理句柄生命周期。
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum ChildWindow {
    Login = 0,
    Collect = 1,
    Comment = 2,
}

/// Linux 由应用绘制标题栏；其他平台沿用 GPUI 默认的窗口装饰。
pub fn window_decorations() -> Option<WindowDecorations> {
    if cfg!(target_os = "linux") {
        Some(WindowDecorations::Client)
    } else {
        None
    }
}

/// 应用持有视图和托盘；窗口不可见时，播放 Entity 和页面状态仍然存活。
struct Desktop {
    window: AnyWindowHandle,
    view: Entity<MainWindow>,
    /// 网页唤起后台取回数据后要提交播放队列，需要控制器句柄。
    playback: Entity<PlaybackController>,
    /// 音乐库；收藏弹窗要显示歌单列表，需要读它。
    library: Entity<MusicLibrary>,
    bounds: WindowBounds,
    /// 单实例子窗口句柄表，下标与 [`ChildWindow`] 一一对应。
    child_windows: [Option<AnyWindowHandle>; 3],
    /// 异步打开中的子窗口标记，避免双击入口并发创建重复窗口。
    child_window_opening: [bool; 3],
    /// Linux 重建主窗口时的并发守卫。
    reopening: bool,
    _tray: Option<TrayIcon>,
    #[cfg(target_os = "macos")]
    _dock_subscriptions: Vec<Subscription>,
}

impl Global for Desktop {}

pub fn init(
    window: AnyWindowHandle,
    view: Entity<MainWindow>,
    playback: Entity<PlaybackController>,
    library: Entity<MusicLibrary>,
    cx: &mut App,
) {
    let bounds = window
        .update(cx, |_, window, _| window.window_bounds())
        .unwrap();
    cx.set_global(Desktop {
        window,
        view,
        playback: playback.clone(),
        library: library.clone(),
        bounds,
        child_windows: [None, None, None],
        child_window_opening: [false, false, false],
        reopening: false,
        _tray: None,
        #[cfg(target_os = "macos")]
        _dock_subscriptions: Vec::new(),
    });
    #[cfg(target_os = "macos")]
    {
        cx.global_mut::<Desktop>()._dock_subscriptions =
            dock::install_dock_menu(playback, library, cx);
    }
    // 托盘需要在原生事件循环启动后、GPUI 主线程上创建。
    cx.spawn(async |cx| {
        cx.update(|cx| match tray::create_tray(cx) {
            Ok(tray) => cx.global_mut::<Desktop>()._tray = Some(tray),
            Err(error) => log::warn!("系统托盘初始化失败：{error}"),
        });
    })
    .detach();
}

/// 音乐库 Entity；窗口创建后一直存在，收藏弹窗用它读歌单列表。
pub(crate) fn library(cx: &App) -> Option<Entity<MusicLibrary>> {
    Some(cx.try_global::<Desktop>()?.library.clone())
}

/// 播放控制器 Entity；网页唤起用它提交播放队列。
pub(crate) fn playback(cx: &App) -> Option<Entity<PlaybackController>> {
    Some(cx.try_global::<Desktop>()?.playback.clone())
}

/// 读取指定槽位的单实例子窗口句柄。
pub(crate) fn child_window(slot: ChildWindow, cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<Desktop>()?.child_windows[slot as usize]
}

/// 记录或清除指定槽位的单实例子窗口句柄。
pub(crate) fn set_child_window(slot: ChildWindow, window: Option<AnyWindowHandle>, cx: &mut App) {
    if cx.has_global::<Desktop>() {
        cx.global_mut::<Desktop>().child_windows[slot as usize] = window;
    }
}

pub(crate) fn is_child_window_opening(slot: ChildWindow, cx: &App) -> bool {
    cx.try_global::<Desktop>()
        .is_some_and(|desktop| desktop.child_window_opening[slot as usize])
}

pub(crate) fn set_child_window_opening(slot: ChildWindow, opening: bool, cx: &mut App) {
    if cx.has_global::<Desktop>() {
        cx.global_mut::<Desktop>().child_window_opening[slot as usize] = opening;
    }
}

/// GPUI 0.3.8 的 Windows zoom() 只最大化，按钮的第二次点击需显式还原。
pub fn toggle_maximize(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsZoomed, SW_MAXIMIZE, SW_RESTORE, ShowWindowAsync,
        };
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            let hwnd = handle.hwnd.get() as _;
            // 异步派发，避免原生 resize 回调重入 GPUI 的点击处理。
            unsafe {
                let command = if IsZoomed(hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                ShowWindowAsync(hwnd, command);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    window.zoom_window();
}

pub fn configure_window(window: &Window, cx: &App) {
    window.on_window_should_close(cx, |window, cx| {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            close_window(window, cx);
            false
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            if cx.global::<Desktop>()._tray.is_none() {
                close_window(window, cx);
                return false;
            }
            cx.global_mut::<Desktop>().bounds = window.window_bounds();
            true
        }
    });
}

pub fn close_window(window: &mut Window, cx: &mut App) {
    cx.global_mut::<Desktop>().bounds = window.window_bounds();
    // 没有 Dock 的平台若托盘初始化失败，保留任务栏入口，避免窗口无法找回。
    #[cfg(not(target_os = "macos"))]
    if cx.global::<Desktop>()._tray.is_none() {
        window.minimize_window();
        return;
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let handle = window.window_handle();
        // 避免在原生 should-close 回调内部触发新的窗口事件。
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, _| {
                    if let Err(error) = hide_native_window(window) {
                        log::warn!("隐藏窗口失败：{error}");
                    }
                })
                .ok();
        });
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    window.remove_window();
}

pub fn show_window(cx: &mut App) {
    let Some(desktop) = cx.try_global::<Desktop>() else {
        return;
    };
    let window = desktop.window;
    if window
        .update(cx, |_, window, cx| {
            #[cfg(target_os = "windows")]
            if let Err(error) = show_native_window(window) {
                log::warn!("显示窗口失败：{error}");
            }
            cx.activate(true);
            window.activate_window();
        })
        .is_ok()
    {
        return;
    }
    // Linux 没有统一的隐藏窗口 API，关闭原生窗口后重新挂载保留的视图。
    let desktop = cx.global::<Desktop>();
    if desktop.reopening {
        return;
    }
    let view = desktop.view.clone();
    let options = WindowOptions {
        window_bounds: Some(desktop.bounds),
        app_owns_titlebar_drag: true,
        window_decorations: window_decorations(),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.global_mut::<Desktop>().reopening = true;
    let open_task = gpui_kit::open_window(options, cx, |window, cx| {
        configure_window(window, cx);
        view
    });
    cx.spawn(async move |cx| {
        let result = open_task.await;
        cx.update(|cx| {
            if cx.has_global::<Desktop>() {
                let desktop = cx.global_mut::<Desktop>();
                desktop.reopening = false;
                match result {
                    Ok((window, _)) => {
                        desktop.window = window;
                        cx.activate(true);
                    }
                    Err(error) => log::warn!("显示窗口失败：{error}"),
                }
            }
        });
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn hide_native_window(window: &Window) -> Result<()> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).map_err(|error| anyhow!("{error}"))?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        anyhow::bail!("需要 AppKit 窗口句柄");
    };
    // 句柄由存活的 GPUI Window 提供，本函数只在 AppKit 主线程执行。
    let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
    let native = view
        .window()
        .ok_or_else(|| anyhow!("NSView 没有关联窗口"))?;
    native.orderOut(None);
    Ok(())
}

#[cfg(target_os = "windows")]
fn hide_native_window(window: &Window) -> Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
    let handle = HasWindowHandle::window_handle(window).map_err(|error| anyhow!("{error}"))?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        anyhow::bail!("需要 Win32 窗口句柄");
    };
    // 保留 HWND，Windows 系统媒体会话也依赖它。
    unsafe {
        ShowWindow(handle.hwnd.get() as _, SW_HIDE);
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn show_native_window(window: &Window) -> Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_RESTORE, SW_SHOW, ShowWindowAsync,
    };
    let handle = HasWindowHandle::window_handle(window).map_err(|error| anyhow!("{error}"))?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        anyhow::bail!("需要 Win32 窗口句柄");
    };
    let hwnd = handle.hwnd.get() as _;
    unsafe {
        let command = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        if ShowWindowAsync(hwnd, command) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}
