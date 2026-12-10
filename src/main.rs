#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use audio_truyen_ai::{ensure_server_started, storage};
    use tao::{
        dpi::LogicalSize,
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoop},
        window::{Icon, WindowBuilder},
    };
    use wry::{WebContext, WebViewBuilder};

    const ICON_RGBA: &[u8] = include_bytes!("../assets/icon.rgba");

    let local = storage::LocalStorage::new()?;
    let webview_dir = local.webview_dir();
    let port = ensure_server_started(None)?;
    let url = format!("http://127.0.0.1:{port}/");

    let event_loop = EventLoop::new();
    let icon = Icon::from_rgba(ICON_RGBA.to_vec(), 192, 192).ok();

    let window = WindowBuilder::new()
        .with_title("Audio Truyện AI")
        .with_inner_size(LogicalSize::new(1240.0, 820.0))
        .with_min_inner_size(LogicalSize::new(920.0, 620.0))
        .with_window_icon(icon)
        .build(&event_loop)?;

    let mut web_context = WebContext::new(Some(webview_dir));
    let _webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_autoplay(true)
        .with_url(&url)
        .build(&window)?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}

#[cfg(any(target_os = "ios", target_os = "android"))]
fn main() {}
