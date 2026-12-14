use servo::{RenderingContext, WindowRenderingContext};
use std::rc::Rc;
use winit::{
    event_loop::EventLoop,
    raw_window_handle::{HasDisplayHandle, HasWindowHandle},
    window::Window,
};

// Drop the drawing context before its backing window and event loop.
pub struct Host {
    _window: Window,
    _events: EventLoop<()>,
}

pub fn hardware_candidate(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !name.trim().is_empty()
        && ![
            "llvmpipe",
            "softpipe",
            "basic render",
            "gdi generic",
            "swiftshader",
            "software",
            "warp",
        ]
        .iter()
        .any(|s| lower.contains(s))
}

pub fn create() -> Result<(Rc<dyn RenderingContext>, Host), String> {
    let events = EventLoop::new().map_err(|e| e.to_string())?;
    let size = winit::dpi::PhysicalSize::new(320u32, 180u32);
    // One hidden backing window per engine process. GPUI owns the visible window.
    #[allow(deprecated)]
    let window = events
        .create_window(
            Window::default_attributes()
                .with_visible(false)
                .with_inner_size(size),
        )
        .map_err(|e| e.to_string())?;
    let parent = Rc::new(
        WindowRenderingContext::new(
            window.display_handle().map_err(|e| e.to_string())?,
            window.window_handle().map_err(|e| e.to_string())?,
            size,
        )
        .map_err(|e| format!("{e:?}"))?,
    );
    parent.make_current().map_err(|e| format!("{e:?}"))?;
    let renderer = parent.gleam_gl_api().get_string(gleam::gl::RENDERER);
    if !hardware_candidate(&renderer) {
        return Err(format!("software or unknown renderer: {renderer}"));
    }
    let context = Rc::new(parent.offscreen_context(size));
    context.make_current().map_err(|e| format!("{e:?}"))?;
    eprintln!("Aether GPU renderer: {renderer}");
    Ok((
        context,
        Host {
            _window: window,
            _events: events,
        },
    ))
}
