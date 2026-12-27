//! Pluto Native Desktop Shell (`tao` + `wry`).
//! - Windows: WebView2 (uses OS Edge runtime — 0 bundled Chromium bytes)
//! - macOS:   WKWebView (uses OS Safari WebKit + vibrant translucent backdrop)
//! - Linux:   WebKitGTK (uses OS WebKitGTK + compositor transparency)

use pluto_core::{PlutoEngine, default_data_dir, pluto_protection};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

fn main() -> wry::Result<()> {
    let engine = PlutoEngine::new(Some(default_data_dir()));
    let state_json = engine.state_json();
    let html = pluto_ui::render_shell_html(&state_json, "", false);

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Pluto")
        .with_inner_size(tao::dpi::LogicalSize::new(1280.0, 820.0))
        .with_transparent(true)
        .build(&event_loop)
        .expect("failed to create Pluto native window");

    let _webview = WebViewBuilder::new()
        .with_html(html)
        .with_transparent(true)
        .with_initialization_script(pluto_protection::FINGERPRINT_SHIELD_JS)
        .build(&window)?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *control_flow = ControlFlow::Exit;
        }
    });
}
