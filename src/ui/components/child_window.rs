//! 单实例子窗口的统一打开与关闭按钮。

use gpui::*;
use gpui_kit::base::{ColorTokens, Root};

use crate::desktop::{self, ChildWindow};
use crate::ui::theme::PRESSED_ICON_ALPHA;

pub(in crate::ui) struct ChildWindowOptions {
    pub title: &'static str,
    pub size: Size<Pixels>,
    pub min_size: Option<Size<Pixels>>,
    pub resizable: bool,
    pub minimizable: bool,
    pub hide_minimize_traffic_light: bool,
}

/// 打开单实例子窗口：已存活则激活并回调 `on_existing`，否则在父窗口所在显示器居中创建。
pub(in crate::ui) fn open_child_window<V: Render>(
    slot: ChildWindow,
    parent: &Window,
    options: ChildWindowOptions,
    on_existing: impl FnOnce(AnyView, &mut Window, &mut App),
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    cx: &mut App,
) {
    if let Some(handle) = desktop::child_window(slot, cx) {
        let mut on_existing = Some(on_existing);
        let alive = handle
            .update(cx, |view, window, cx| {
                cx.activate(true);
                window.activate_window();
                let content = view
                    .clone()
                    .downcast::<Root>()
                    .map(|root| root.read(cx).view().clone())
                    .unwrap_or(view);
                if let Some(callback) = on_existing.take() {
                    callback(content, window, cx);
                }
            })
            .is_ok();
        if alive {
            return;
        }
        desktop::set_child_window(slot, None, cx);
    }

    if desktop::is_child_window_opening(slot, cx) {
        return;
    }

    let bounds = Bounds::centered_at(parent.window_bounds().get_bounds().center(), options.size);
    let display_id = parent.display(cx).map(|display| display.id());
    let window_options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some(format!("{} - {}", options.title, desktop::APP_NAME).into()),
            appears_transparent: true,
            ..Default::default()
        }),
        app_owns_titlebar_drag: true,
        window_decorations: desktop::window_decorations(),
        is_resizable: options.resizable,
        is_minimizable: options.minimizable,
        window_min_size: options.min_size,
        ..Default::default()
    };
    let hide_minimize = options.hide_minimize_traffic_light;
    let title = options.title;
    desktop::set_child_window_opening(slot, true, cx);
    let open_task = gpui_kit::open_window(window_options, cx, move |window, cx| {
        #[cfg(target_os = "macos")]
        super::hide_traffic_lights(window, hide_minimize);
        #[cfg(not(target_os = "macos"))]
        let _ = hide_minimize;
        window.on_window_should_close(cx, move |_, cx| {
            desktop::set_child_window(slot, None, cx);
            true
        });
        build(window, cx)
    });
    cx.spawn(async move |cx| {
        let result = open_task.await;
        cx.update(|cx| {
            desktop::set_child_window_opening(slot, false, cx);
            match result {
                Ok((window, _)) => desktop::set_child_window(slot, Some(window), cx),
                Err(error) => log::warn!("打开{title}窗口失败：{error}"),
            }
        });
    })
    .detach();
}

/// 没有红绿灯的平台（Windows / Linux）使用的子窗口关闭按钮。
pub(in crate::ui) fn child_window_close_button(
    id: &'static str,
    slot: ChildWindow,
    colors: ColorTokens,
) -> impl IntoElement {
    svg()
        .path("icons/window/close.svg")
        .size(px(20.))
        .absolute()
        .top(px(24.))
        .right(px(20.))
        .flex_none()
        .cursor_pointer()
        .text_color(colors.foreground.alpha(0.6))
        .hover(|style| style.text_color(colors.foreground))
        .id(id)
        .role(Role::Button)
        .aria_label("关闭")
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .active(|style| style.text_color(colors.foreground.alpha(PRESSED_ICON_ALPHA)))
        .on_click(move |_, window, cx| {
            desktop::set_child_window(slot, None, cx);
            window.remove_window();
        })
}
