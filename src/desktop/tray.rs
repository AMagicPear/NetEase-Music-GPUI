//! 系统托盘图标创建与事件转发。

use anyhow::anyhow;
use gpui::*;
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use super::show_window;

pub(super) fn create_tray(cx: &mut App) -> Result<TrayIcon> {
    let menu = Menu::new();
    let show = MenuItem::new("显示窗口", true, None);
    let quit = MenuItem::new("退出", true, None);
    menu.append_items(&[&show, &quit])?;
    let show_id = show.id().clone();
    let quit_id = quit.id().clone();
    let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
    let clicks = sender.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            let _ = clicks.send(false);
        }
    }));
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == show_id {
            let _ = sender.send(false);
        } else if event.id == quit_id {
            let _ = sender.send(true);
        }
    }));
    let pixels = tray_pixels(cx)?;
    let builder = TrayIconBuilder::new()
        .with_tooltip("网易云音乐")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_icon(tray_icon::Icon::from_rgba(pixels, 32, 32)?);
    let tray = builder.build()?;
    #[cfg(target_os = "macos")]
    set_mac_tray_icon(&tray, &pixels)?;
    // 原生托盘回调只发送命令，窗口操作回到 GPUI 主线程。
    cx.spawn(async move |cx| {
        while let Some(quit) = events.recv().await {
            cx.update(|cx| {
                if quit {
                    cx.quit();
                } else {
                    show_window(cx);
                }
            });
        }
    })
    .detach();
    Ok(tray)
}

fn tray_pixels(cx: &App) -> Result<Vec<u8>> {
    let bytes = cx
        .asset_source()
        .load("icons/logo/tray.svg")?
        .ok_or_else(|| anyhow!("缺少托盘图标 tray.svg"))?;
    rasterize_logo(&cx.svg_renderer(), &bytes)
}

#[cfg(target_os = "macos")]
fn set_mac_tray_icon(tray: &TrayIcon, pixels: &[u8]) -> Result<()> {
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2_app_kit::{NSBitmapFormat, NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage};
    use objc2_foundation::NSSize;
    anyhow::ensure!(pixels.len() == 32 * 32 * 4, "托盘图标必须为 32×32 RGBA");
    // 直接使用像素，避开当前 macOS ImageIO 在托盘 PNG 解码路径上的启动崩溃。
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), 32, 32, 8, 4, true, false,
            NSDeviceRGBColorSpace, NSBitmapFormat::AlphaNonpremultiplied, 32 * 4, 32,
        )
    }.ok_or_else(|| anyhow!("无法创建托盘位图"))?;
    let data = bitmap.bitmapData();
    anyhow::ensure!(!data.is_null(), "托盘位图没有像素缓冲区");
    unsafe {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), data, pixels.len());
    }
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(16., 16.));
    image.addRepresentation(&bitmap);
    image.setTemplate(true);
    let item = tray
        .ns_status_item()
        .ok_or_else(|| anyhow!("缺少菜单栏状态项"))?;
    let main_thread = MainThreadMarker::new().ok_or_else(|| anyhow!("托盘必须在主线程创建"))?;
    let button = item
        .button(main_thread)
        .ok_or_else(|| anyhow!("缺少菜单栏按钮"))?;
    button.setImage(Some(&image));
    item.setLength(22.);
    Ok(())
}

fn rasterize_logo(renderer: &SvgRenderer, bytes: &[u8]) -> Result<Vec<u8>> {
    let parsed = renderer.parse_svg(bytes)?;
    let image = renderer.render_parsed(
        &parsed,
        SvgSize::ExactSize(size(DevicePixels(32), DevicePixels(32))),
    )?;
    let mut rgba = image
        .as_bytes(0)
        .ok_or_else(|| anyhow!("图标栅格化失败"))?
        .to_vec();
    // GPUI 图像为 BGRA，系统托盘接口要求 RGBA。
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(rgba)
}
