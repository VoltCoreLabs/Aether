#[path = "command_palette.rs"]
mod command_palette;
#[path = "engine_session.rs"]
mod engine_session;
pub use engine_session::EngineLaunch;
#[path = "frame_trace.rs"]
mod frame_trace;
#[path = "retained_tab.rs"]
mod retained_tab;
#[path = "split_preview.rs"]
mod split_preview;
#[path = "stock_address.rs"]
mod stock_address;
#[path = "tab_context.rs"]
mod tab_context;
#[path = "toolbar.rs"]
mod toolbar;
#[path = "viewport.rs"]
mod viewport;
use aether::omnibox::{self, EditKey, Editor, Intent};
use aether::sidebar::{
    self, PreviewSide, RailKey, ResizeArrow, SidebarGrab, SidebarPresentation, SidebarWidth,
    SidebarWidthLayout, TabRowStyle,
};
use aether::theme::{Palette, Theme};
use browser_domain::registry::{Binding, EngineEpoch, Registry, RegistryError, ViewId};
use browser_domain::{BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId};
use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use viewport::{SurfaceMeasurement, Viewport};

use gpui::{FocusHandle, Pixels, Point};
use render_bridge::{
    Packet,
    control::{Control, MAX_PAGE_ZOOM, MIN_PAGE_ZOOM, PAGE_SCROLL_KEYS_EVENT},
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use toolbar::Action;

#[path = "appearance.rs"]
mod appearance;
#[path = "appearance_themes.rs"]
mod appearance_themes;
#[path = "density.rs"]
mod density;

gpui::actions!(aether_chrome, [NextControl, PreviousControl]);

#[derive(IntoElement)]
struct WebContent {
    image: Arc<gpui::RenderImage>,
    radius: f32,
}
impl RenderOnce for WebContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        gpui::img(self.image).size_full().rounded(px(self.radius))
    }
}
fn web_content_well(viewport: Viewport) -> gpui::Div {
    div().relative().flex_1().min_h_0().m(px(viewport.inset))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ContentSurface {
    Closed,
    AwaitingFrame,
    Live,
    Unavailable,
}

fn content_surface(closed: bool, connected: bool, bound: bool, has_frame: bool) -> ContentSurface {
    if closed {
        ContentSurface::Closed
    } else if !bound && !connected {
        ContentSurface::Unavailable
    } else if connected && bound && has_frame {
        ContentSurface::Live
    } else {
        ContentSurface::AwaitingFrame
    }
}

struct StartPage {
    frame: Option<Arc<gpui::RenderImage>>,
    frame_trace: std::rc::Weak<frame_trace::Trace>,
    status: String,
    cursor: gpui::CursorStyle,
    input: Option<std::sync::mpsc::SyncSender<Control>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    last_size: Rc<Cell<(u32, u32, u32)>>,
    scale: Rc<Cell<f32>>,
    focus: FocusHandle,
    address_focus: FocusHandle,
    zoom_focus: FocusHandle,
    address: String,
    address_input: Editor,
    history: HistoryAvailability,
    page_scroll_route: Option<StreamRoute>,
    local_address: stock_address::LocalAddress,
    page_title: String,
    title_changed: bool,
    viewport: Viewport,
    toolbar_density: density::ToolbarDensity,
    sidebar_preview: Option<PreviewSide>,
    sidebar_width: SidebarWidth,
    sidebar_grab: SidebarGrab,
    sidebar_resize_focus: FocusHandle,
    sidebar_toggle_focus: FocusHandle,
    sidebar_tab_focus: FocusHandle,
    sidebar_close_focus: FocusHandle,
    tab_context: tab_context::TabContext,
    sidebar_restore_splitter: bool,
    appearance: appearance::ToolbarAppearance,
    command_palette: command_palette::CommandPalette,
    loading: bool,
    requested_zoom: u16,
    page_zoom: u16,
    tab: TabId,
    browser: BrowserState,
    registry: Registry,
    window_id: WindowId,
    closed: bool,
    restore_offer: Option<retained_tab::RestoreOffer>,
    use_inter: bool,
    theme: Theme,
    engine_host: Option<EngineLaunch>,
    split_preview: Option<gpui::Entity<split_preview::Preview>>,
    restart_focus: FocusHandle,
    restart_ready: bool,
}

fn window_title(page: &str, closed: bool) -> String {
    if closed {
        return "Aether".into();
    }
    match aether::chrome_title::display_text(page).as_ref() {
        "" | "Aether" => "Aether".into(),
        title => format!("Aether · {title}"),
    }
}

fn web_edit_key(key: &gpui::Keystroke, visible: bool, focused: bool) -> Option<Control> {
    if !visible || !focused || key.modifiers != gpui::Modifiers::default() {
        return None;
    }
    match key.key.as_str() {
        "left" => Some(Control::ArrowLeft),
        "right" => Some(Control::ArrowRight),
        "delete" => Some(Control::Delete),
        _ => None,
    }
}

fn web_scroll_key(
    key: &gpui::Keystroke,
    visible: bool,
    focused: bool,
    confirmed: bool,
) -> Option<Control> {
    if !visible || !focused || !confirmed || key.modifiers != gpui::Modifiers::default() {
        return None;
    }
    match key.key.as_str() {
        "pageup" => Some(Control::PageUp),
        "pagedown" => Some(Control::PageDown),
        _ => None,
    }
}

fn is_fullscreen_shortcut(key: &gpui::Keystroke, macos: bool) -> bool {
    let mods = key.modifiers;
    let key_name = if macos { "f" } else { "f11" };
    key.key.eq_ignore_ascii_case(key_name)
        && mods.control == macos
        && mods.platform == macos
        && !mods.alt
        && !mods.shift
        && !mods.function
}

// History availability only describes the current opted-in stock AE01 route.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum HistoryAvailability {
    #[default]
    Unknown,
    Snapshot {
        back: bool,
        forward: bool,
    },
}

impl HistoryAvailability {
    fn report(&mut self, value: &str) {
        *self = match value {
            "00" => Self::Snapshot {
                back: false,
                forward: false,
            },
            "10" => Self::Snapshot {
                back: true,
                forward: false,
            },
            "01" => Self::Snapshot {
                back: false,
                forward: true,
            },
            "11" => Self::Snapshot {
                back: true,
                forward: true,
            },
            // "?" means there is no visible snapshot, not that the
            // latest concrete snapshot for this route is invalid.
            _ => return,
        };
    }

    fn allows(self, command: &Control) -> bool {
        match (self, command) {
            (Self::Snapshot { back, .. }, Control::Back) => back,
            (Self::Snapshot { forward, .. }, Control::Forward) => forward,
            _ => true,
        }
    }
}

fn send_control(
    sender: Option<&std::sync::mpsc::SyncSender<Control>>,
    closed: bool,
    history: HistoryAvailability,
    command: Control,
) {
    // All toolbar and WebContent routes go through this last check, including
    // events queued by the previous GPUI frame before a button became inactive.
    if matches!(command, Control::Back | Control::Forward) && (closed || !history.allows(&command))
    {
        return;
    }
    if let Some(sender) = sender {
        let _ = sender.try_send(command);
    }
}

fn history_shortcut(key: &gpui::Keystroke) -> Option<Control> {
    if key.modifiers != gpui::Modifiers::alt() {
        return None;
    }
    match key.key.as_str() {
        "left" => Some(Control::Back),
        "right" => Some(Control::Forward),
        _ => None,
    }
}

fn is_address_shortcut(key: &gpui::Keystroke, primary: gpui::Modifiers) -> bool {
    key.modifiers == primary && key.key.eq_ignore_ascii_case("l")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabShortcut {
    Close,
    Restore,
}

fn tab_shortcut(key: &gpui::Keystroke, macos: bool) -> Option<TabShortcut> {
    let mods = key.modifiers;
    let primary = if macos {
        mods.platform && !mods.control
    } else {
        mods.control && !mods.platform
    };
    if !primary || mods.alt || mods.function {
        return None;
    }
    if !mods.shift && key.key.eq_ignore_ascii_case("w") {
        Some(TabShortcut::Close)
    } else if mods.shift && key.key.eq_ignore_ascii_case("t") {
        Some(TabShortcut::Restore)
    } else {
        None
    }
}

fn page_zoom_step(key: &gpui::Keystroke) -> Option<i16> {
    let mods = key.modifiers;
    if !(mods.control ^ mods.platform) || mods.alt {
        return None;
    }
    match key.key.as_str() {
        "=" | "+" | "equal" | "plus" => Some(10),
        "-" | "minus" if !mods.shift => Some(-10),
        "0" if !mods.shift => Some(0),
        _ => None,
    }
}

fn can_change_zoom(closed: bool, has_frame: bool, connected: bool) -> bool {
    !closed && has_frame && connected
}

fn is_reload_shortcut(key: &gpui::Keystroke, macos: bool) -> bool {
    let mods = key.modifiers;
    if mods.alt || mods.shift || mods.function {
        return false;
    }
    if key.key == "f5" {
        return !mods.control && !mods.platform;
    }
    let primary = if macos {
        mods.platform && !mods.control
    } else {
        mods.control && !mods.platform
    };
    primary && key.key.eq_ignore_ascii_case("r")
}

fn confirm_address(current: &mut String, draft: &mut Editor, url: &url::Url) {
    // Servo also reports the current URL after reloading the same page.
    if current.as_str() != url.as_str() {
        *current = url.to_string();
        draft.cancel();
    }
}

#[derive(Debug, PartialEq, Eq)]
enum AddressQueueError {
    Invalid,
    Busy,
    Disconnected,
    AwaitingOrigin,
    UnconfirmedOrigin,
    Policy,
}

const INVALID_ADDRESS_STATUS: &str = "Проверьте адрес и повторите попытку";

impl AddressQueueError {
    fn status(&self) -> &'static str {
        match self {
            Self::Invalid => INVALID_ADDRESS_STATUS,
            Self::Busy => "Браузер занят. Попробуйте ещё раз.",
            Self::Disconnected => "Нет связи с Servo",
            Self::AwaitingOrigin => "Servo запускается. Попробуйте перейти чуть позже.",
            Self::UnconfirmedOrigin => "Не удалось подтвердить адрес встроенного сервера.",
            Self::Policy => "Внешняя навигация отключена до проверки изоляции",
        }
    }
}

fn enqueue_address(
    input: Option<&std::sync::mpsc::SyncSender<Control>>,
    url: &url::Url,
    draft: &mut Editor,
) -> Result<(), AddressQueueError> {
    use std::sync::mpsc::TrySendError;

    let canonical = url.as_str();
    if !Control::can_encode_navigation(canonical) {
        return Err(AddressQueueError::Invalid);
    }
    let input = input.ok_or(AddressQueueError::Disconnected)?;
    match input.try_send(Control::Navigate(canonical.into())) {
        Ok(()) => {
            draft.cancel();
            Ok(())
        }
        Err(TrySendError::Full(_)) => Err(AddressQueueError::Busy),
        Err(TrySendError::Disconnected(_)) => Err(AddressQueueError::Disconnected),
    }
}

fn next_zoom_percent(current: u16, step: i16) -> u16 {
    if step == 0 {
        100
    } else {
        current
            .saturating_add_signed(step)
            .clamp(MIN_PAGE_ZOOM, MAX_PAGE_ZOOM)
    }
}

impl Render for StartPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.title_changed {
            window.set_window_title(&window_title(&self.page_title, self.closed));
            self.title_changed = false;
        }
        let viewport = self
            .viewport
            .for_window(window.is_fullscreen() || window.is_simple_fullscreen());
        tab_context::reconcile(self, window, cx);
        let sidebar = self.sidebar_presentation(window);
        if self.sidebar_layout(window).is_none()
            || !self.sidebar_interactive()
            || !window.is_window_active()
        {
            self.sidebar_grab.cancel_motion();
        }
        let system_dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let colors = self.theme.palette(system_dark);
        if let Some(trace) = self.frame_trace.upgrade()
            && let Some(id) =
                trace.schedule(!self.closed && self.frame.is_some() && window.is_visible())
        {
            let stream = self.frame_trace.clone();
            let page = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                let Some(page) = page.upgrade() else { return };
                let page = page.read(cx);
                let visible = window.is_visible() && !page.closed && page.frame.is_some();
                if let Some(elapsed) = frame_trace::Trace::finish(&stream, &page.frame_trace, id, visible) {
                    eprintln!(
                        "WebContent presented seq={id} stage=gpui_next_frame receive_to_callback_us={}",
                        elapsed.as_micros()
                    );
                }
            });
        }
        let toolbar = self.toolbar_density.metrics();
        let content = self.content_surface();
        let shortcuts = toolbar::ShortcutContext::for_page(self, window);
        let ae01_chrome = self.split_preview.is_none();
        let chrome = div()
            .id("browser")
            .relative()
            .when(ae01_chrome && !self.tab_context.is_open(), |root| {
                root.capture_key_down(cx.listener(command_palette::CommandPalette::capture_key))
            })
            .on_action(cx.listener(|this, _: &NextControl, window, cx| {
                if this.tab_context.is_open() {
                    tab_context::traverse(this, false, window, cx);
                } else if this.command_palette.is_open() {
                    this.command_palette.keep_focus(window, cx);
                } else {
                    window.focus_next(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PreviousControl, window, cx| {
                if this.tab_context.is_open() {
                    tab_context::traverse(this, true, window, cx);
                } else if this.command_palette.is_open() {
                    this.command_palette.keep_focus(window, cx);
                } else {
                    window.focus_prev(cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.split_preview.is_some() {
                    return;
                }
                if is_fullscreen_shortcut(&event.keystroke, cfg!(target_os = "macos")) {
                    cx.stop_propagation();
                    if !event.is_held {
                        window.toggle_fullscreen();
                    }
                } else if let Some(action) =
                    tab_shortcut(&event.keystroke, cfg!(target_os = "macos"))
                {
                    cx.stop_propagation();
                    if event.is_held {
                        return;
                    }
                    match action {
                        TabShortcut::Close if !this.closed => {
                            this.close_tab(cx);
                            if this.closed {
                                window.focus(&this.address_focus, cx);
                            }
                        }
                        TabShortcut::Restore if this.closed => {
                            this.restore_tab(cx);
                            if !this.closed && this.frame.is_some() {
                                window.focus(&this.focus, cx);
                            }
                        }
                        _ => {}
                    }
                } else if is_address_shortcut(&event.keystroke, gpui::Modifiers::secondary_key(cx))
                {
                    cx.stop_propagation();
                    this.address_input.select_all();
                    window.focus(&this.address_focus, cx);
                    cx.notify();
                } else if let Some(step) = page_zoom_step(&event.keystroke) {
                    this.change_zoom(step, window, cx);
                    cx.stop_propagation();
                } else if is_reload_shortcut(&event.keystroke, cfg!(target_os = "macos")) {
                    if !event.is_held && !this.closed && this.frame.is_some() {
                        this.send(Control::Reload);
                    }
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .when(self.use_inter, |root| {
                root.font_family(aether::theme::UI_FONT)
            })
            .text_size(px(14.))
            .line_height(px(20.))
            .bg(rgb(colors.window))
            .text_color(rgb(colors.text))
            .child(
                div()
                    .id("navigation")
                    .role(gpui::Role::Toolbar)
                    .aria_label("Навигация")
                    .w_full()
                    .h(px(toolbar.height))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .child(Action::Back.button(shortcuts, toolbar, colors, cx))
                    .child(Action::Forward.button(shortcuts, toolbar, colors, cx))
                    .child(Action::Reload.button(shortcuts, toolbar, colors, cx))
                    .when(ae01_chrome, |row| {
                        row.child(
                            div()
                                .id("address")
                                .role(gpui::Role::TextInput)
                                .aria_label("Адресная строка")
                                .aria_placeholder("Введите адрес")
                                .aria_value(self.address_value().to_owned())
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .px(px(12.))
                                .py(px(toolbar.address_padding_y))
                                .h(px(toolbar.address_height))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(rgb(colors.border))
                                .focus(|style| style.border_2().border_color(rgb(colors.accent)))
                                .bg(rgb(colors.surface))
                                .text_color(rgb(colors.text))
                                .track_focus(&self.address_focus)
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.focus(&this.address_focus, cx);
                                    }),
                                )
                                .on_key_down(cx.listener(Self::edit_address))
                                .when(self.loading, |field| {
                                    field.child(toolbar::loading_indicator(colors))
                                })
                                .child(
                                    self.address_text(
                                        self.address_focus.is_focused(window),
                                        colors,
                                    ),
                                ),
                        )
                    })
                    .when(!ae01_chrome, |row| {
                        row.child(
                            div()
                                .id("local-split-address")
                                .flex_1()
                                .px(px(12.))
                                .text_color(rgb(colors.secondary))
                                .child("Локальное разделение · адресная строка не подключена"),
                        )
                    })
                    .when(self.can_change_zoom() && self.page_zoom != 100, |row| {
                        row.child(toolbar::zoom_reset(
                            self.page_zoom,
                            &self.zoom_focus,
                            colors,
                            cx,
                        ))
                    })
                    .child(if self.closed {
                        Action::Restore.button_with_restore(
                            shortcuts,
                            toolbar,
                            colors,
                            self.restore_button_context(),
                            cx,
                        )
                    } else {
                        Action::Close.button(shortcuts, toolbar, colors, cx)
                    })
                    .child(self.appearance.button(toolbar, colors, cx))
                    .when(ae01_chrome, |row| {
                        row.child(self.command_palette.button(colors, toolbar, cx))
                    }),
            )
            .when(self.appearance.expanded, |root| {
                root.child(self.appearance.panel(
                    self.toolbar_density,
                    self.theme,
                    system_dark,
                    colors,
                    cx,
                ))
            })
            .when(
                content != ContentSurface::Unavailable && !self.status.is_empty(),
                |root| {
                    root.child(
                        div()
                            .id("browser-notice")
                            .role(gpui::Role::Status)
                            .flex_none()
                            .px(px(12.))
                            .py(px(4.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(colors.secondary))
                            .child(self.status.clone()),
                    )
                },
            );
        let render_page = |root: gpui::Stateful<gpui::Div>, cx: &mut Context<Self>| {
            if let Some(split) = &self.split_preview {
                return root.child(split.clone());
            }
            root.when(content == ContentSurface::Unavailable, |root| {
                root.child(self.engine_unavailable(colors, cx))
            })
            .when(content == ContentSurface::AwaitingFrame, |root| {
                // Reserve and measure the same drawable area without a web
                // role, focus handle, painted image, or resize sender.
                root.child(web_content_well(viewport).child(self.viewport_canvas(false)))
            })
            .when_some(
                (content == ContentSurface::Live)
                    .then(|| self.frame.clone())
                    .flatten(),
                |root, image| {
                    root.child(
                        web_content_well(viewport)
                            .id("web-content")
                            .role(gpui::Role::WebView)
                            .aria_label("Веб-страница")
                            .cursor(if self.sidebar_grab.is_resizing() {
                                gpui::CursorStyle::ResizeColumn
                            } else {
                                self.cursor
                            })
                            .bg(rgb(colors.surface))
                            .rounded(px(viewport.radius))
                            .track_focus(&self.focus)
                            .on_mouse_move(cx.listener(
                                move |this, e: &gpui::MouseMoveEvent, _, _| {
                                    this.pointer(viewport, e.position, b'M', 0.)
                                },
                            ))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                                    if !this.command_palette.is_open()
                                        && viewport
                                            .pointer(
                                                this.bounds.get(),
                                                e.position,
                                                this.scale.get(),
                                            )
                                            .is_some()
                                    {
                                        w.focus(&this.focus, cx);
                                        this.pointer(viewport, e.position, b'D', 0.);
                                    }
                                }),
                            )
                            .on_mouse_up(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, e: &gpui::MouseUpEvent, _, _| {
                                    this.pointer(viewport, e.position, b'U', 0.)
                                }),
                            )
                            .on_scroll(cx.listener(move |this, e: &gpui::ScrollEvent, _, _| {
                                this.pointer(
                                    viewport,
                                    e.position,
                                    b'W',
                                    servo_wheel_delta(e.delta.pixel_delta(px(16.)).y),
                                )
                            }))
                            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                                if this.command_palette.is_open() {
                                    cx.stop_propagation();
                                    return;
                                }
                                let k = &e.keystroke;
                                if let Some(action) = history_shortcut(k) {
                                    this.send(action);
                                    cx.stop_propagation();
                                    return;
                                }
                                if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
                                    return;
                                }
                                match k.key.as_str() {
                                    "enter" => this.send(Control::Enter),
                                    "backspace" => this.send(Control::Backspace),
                                    "left" | "right" | "delete" => {
                                        if let Some(command) = web_edit_key(
                                            k,
                                            !this.closed && this.frame.is_some(),
                                            this.focus.is_focused(window),
                                        ) {
                                            this.send(command);
                                            cx.stop_propagation();
                                        }
                                    }
                                    "pageup" | "pagedown" => {
                                        let confirmed =
                                            this.page_scroll_route.is_some_and(|route| {
                                                route.current(&this.registry, this.tab)
                                            });
                                        if let Some(command) = web_scroll_key(
                                            k,
                                            this.content_surface() == ContentSurface::Live,
                                            this.focus.is_focused(window),
                                            confirmed,
                                        ) {
                                            this.send(command);
                                            cx.stop_propagation();
                                        }
                                    }
                                    "space" => this.send(Control::Text(' ')),
                                    _ => {
                                        if let Some(chars) = &k.key_char {
                                            for c in chars.chars() {
                                                this.send(Control::Text(c));
                                            }
                                        }
                                    }
                                }
                            }))
                            .child(WebContent {
                                image,
                                radius: viewport.radius,
                            })
                            .child(self.viewport_canvas(true)),
                    )
                },
            )
        };
        if self.sidebar_focus_retired(window) {
            // A narrow window or disconnected page can unmount the focused
            // grip. Don't leave its retired handle in the Tab cycle.
            let page = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                if let Some(page) = page.upgrade() {
                    let page = page.read(cx);
                    if page.sidebar_focus_retired(window) {
                        let address = page.address_focus.clone();
                        window.focus(&address, cx);
                    }
                }
            });
        }
        let chrome = if let Some((side, widths)) = sidebar {
            let web_column = div()
                .id("preview-web-column")
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0();
            let panel = self.sidebar_panel(side, widths, colors, cx);
            let page = render_page(web_column, cx);
            let row = div().flex().flex_1().min_h_0().w_full();
            chrome.child(match side {
                PreviewSide::Left => row.child(panel).child(page),
                PreviewSide::Right => row.child(page).child(panel),
            })
        } else {
            render_page(chrome, cx)
        };
        chrome
            .when(
                self.sidebar_preview.is_some() && !self.tab_context.is_open(),
                |root| {
                    root.capture_key_down(cx.listener(Self::sidebar_rail_key_down))
                        .capture_key_up(cx.listener(Self::sidebar_rail_key_up))
                        .capture_any_mouse_down(cx.listener(Self::sidebar_new_press))
                        .capture_any_mouse_up(cx.listener(Self::sidebar_release))
                        .on_mouse_up_out(
                            gpui::MouseButton::Left,
                            cx.listener(Self::sidebar_release),
                        )
                        .on_mouse_move(cx.listener(Self::sidebar_move))
                        .when(self.sidebar_grab.is_resizing(), |root| {
                            root.cursor(gpui::CursorStyle::ResizeColumn)
                        })
                },
            )
            .when(
                self.appearance.expanded && !self.tab_context.is_open(),
                |root| {
                    root.capture_key_down(
                        cx.listener(appearance::ToolbarAppearance::dismiss_outside_key),
                    )
                },
            )
            .when(self.command_palette.is_open(), |root| {
                root.child(command_palette::CommandPalette::overlay(
                    self, colors, toolbar, window, cx,
                ))
            })
            .when(self.tab_context.is_open(), |root| {
                root.capture_key_down(cx.listener(tab_context::key))
                    .child(tab_context::overlay(self, colors, window, cx))
            })
    }
}

fn bind_chrome_keys(cx: &mut App) {
    cx.bind_keys([
        gpui::KeyBinding::new("tab", NextControl, None),
        gpui::KeyBinding::new("shift-tab", PreviousControl, None),
    ]);
}

enum LaunchMode {
    Ae01(EngineLaunch),
    LocalSplit(split_preview::Launch),
}

pub fn run(tab: TabId, engine_host: EngineLaunch, sidebar_preview: Option<PreviewSide>) {
    // Regular bundled/self-built AE01 only, not an override or a demo fixture.
    let sidebar_preview = sidebar_preview.filter(|_| engine_host.report_history);
    run_mode(tab, LaunchMode::Ae01(engine_host), sidebar_preview, None);
}

pub fn run_local_split(tab: TabId, path: &std::path::Path) -> std::io::Result<()> {
    let (launch, owner) = split_preview::launch(path)?;
    run_mode(
        tab,
        LaunchMode::LocalSplit(launch),
        None,
        Some(owner.stop.clone()),
    );
    owner.finish()
}

fn run_mode(
    tab: TabId,
    mode: LaunchMode,
    sidebar_preview: Option<PreviewSide>,
    stop: Option<split_preview::Stop>,
) {
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_app_identity("Aether", "Aether");
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        let stop_on_close = stop.clone();
        cx.on_window_closed(move |cx, _| {
            if cx.windows().is_empty() {
                if let Some(stop) = &stop_on_close {
                    stop.close();
                }
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(960.), px(640.)), cx);
        let icon = image::load_from_memory(include_bytes!("../assets/aether-icon.png"))
            .expect("decode embedded Aether app icon")
            .resize_exact(256, 256, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            icon: Some(Arc::new(icon)),
            app_id: Some("Aether".into()),
            ..Default::default()
        };
        if stop.is_some() {
            options.is_resizable = false;
        }
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title("Aether");
            cx.new(|cx| {
                let mut page = match mode {
                    LaunchMode::Ae01(host) => StartPage::new(tab, host, window, cx),
                    LaunchMode::LocalSplit(launch) => {
                        StartPage::new_with_mode(tab, LaunchMode::LocalSplit(launch), window, cx)
                    }
                };
                page.sidebar_preview = sidebar_preview;
                page
            })
        });
        cx.spawn(async move |cx| match open.await {
            Ok(_) => cx.update(|cx| cx.activate(true)),
            Err(error) => {
                eprintln!("Не удалось открыть окно Aether: {error}");
                if let Some(stop) = stop {
                    stop.fail();
                }
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

impl StartPage {
    fn viewport_canvas(&self, send_resize: bool) -> impl IntoElement + use<> {
        let bounds = self.bounds.clone();
        let scale = self.scale.clone();
        let last_size = self.last_size.clone();
        let resize = if send_resize {
            self.input.clone()
        } else {
            None
        };
        gpui::canvas(
            move |area, window, _| {
                let factor = window.scale_factor();
                let Some(measured) = SurfaceMeasurement::from_logical(
                    area.size.width.into(),
                    area.size.height.into(),
                    factor,
                ) else {
                    bounds.set(Bounds::default());
                    scale.set(1.);
                    return;
                };
                bounds.set(area);
                scale.set(factor);
                if let Some(tx) = &resize {
                    let key = measured.key();
                    if last_size.replace(key) != key {
                        let _ =
                            tx.try_send(Control::Resize(measured.width, measured.height, factor));
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    fn sidebar_window_budget(&self, window: &Window) -> (f32, f32) {
        let viewport = self
            .viewport
            .for_window(window.is_fullscreen() || window.is_simple_fullscreen());
        (f32::from(window.viewport_size().width), viewport.inset)
    }

    fn sidebar_layout(&self, window: &Window) -> Option<(PreviewSide, SidebarWidthLayout)> {
        let side = self.sidebar_preview?;
        let (width, inset) = self.sidebar_window_budget(window);
        Some((side, self.sidebar_width.layout(width, inset)?))
    }

    fn sidebar_presentation(&self, window: &Window) -> Option<(PreviewSide, SidebarPresentation)> {
        let side = self.sidebar_preview?;
        let (width, inset) = self.sidebar_window_budget(window);
        Some((side, self.sidebar_width.presentation(width, inset)?))
    }

    fn sidebar_focus_retired(&self, window: &Window) -> bool {
        if self.command_palette.is_open() {
            return false;
        }
        let presentation = self.sidebar_presentation(window);
        (self.sidebar_resize_focus.is_focused(window)
            && (self.sidebar_layout(window).is_none() || !self.sidebar_interactive()))
            || (self.sidebar_toggle_focus.is_focused(window)
                && !presentation.is_some_and(|(_, mode)| mode.can_toggle()))
            || (self.sidebar_tab_focus.is_focused(window)
                && (presentation.is_none() || self.sidebar_close_route().is_none()))
            || (self.sidebar_close_focus.is_focused(window)
                && (self.sidebar_layout(window).is_none() || self.sidebar_close_route().is_none()))
    }

    fn can_toggle_sidebar_rail(&self, window: &Window) -> bool {
        !self.command_palette.is_open()
            && !self.sidebar_grab.blocks_pointer()
            && self
                .sidebar_presentation(window)
                .is_some_and(|(_, mode)| mode.can_toggle())
    }

    fn toggle_sidebar_rail(&mut self, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_toggle_sidebar_rail(window) {
            return;
        }
        let (width, inset) = self.sidebar_window_budget(window);
        let collapsing = self.sidebar_layout(window).is_some();
        if !self.sidebar_width.toggle(width, inset) {
            return;
        }
        if collapsing {
            self.sidebar_restore_splitter = self.sidebar_resize_focus.is_focused(window);
            if self.sidebar_restore_splitter || self.sidebar_close_focus.is_focused(window) {
                window.focus(&self.sidebar_toggle_focus, cx);
            }
        } else {
            if self.sidebar_restore_splitter
                && self.sidebar_toggle_focus.is_focused(window)
                && keyboard
                && self.sidebar_interactive()
            {
                window.focus(&self.sidebar_resize_focus, cx);
            }
            self.sidebar_restore_splitter = false;
        }
        cx.notify();
    }

    fn sidebar_rail_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cfg!(any(windows, target_os = "linux")) {
            return;
        }
        let key = &event.keystroke;
        let can_toggle = self.can_toggle_sidebar_rail(window);
        let action = self.sidebar_width.rail_key_down(
            key.key.eq_ignore_ascii_case("b"),
            key.modifiers == gpui::Modifiers::control() && !event.prefer_character_input,
            event.is_held,
            can_toggle,
        );
        if action != RailKey::Pass {
            window.prevent_default();
            cx.stop_propagation();
            if action == RailKey::Toggle {
                self.toggle_sidebar_rail(true, window, cx);
            }
        }
    }

    fn sidebar_rail_key_up(
        &mut self,
        event: &gpui::KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .sidebar_width
            .rail_key_up(event.keystroke.key.eq_ignore_ascii_case("b"))
        {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn sidebar_interactive(&self) -> bool {
        self.content_surface() == ContentSurface::Live && !self.command_palette.is_open()
    }

    fn sidebar_resize_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar_resize_focus.is_focused(window)
            || !self.sidebar_interactive()
            || event.keystroke.modifiers != gpui::Modifiers::default()
        {
            return;
        }
        let Some(side) = self.sidebar_preview else {
            return;
        };
        let arrow = match event.keystroke.key.as_str() {
            "left" => ResizeArrow::Left,
            "right" => ResizeArrow::Right,
            _ => return,
        };
        let (width, inset) = self.sidebar_window_budget(window);
        if let Some(changed) = self.sidebar_width.step(side, arrow, width, inset) {
            let cancelled = self.sidebar_grab.cancel_motion();
            cx.stop_propagation();
            if changed || cancelled {
                cx.notify();
            }
        }
    }

    fn sidebar_begin_grab(
        &mut self,
        side: PreviewSide,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_preview != Some(side)
            || !self.sidebar_interactive()
            || !window.is_window_active()
        {
            return;
        }
        let (width, inset) = self.sidebar_window_budget(window);
        if self.sidebar_grab.begin(
            self.sidebar_width,
            side,
            f32::from(event.position.x),
            width,
            inset,
        ) {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn sidebar_new_press(
        &mut self,
        event: &gpui::MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A new real left press supersedes an old grab whose release was
        // outside the window. Let this new press take its ordinary route.
        if event.button == gpui::MouseButton::Left && self.sidebar_grab.finish() {
            cx.notify();
        }
    }

    fn sidebar_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar_grab.blocks_pointer() {
            return;
        }
        let changed = match (event.pressed_button, self.sidebar_preview) {
            (None, _) => self.sidebar_grab.observe_no_buttons(),
            (Some(gpui::MouseButton::Left), Some(side))
                if self.sidebar_interactive() && window.is_window_active() =>
            {
                let (width, inset) = self.sidebar_window_budget(window);
                self.sidebar_grab.move_to(
                    &mut self.sidebar_width,
                    side,
                    f32::from(event.position.x),
                    width,
                    inset,
                )
            }
            _ => self.sidebar_grab.cancel_motion(),
        };
        cx.stop_propagation();
        if changed {
            cx.notify();
        }
    }

    fn sidebar_release(
        &mut self,
        event: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == gpui::MouseButton::Left && self.sidebar_grab.finish() {
            // Capture both inside and outside the panel; do not give the
            // engine a button-up for a down it never received.
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn sidebar_splitter(
        &self,
        side: PreviewSide,
        widths: SidebarWidthLayout,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        // Like the demo, the grip stays in the panel's inner 8 px padding.
        div()
            .id("stock-sidebar-width")
            .role(gpui::Role::Splitter)
            .aria_orientation(gpui::Orientation::Vertical)
            .aria_label("Ширина панели вкладок")
            .aria_value(format!("{} px", widths.current))
            .aria_numeric_value(f64::from(widths.current))
            .aria_numeric_value_step(f64::from(sidebar::WIDTH_STEP))
            .aria_min_numeric_value(f64::from(sidebar::MIN_WIDTH))
            .aria_max_numeric_value(f64::from(widths.maximum))
            .aria_keyshortcuts("ArrowLeft ArrowRight")
            .track_focus(&self.sidebar_resize_focus)
            .rounded(px(4.))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(|style| style.border_color(rgb(colors.accent)))
            .on_key_down(cx.listener(Self::sidebar_resize_key))
            .cursor(gpui::CursorStyle::ResizeColumn)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |page, event, window, cx| {
                    page.sidebar_begin_grab(side, event, window, cx)
                }),
            )
            .absolute()
            .when(side == PreviewSide::Left, |grip| grip.right_0())
            .when(side == PreviewSide::Right, |grip| grip.left_0())
            .top_0()
            .bottom_0()
            .w(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(2.))
                    .h(px(32.))
                    .rounded(px(1.))
                    .bg(rgb(colors.border)),
            )
    }

    fn sidebar_panel(
        &self,
        side: PreviewSide,
        presentation: SidebarPresentation,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let interactive = self.sidebar_interactive();
        let rail = presentation.is_rail();
        let toggle =
            sidebar::rail_toggle(presentation, colors).when(presentation.can_toggle(), |button| {
                button
                    .track_focus(&self.sidebar_toggle_focus)
                    .on_click(cx.listener(|page, event: &gpui::ClickEvent, window, cx| {
                        page.toggle_sidebar_rail(event.is_keyboard(), window, cx);
                    }))
            });
        sidebar::column(presentation.width(), colors)
            .id(match side {
                PreviewSide::Left => "left-sidebar-preview",
                PreviewSide::Right => "right-sidebar-preview",
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(rail, |header| header.justify_center())
                    .child(toggle)
                    .when(!rail, |header| {
                        header.child(
                            div()
                                .text_size(px(14.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child("Вкладки"),
                        )
                    }),
            )
            .child(self.sidebar_tabs(rail, colors, cx))
            .when_some(
                match presentation {
                    SidebarPresentation::Expanded(widths) if interactive => Some(widths),
                    _ => None,
                },
                |panel, widths| panel.child(self.sidebar_splitter(side, widths, colors, cx)),
            )
    }

    fn sidebar_close_route(&self) -> Option<StreamRoute> {
        // Closing metadata and hiding the retained view do not require a painted frame.
        if self.command_palette.is_open() || self.input.is_none() {
            return None;
        }
        let tab = sidebar::single_preview_tab(&self.browser, self.window_id, self.tab)?;
        Some(StreamRoute {
            binding: self.registry.for_tab(tab)?,
            epoch: self.registry.engine_epoch(),
        })
    }

    fn can_close_sidebar_tab(
        &self,
        opening: &FocusHandle,
        route: StreamRoute,
        window: &Window,
    ) -> bool {
        opening == &self.sidebar_close_focus
            && self.sidebar_layout(window).is_some()
            && !self.sidebar_grab.blocks_pointer()
            && self.sidebar_close_route() == Some(route)
    }

    fn sidebar_tabs(&self, rail: bool, colors: Palette, cx: &mut Context<Self>) -> gpui::Div {
        // Keep the action beside the tab list, not nested in an activatable tab.
        let group = div().flex().w_full().items_center();
        let row_bounds = self.tab_context.row.clone();
        let list = div()
            .on_children_prepainted(move |children, _, _| row_bounds.set(children.first().copied()))
            .id("stock-tabs-preview")
            .role(gpui::Role::TabList)
            .aria_orientation(gpui::Orientation::Vertical)
            .aria_label("Вертикальные вкладки")
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col();
        let Some(tab) = sidebar::single_preview_tab(&self.browser, self.window_id, self.tab) else {
            return group.child(list.when(!rail, |list| {
                list.child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(colors.secondary))
                        .child("Нет открытых вкладок"),
                )
            }));
        };
        let title = sidebar::confirmed_tab_title(&self.page_title);
        let activity = self.stock_tab_activity();
        let mark = (rail && activity.is_none()).then(|| sidebar::rail_tab_mark(&title));
        let interactive = self.sidebar_interactive();
        let row = sidebar::tab_row(
            "stock-preview-tab",
            title.clone().into(),
            TabRowStyle {
                selected: true,
                interactive,
                show_title: !rail,
                height: sidebar::STANDARD_ROW_HEIGHT,
                icon: None,
                activity,
            },
            colors,
        )
        .when_some(mark, |row, mark| {
            row.justify_center()
                .child(div().min_w_0().truncate().child(mark))
        })
        .when(interactive, |row| {
            row.on_click(cx.listener(move |page, _, window, cx| {
                if page.sidebar_presentation(window).is_some()
                    && sidebar::single_preview_tab(&page.browser, page.window_id, page.tab)
                        == Some(tab)
                    && page.sidebar_interactive()
                {
                    window.focus(&page.focus, cx);
                }
            }))
        });
        let menu_route = self.sidebar_close_route();
        let row = row.when_some(menu_route, |row, route| {
            tab_context::trigger(row, self, route, cx)
                .focus_visible(|style| style.border_color(rgb(colors.accent)))
        });
        let Some(route) = menu_route.filter(|_| !rail) else {
            return group.child(list.child(row));
        };
        let opening = self.sidebar_close_focus.clone();
        let close = sidebar::close_button(&opening, &title, colors).on_click(cx.listener(
            move |page, _, window, cx| {
                if page.can_close_sidebar_tab(&opening, route, window) {
                    page.close_tab(cx);
                    if page.closed {
                        window.focus(&page.address_focus, cx);
                    }
                }
            },
        ));
        group
            .rounded(px(12.))
            .bg(rgb(colors.active))
            .child(list.child(row))
            .child(close)
    }

    fn address_value(&self) -> &str {
        self.address_input.value(&self.address)
    }

    fn address_text(&self, focused: bool, colors: Palette) -> gpui::AnyElement {
        let value = self.address_value();
        let placeholder = value.is_empty();
        let text = if placeholder {
            "Введите адрес"
        } else {
            value
        }
        .to_owned();
        if !focused {
            return div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(placeholder, |label| label.text_color(rgb(colors.secondary)))
                .child(text)
                .into_any_element();
        }

        let selection = self.address_input.selection(&self.address);
        let head = self.address_input.selection_head(&self.address);
        gpui::canvas(
            move |_, window, _| {
                let style = window.text_style();
                let mut run = style.to_run(text.len());
                if placeholder {
                    run.color = rgb(colors.secondary).into();
                }
                let font_size = style.font_size.to_pixels(window.rem_size());
                window
                    .text_system()
                    .shape_line(text.into(), font_size, &[run], None)
            },
            move |bounds, line, window, cx| {
                let caret = line.x_for_index(head);
                let scroll = (caret + px(2.) - bounds.size.width).max(px(0.));
                let origin = bounds.origin - gpui::point(scroll, px(0.));
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    let x = origin.x + caret;
                    if !selection.is_empty() {
                        let start = origin.x + line.x_for_index(selection.start);
                        let end = origin.x + line.x_for_index(selection.end);
                        window.paint_quad(gpui::fill(
                            Bounds::new(
                                gpui::point(start.min(end), bounds.top()),
                                size((end - start).abs(), bounds.size.height),
                            ),
                            rgb(colors.active),
                        ));
                    }
                    let _ = line.paint(
                        origin,
                        bounds.size.height,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                    if selection.is_empty() {
                        window.paint_quad(gpui::fill(
                            Bounds::new(
                                gpui::point(x, bounds.top() + px(2.)),
                                size(px(2.), px(16.)),
                            ),
                            rgb(colors.accent),
                        ));
                    }
                });
            },
        )
        .flex_1()
        .min_w_0()
        .h(px(20.))
        .into_any_element()
    }

    fn edit_address(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if !self.address_focus.is_focused(window) {
            return;
        }
        if key.modifiers == gpui::Modifiers::control() {
            if key.key.eq_ignore_ascii_case("c") {
                if !event.is_held {
                    omnibox::clipboard::copy(&self.address_input, &self.address, cx);
                }
                cx.stop_propagation();
                return;
            }
            if key.key.eq_ignore_ascii_case("v") {
                if !event.is_held
                    && omnibox::clipboard::paste(&mut self.address_input, &self.address, cx)
                {
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
        }
        if key.modifiers.modified() && key.modifiers != gpui::Modifiers::shift() {
            return;
        }

        let edit = match (key.key.as_str(), key.modifiers.shift) {
            ("left", false) => Some(EditKey::Left),
            ("right", false) => Some(EditKey::Right),
            ("home", false) => Some(EditKey::Home),
            ("end", false) => Some(EditKey::End),
            ("left", true) => Some(EditKey::SelectLeft),
            ("right", true) => Some(EditKey::SelectRight),
            ("home", true) => Some(EditKey::SelectHome),
            ("end", true) => Some(EditKey::SelectEnd),
            ("backspace", false) => Some(EditKey::Backspace),
            ("delete", false) => Some(EditKey::Delete),
            _ => None,
        };
        if let Some(edit) = edit {
            self.address_input.edit(&self.address, edit);
        } else {
            match (key.key.as_str(), key.modifiers.shift) {
                ("escape", false) => {
                    self.address_input.cancel();
                    if !self.closed && self.frame.is_some() {
                        window.focus(&self.focus, cx);
                    }
                }
                ("enter", false) => {
                    if !event.is_held {
                        self.submit_address(cx);
                    }
                }
                ("space", _) => self.address_input.insert(&self.address, " "),
                _ => match &key.key_char {
                    Some(text) if !text.chars().any(char::is_control) => {
                        self.address_input.insert(&self.address, text);
                    }
                    _ => return,
                },
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn send(&self, c: Control) {
        send_control(self.input.as_ref(), self.closed, self.history, c);
    }
    fn can_change_zoom(&self) -> bool {
        can_change_zoom(self.closed, self.frame.is_some(), self.input.is_some())
    }

    fn change_zoom(&mut self, step: i16, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_change_zoom() {
            return;
        }
        let percent = next_zoom_percent(self.requested_zoom, step);
        if percent != self.requested_zoom
            && self
                .input
                .as_ref()
                .is_some_and(|tx| tx.try_send(Control::PageZoom(percent)).is_ok())
        {
            self.requested_zoom = percent;
            // Keep keyboard focus when the reset button disappears on confirmation.
            if percent == 100 && self.zoom_focus.is_focused(window) {
                window.focus(&self.focus, cx);
            }
        }
    }

    fn submit_address(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            self.status = "Сначала восстановите закрытую вкладку".into();
            cx.notify();
            return;
        }
        match omnibox::parse(self.address_value()) {
            Ok(Intent::Navigate(url)) => {
                let live = self.registry.for_tab(self.tab).map(|binding| StreamRoute {
                    binding,
                    epoch: self.registry.engine_epoch(),
                });
                match self.local_address.submit(
                    live,
                    self.input.as_ref(),
                    &url,
                    &mut self.address_input,
                ) {
                    Ok(()) => self.status.clear(),
                    Err(error) => self.status = error.status().into(),
                }
            }
            Ok(Intent::Search(_)) => {
                self.status = "Поиск отключён до проверки изоляции".into();
            }
            Err(error) => {
                self.status = match error {
                    omnibox::Error::Empty => "Введите адрес страницы",
                    omnibox::Error::Invalid => INVALID_ADDRESS_STATUS,
                    omnibox::Error::Unsupported => "Этот тип адреса не поддерживается",
                }
                .into();
            }
        }
        cx.notify();
    }
    fn pointer(&self, viewport: Viewport, pos: Point<Pixels>, tag: u8, delta: f32) {
        // WebContent's bubble listener runs before the chrome's move handler.
        if self.command_palette.is_open() || self.sidebar_grab.blocks_pointer() {
            return;
        }
        let scale = self.scale.get();
        if let Some((x, y)) = viewport.pointer(self.bounds.get(), pos, scale) {
            self.send(Control::Pointer(tag, x, y, delta * scale));
        }
    }
    fn close_tab(&mut self, cx: &mut Context<Self>) {
        match self.browser.dispatch(BrowserCommand::CloseTab {
            window_id: self.window_id,
            tab_id: self.tab,
        }) {
            Ok(_) => {
                self.closed = true;
                self.restore_offer = Some(retained_tab::RestoreOffer::default());
                self.title_changed = true;
                self.status = retained_tab::TAB_CLOSED_STATUS.into();
                self.send(Control::Hide);
                cx.notify();
            }
            Err(error) => self.status = format!("Не удалось закрыть вкладку: {error:?}"),
        }
    }

    fn restore_tab(&mut self, cx: &mut Context<Self>) {
        let show = self
            .input
            .as_ref()
            .filter(|_| self.registry.for_tab(self.tab).is_some())
            .map(|sender| (sender, Control::Show));
        let result =
            retained_tab::restore_retained_tab(&mut self.browser, self.window_id, self.tab, show);
        if result.is_ok() {
            self.closed = false;
            // A retained AE01 view and TabId survive restore. Its old button
            // and any mouse-down remembered for its element must not.
            self.sidebar_close_focus = cx.focus_handle().tab_stop(true);
            self.restore_offer = None;
            self.title_changed = true;
        }
        retained_tab::restore_status(&mut self.status, result);
        cx.notify();
    }

    fn can_offer_restore(&self) -> bool {
        retained_tab::can_offer_restore(
            &self.browser,
            self.window_id,
            self.tab,
            self.closed,
            self.input.is_some() && self.registry.for_tab(self.tab).is_some(),
        )
    }

    fn restore_button_context(&self) -> Option<toolbar::RestoreContext> {
        if !self.can_offer_restore() {
            return None;
        }
        Some(toolbar::RestoreContext {
            occurrence: self.restore_offer.clone()?,
            route: StreamRoute {
                binding: self.registry.for_tab(self.tab)?,
                epoch: self.registry.engine_epoch(),
            },
        })
    }

    fn stock_tab_activity(&self) -> Option<sidebar::TabActivity> {
        // The AE02 split preview does not own this AE01 stream. Closed tabs have no row.
        if self.engine_host.is_none()
            || sidebar::single_preview_tab(&self.browser, self.window_id, self.tab).is_none()
        {
            return None;
        }
        sidebar::TabActivity::for_open_view(
            self.input.is_some(),
            self.registry.for_tab(self.tab).is_some(),
            self.frame.is_some(),
            self.loading,
        )
    }

    fn content_surface(&self) -> ContentSurface {
        content_surface(
            self.closed,
            self.input.is_some(),
            self.registry.for_tab(self.tab).is_some(),
            self.frame.is_some(),
        )
    }

    fn engine_unavailable(
        &self,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .id("engine-unavailable")
            .role(gpui::Role::Group)
            .aria_label("Ошибка отображения страницы")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p(px(16.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(560.))
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(px(8.))
                            .rounded(px(18.))
                            .border_1()
                            .border_color(rgb(colors.border))
                            .bg(rgb(colors.surface))
                            .p(px(24.))
                            .child(
                                div()
                                    .id("engine-error-heading")
                                    .role(gpui::Role::Heading)
                                    .aria_level(1)
                                    .text_size(px(24.))
                                    .line_height(px(32.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Страница недоступна"),
                            )
                            .child(
                                div()
                                    .id("engine-error-detail")
                                    .role(gpui::Role::Status)
                                    .text_color(rgb(colors.secondary))
                                    .child(self.status.clone()),
                            )
                            .when(self.can_restart_engine(), |card| {
                                card.child(
                                    div()
                                        .id("restart-servo")
                                        .role(gpui::Role::Button)
                                        .aria_label("Открыть стартовую заново")
                                        .track_focus(&self.restart_focus)
                                        .cursor_pointer()
                                        .rounded(px(12.))
                                        .border_2()
                                        .border_color(gpui::transparent_black())
                                        .px(px(12.))
                                        .py(px(6.))
                                        .mt(px(8.))
                                        .bg(rgb(colors.active))
                                        .hover(|style| style.bg(rgb(colors.hover)))
                                        .focus_visible(|style| {
                                            style.border_color(rgb(colors.accent))
                                        })
                                        .on_click(cx.listener(|page, _, window, cx| {
                                            page.restart_engine(window, cx);
                                        }))
                                        .child("Открыть стартовую заново"),
                                )
                            }),
                    ),
            )
    }

    fn can_restart_engine(&self) -> bool {
        self.restart_ready
            && !self.closed
            && self.input.is_none()
            && self.registry.for_tab(self.tab).is_none()
    }

    fn restart_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.engine_host.is_none() {
            return;
        }
        if !self.can_restart_engine() {
            return;
        }
        self.restart_ready = false;
        let Ok(route) =
            StreamRoute::try_attach(&mut self.registry, &self.browser, self.window_id, self.tab)
        else {
            self.status = "Не удалось открыть стартовую страницу заново".into();
            cx.notify();
            return;
        };

        // This is a new local start page, not a replay into the new process.
        self.sidebar_close_focus = cx.focus_handle().tab_stop(true);
        self.address_input.cancel();
        self.requested_zoom = 100;
        self.page_zoom = 100;
        self.status = "Запускаем Servo…".into();
        window.focus(&self.address_focus, cx);
        self.start_stream(route, cx);
        cx.notify();
    }

    fn initial_browser(tab: TabId) -> (BrowserState, WindowId) {
        let profile_id = ProfileId::new(1).expect("nonzero profile ID");
        let workspace_id = WorkspaceId::new(1).expect("nonzero workspace ID");
        let window_id = WindowId::new(1).expect("nonzero window ID");
        let mut browser = BrowserState::default();
        browser
            .dispatch(BrowserCommand::CreateProfile {
                id: profile_id,
                name: "Default".into(),
            })
            .expect("create default profile");
        browser
            .dispatch(BrowserCommand::CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Personal".into(),
            })
            .expect("create default workspace");
        browser
            .dispatch(BrowserCommand::OpenWindow {
                id: window_id,
                profile_id,
                workspace_id,
            })
            .expect("open default window");
        browser
            .dispatch(BrowserCommand::OpenTab { id: tab, window_id })
            .expect("open initial tab");
        (browser, window_id)
    }

    fn new(
        tab: TabId,
        engine_host: impl Into<EngineLaunch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_mode(tab, LaunchMode::Ae01(engine_host.into()), window, cx)
    }

    fn new_with_mode(
        tab: TabId,
        mode: LaunchMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        let (engine_host, split_preview) = match mode {
            LaunchMode::Ae01(host) => (Some(host), None),
            LaunchMode::LocalSplit(launch) => (
                None,
                Some(cx.new(|cx| split_preview::Preview::new(launch, window, cx))),
            ),
        };
        let (browser, window_id) = Self::initial_browser(tab);
        let mut registry = Registry::default();
        let route = engine_host
            .as_ref()
            .map(|_| StreamRoute::attach(&mut registry, &browser, window_id, tab));
        let mut page = Self {
            tab,
            frame: None,
            frame_trace: std::rc::Weak::new(),
            status: String::new(),
            cursor: gpui::CursorStyle::Arrow,
            input: None,
            bounds: Rc::default(),
            last_size: Rc::new(Cell::new((0, 0, 0))),
            scale: Rc::new(Cell::new(1.0)),
            focus: cx.focus_handle().tab_stop(true),
            address_focus: cx.focus_handle().tab_stop(true),
            zoom_focus: cx.focus_handle().tab_stop(true),
            address: String::new(),
            address_input: Editor::default(),
            history: HistoryAvailability::default(),
            page_scroll_route: None,
            local_address: stock_address::LocalAddress::default(),
            page_title: String::new(),
            title_changed: true,
            viewport: Viewport::from_preference(std::env::var("AETHER_VIEWPORT").ok().as_deref()),
            toolbar_density: density::ToolbarDensity::from_preference(
                std::env::var("AETHER_TOOLBAR_DENSITY").ok().as_deref(),
            ),
            sidebar_preview: None,
            sidebar_width: SidebarWidth::default(),
            sidebar_grab: SidebarGrab::default(),
            sidebar_resize_focus: cx.focus_handle().tab_stop(true),
            sidebar_toggle_focus: cx.focus_handle().tab_stop(true),
            sidebar_tab_focus: cx.focus_handle().tab_stop(true),
            sidebar_close_focus: cx.focus_handle().tab_stop(true),
            tab_context: tab_context::TabContext::default(),
            sidebar_restore_splitter: false,
            appearance: appearance::ToolbarAppearance::new(cx),
            command_palette: command_palette::CommandPalette::new(cx),
            loading: false,
            requested_zoom: 100,
            page_zoom: 100,
            browser,
            registry,
            window_id,
            closed: false,
            restore_offer: None,
            theme: Theme::from_preference(std::env::var("AETHER_THEME").ok().as_deref()),
            use_inter: aether::theme::has_inter(&cx.text_system().all_font_names()),
            engine_host,
            split_preview,
            restart_focus: cx.focus_handle().tab_stop(true),
            restart_ready: false,
        };
        if let Some(route) = route {
            window.focus(&page.address_focus, cx);
            cx.on_focus(&page.focus, window, |this, _, _| {
                this.send(Control::Focus(true));
            })
            .detach();
            cx.on_blur(&page.focus, window, |this, _, _| {
                this.send(Control::Focus(false));
            })
            .detach();
            page.start_stream(route, cx);
        }
        page
    }

    fn start_stream(&mut self, route: StreamRoute, cx: &mut Context<Self>) {
        let Some(engine_host) = self.engine_host.clone() else {
            return;
        };
        let report_history = engine_host.report_history;
        self.local_address = stock_address::LocalAddress::connected(route);
        let page_scroll_keys = engine_host.requests_page_scroll_keys();
        self.history = HistoryAvailability::Unknown;
        self.page_scroll_route = None;
        // The receive task owns the trace; the retired stream cannot keep it alive.
        let trace =
            std::env::var_os("AETHER_FRAME_TRACE").map(|_| Rc::new(frame_trace::Trace::default()));
        self.frame_trace = trace.as_ref().map(Rc::downgrade).unwrap_or_default();
        let engine_session::EngineSession {
            commands,
            packets,
            stopped,
        } = engine_session::EngineSession::spawn(engine_host);
        self.input = Some(commands);
        cx.spawn(async move |this, cx| {
            while let Ok(packet) = packets.recv().await {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                if !this
                    .update(cx, |this, cx| {
                        if !route.current(&this.registry, this.tab) {
                            return false;
                        }
                        match packet {
                            Packet::Event(s) => {
                                if let Some(value) = s.strip_prefix("AETHER_URL=") {
                                    this.local_address.report(
                                        route,
                                        value,
                                        &mut this.address,
                                        &mut this.address_input,
                                    );
                                } else if let Some(title) = s.strip_prefix("AETHER_TITLE=") {
                                    this.page_title =
                                        aether::chrome_title::display_text(title).into_owned();
                                    this.title_changed = true;
                                } else if let Some(loading) = s
                                    .strip_prefix("AETHER_LOAD=")
                                    .and_then(stock_notice::loading)
                                {
                                    this.loading = loading;
                                    if this.loading && !this.closed {
                                        this.status.clear();
                                    }
                                } else if let Some(value) = s.strip_prefix("AETHER_HISTORY=") {
                                    if report_history {
                                        this.history.report(value);
                                    }
                                } else if s == PAGE_SCROLL_KEYS_EVENT {
                                    if page_scroll_keys {
                                        this.page_scroll_route = Some(route);
                                    }
                                } else if let Some(value) = s.strip_prefix("AETHER_ZOOM=") {
                                    if let Ok(percent) = value.parse::<u16>()
                                        && (MIN_PAGE_ZOOM..=MAX_PAGE_ZOOM).contains(&percent)
                                    {
                                        this.page_zoom = percent;
                                    }
                                } else if let Some(cursor) = cursor_style(&s) {
                                    this.cursor = cursor;
                                } else {
                                    stock_notice::apply(&s, &mut this.status, &mut this.loading);
                                }
                            }
                            Packet::Frame {
                                width,
                                height,
                                rgba,
                            } => {
                                if let Some(trace) = &trace {
                                    trace.received(width, height, rgba.len(), this.closed);
                                }
                                let buffer =
                                    image::RgbaImage::from_raw(width, height, rgba).unwrap();
                                let img = gpui::RenderImage::new(vec![image::Frame::new(buffer)]);
                                if let Some(old) = this.frame.replace(Arc::new(img)) {
                                    cx.drop_image(old, None);
                                }
                            }
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                {
                    return;
                }
            }
            let retired_epoch = this
                .update(cx, |this, cx| {
                    if !route.retire(&mut this.registry, this.tab) {
                        return None;
                    }
                    this.input = None;
                    this.history = HistoryAvailability::Unknown;
                    this.page_scroll_route = None;
                    this.restart_ready = false;
                    this.local_address = stock_address::LocalAddress::default();
                    this.address.clear();
                    this.page_title.clear();
                    this.title_changed = true;
                    this.loading = false;
                    this.cursor = gpui::CursorStyle::Arrow;
                    this.bounds.set(Bounds::default());
                    this.last_size.set((0, 0, 0));
                    this.scale.set(1.);
                    if let Some(frame) = this.frame.take() {
                        cx.drop_image(frame, None);
                    }
                    this.status = "Нет связи с Servo".into();
                    cx.notify();
                    let epoch = this.registry.engine_epoch();
                    (epoch != route.epoch).then_some(epoch)
                })
                .ok()
                .flatten();
            drop(trace);
            if let Some(epoch) = retired_epoch
                && matches!(
                    stopped.recv().await,
                    Ok(engine_session::StopReceipt::Reaped)
                )
            {
                let _ = this.update(cx, |this, cx| {
                    if this.registry.engine_epoch() == epoch
                        && this.registry.for_tab(this.tab).is_none()
                        && this.input.is_none()
                        && !this.closed
                    {
                        this.restart_ready = true;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

/// AE01 carries a single WebView per child stream. The desktop, not the
/// incoming packet, owns the route. A retained hidden tab keeps its binding.
#[derive(Clone, Copy, PartialEq, Eq)]
struct StreamRoute {
    binding: Binding,
    epoch: EngineEpoch,
}

impl StreamRoute {
    fn attach(
        registry: &mut Registry,
        browser: &BrowserState,
        window: WindowId,
        tab: TabId,
    ) -> Self {
        Self::try_attach(registry, browser, window, tab)
            .expect("initial tab belongs to this window")
    }

    fn try_attach(
        registry: &mut Registry,
        browser: &BrowserState,
        window: WindowId,
        tab: TabId,
    ) -> Result<Self, RegistryError> {
        let view = ViewId::new(1).expect("single AE01 view");
        Ok(Self {
            binding: registry.bind(browser, window, tab, view)?,
            epoch: registry.engine_epoch(),
        })
    }

    fn current(self, registry: &Registry, tab: TabId) -> bool {
        registry.engine_epoch() == self.epoch
            && self.binding.tab() == tab
            && registry.lookup(self.binding.view()) == Some(self.binding)
    }

    fn retire(self, registry: &mut Registry, tab: TabId) -> bool {
        if !self.current(registry, tab) {
            return false;
        }
        // Fail closed on sequence exhaustion: this stream has exactly one view.
        registry
            .invalidate_engine(self.epoch)
            .unwrap_or_else(|_| registry.detach(self.binding))
    }
}

fn allows_local_navigation(current: &url::Url, target: &url::Url) -> bool {
    target.origin() == current.origin()
        && target.scheme() == "http"
        && target.host_str() == Some("127.0.0.1")
        && target.username().is_empty()
        && target.password().is_none()
}

fn servo_wheel_delta(delta: Pixels) -> f32 {
    f32::from(delta)
}

#[path = "stock_notice.rs"]
mod stock_notice;

fn cursor_style(event: &str) -> Option<gpui::CursorStyle> {
    use gpui::CursorStyle as G;
    let name = event.strip_prefix("Cursor(")?.strip_suffix(')')?;
    Some(match name {
        "Default" | "None" | "Progress" | "Wait" | "Help" | "Cell" | "Move" | "NoDrop"
        | "AllScroll" | "ZoomIn" | "ZoomOut" => G::Arrow,
        "Pointer" => G::PointingHand,
        "ContextMenu" => G::ContextualMenu,
        "Crosshair" => G::Crosshair,
        "Text" => G::IBeam,
        "VerticalText" => G::IBeamCursorForVerticalLayout,
        "Alias" => G::DragLink,
        "Copy" => G::DragCopy,
        "NotAllowed" => G::OperationNotAllowed,
        "Grab" => G::OpenHand,
        "Grabbing" => G::ClosedHand,
        "EResize" => G::ResizeLeftRight,
        "NResize" => G::ResizeUp,
        "NeResize" => G::ResizeUpRightDownLeft,
        "NwResize" => G::ResizeUpLeftDownRight,
        "SResize" => G::ResizeDown,
        "SeResize" => G::ResizeUpLeftDownRight,
        "SwResize" => G::ResizeUpRightDownLeft,
        "WResize" => G::ResizeLeft,
        "EwResize" => G::ResizeLeftRight,
        "NsResize" => G::ResizeUpDown,
        "NeswResize" => G::ResizeUpLeftDownRight,
        "NwseResize" => G::ResizeUpRightDownLeft,
        "ColResize" => G::ResizeColumn,
        "RowResize" => G::ResizeRow,
        _ => return None,
    })
}

#[cfg(test)]
mod history_availability_tests {
    use super::*;
    use std::sync::mpsc::{self, TryRecvError};

    #[test]
    fn availability_only_uses_exact_servo_snapshots() {
        let mut history = HistoryAvailability::default();
        for (wire, back, forward) in [
            ("?", true, true),
            ("00", false, false),
            ("10", true, false),
            ("01", false, true),
            ("11", true, true),
        ] {
            history.report(wire);
            assert_eq!(history.allows(&Control::Back), back);
            assert_eq!(history.allows(&Control::Forward), forward);
        }
        history.report("10");
        for malformed in [" 00", "1", "10 ", "2?", ""] {
            history.report(malformed);
            assert!(history.allows(&Control::Back));
            assert!(!history.allows(&Control::Forward));
        }
    }

    #[test]
    fn retained_view_keeps_its_snapshot_through_a_delayed_unknown_report() {
        let mut history = HistoryAvailability::default();
        history.report("01");
        history.report("?"); // Hide: same route, no visible snapshot.
        let (send, receive) = mpsc::sync_channel(4);
        send_control(Some(&send), true, history, Control::Forward);
        assert_eq!(receive.try_recv(), Err(TryRecvError::Empty));

        let closed = false; // Restore; an older hidden report arrives afterwards.
        history.report("?");
        send_control(Some(&send), closed, history, Control::Back);
        assert_eq!(receive.try_recv(), Err(TryRecvError::Empty));
        send_control(Some(&send), closed, history, Control::Forward);
        assert_eq!(receive.try_recv(), Ok(Control::Forward));

        history.report("10");
        send_control(Some(&send), closed, history, Control::Back);
        assert_eq!(receive.try_recv(), Ok(Control::Back));
        send_control(Some(&send), closed, history, Control::Forward);
        assert_eq!(receive.try_recv(), Err(TryRecvError::Empty));

        let mut restarted = HistoryAvailability::default();
        restarted.report("?");
        assert_eq!(restarted, HistoryAvailability::Unknown);
        send_control(Some(&send), closed, restarted, Control::Forward);
        assert_eq!(receive.try_recv(), Ok(Control::Forward));
    }

    #[test]
    fn only_history_controls_use_this_queue_gate() {
        let mut history = HistoryAvailability::default();
        history.report("00");
        let (send, receive) = mpsc::sync_channel(4);
        send_control(Some(&send), false, history, Control::Back);
        send_control(Some(&send), false, history, Control::Forward);
        assert_eq!(receive.try_recv(), Err(TryRecvError::Empty));
        send_control(Some(&send), false, history, Control::Reload);
        assert_eq!(receive.try_recv(), Ok(Control::Reload));
    }
}

#[cfg(test)]
mod content_surface_tests {
    use super::{ContentSurface, content_surface};

    #[test]
    fn only_a_retired_open_surface_uses_the_error_screen() {
        use ContentSurface::*;

        // No frame yet, but an owned engine and binding are already present.
        assert_eq!(content_surface(false, true, true, false), AwaitingFrame);
        assert_eq!(content_surface(false, true, true, true), Live);
        // Losing the input channel alone is not a confirmed retirement.
        assert_eq!(content_surface(false, false, true, false), AwaitingFrame);
        assert_eq!(content_surface(false, false, false, false), Unavailable);
        // A stale snapshot cannot mask the disconnected state.
        assert_eq!(content_surface(false, false, false, true), Unavailable);
        assert_eq!(content_surface(true, false, false, false), Closed);
        assert_eq!(content_surface(true, true, true, true), Closed);
    }
}

#[cfg(test)]
mod stream_route_tests {
    use super::*;

    #[test]
    fn old_stream_and_wrong_tab_cannot_retire_a_live_binding() {
        let tab = TabId::new(1).unwrap();
        let other = TabId::new(2).unwrap();
        let (browser, owner) = StartPage::initial_browser(tab);
        let mut registry = Registry::default();
        let initial = StreamRoute::attach(&mut registry, &browser, owner, tab);
        assert!(initial.current(&registry, tab));
        assert!(!initial.current(&registry, other));
        assert!(!initial.retire(&mut registry, other));

        // Reusing a view ID within one engine changes the binding generation.
        assert!(registry.detach(initial.binding));
        let next = StreamRoute::attach(&mut registry, &browser, owner, tab);
        assert_eq!(next.epoch, initial.epoch);
        assert!(!initial.current(&registry, tab));
        assert!(!initial.retire(&mut registry, tab));
        let pending = registry.navigate(next.binding).unwrap();
        assert!(next.retire(&mut registry, tab));

        let replacement = StreamRoute::attach(&mut registry, &browser, owner, tab);
        assert_ne!(replacement.epoch, next.epoch);
        assert!(!next.retire(&mut registry, tab));
        assert!(!registry.complete(pending));
        assert!(replacement.current(&registry, tab));
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn address_submission_waits_for_the_engine_url() {
        let start = url::Url::parse("http://127.0.0.1:8080/").unwrap();
        let about = start.join("about").unwrap();
        let mut current = start.to_string();
        let mut draft = Editor::default();
        draft.insert("", about.as_str());
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);

        assert_eq!(enqueue_address(Some(&sender), &about, &mut draft), Ok(()));
        assert_eq!(
            receiver.try_recv().unwrap(),
            Control::Navigate(about.to_string())
        );
        assert_eq!(draft.value(&current), start.as_str());
        assert_eq!(current, start.as_str());

        confirm_address(&mut current, &mut draft, &about);
        assert_eq!(current, about.as_str());
    }

    #[test]
    fn address_submission_retains_a_draft_if_the_queue_rejects_it() {
        let about = url::Url::parse("http://127.0.0.1:8080/about").unwrap();
        let mut draft = Editor::default();
        draft.insert("", about.as_str());
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        sender.try_send(Control::Reload).unwrap();

        assert_eq!(
            enqueue_address(Some(&sender), &about, &mut draft),
            Err(AddressQueueError::Busy)
        );
        assert_eq!(draft.value(""), about.as_str());
        assert_eq!(receiver.try_recv().unwrap(), Control::Reload);

        drop(receiver);
        for sender in [Some(&sender), None] {
            assert_eq!(
                enqueue_address(sender, &about, &mut draft),
                Err(AddressQueueError::Disconnected)
            );
            assert_eq!(draft.value(""), about.as_str());
        }
    }

    #[test]
    fn invalid_canonical_address_leaves_draft_and_queue_available_for_correction() {
        let start = url::Url::parse("http://127.0.0.1:8080/").unwrap();
        let about = start.join("about").unwrap();
        let mut confirmed = start.to_string();
        let mut draft = Editor::default();
        let typed = format!("{}{}", start.as_str(), "é".repeat(400));
        assert!(Control::can_encode_navigation(&typed));
        draft.select_all();
        draft.insert(&confirmed, &typed);
        draft.edit(&confirmed, omnibox::EditKey::Left);
        let caret = draft.selection(&confirmed);
        let Intent::Navigate(canonical) = omnibox::parse(draft.value(&confirmed)).unwrap() else {
            panic!("expected an ordinary local URL");
        };
        assert!(allows_local_navigation(&start, &canonical));
        assert!(!Control::can_encode_navigation(canonical.as_str()));

        // This is only an in-memory queue, not a Servo process or wire stream.
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        for input in [Some(&sender), None] {
            assert_eq!(
                enqueue_address(input, &canonical, &mut draft),
                Err(AddressQueueError::Invalid)
            );
            assert!(
                draft.value(&confirmed) == typed,
                "invalid submit must retain the draft"
            );
            assert_eq!(draft.selection(&confirmed), caret);
            assert_eq!(confirmed, start.as_str());
            assert_eq!(
                receiver.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            );
        }
        sender.try_send(Control::Reload).unwrap();
        assert_eq!(
            enqueue_address(Some(&sender), &canonical, &mut draft),
            Err(AddressQueueError::Invalid)
        );
        assert!(
            draft.value(&confirmed) == typed,
            "invalid submit must retain the draft"
        );
        assert_eq!(draft.selection(&confirmed), caret);
        assert_eq!(receiver.try_recv().unwrap(), Control::Reload);

        draft.select_all();
        draft.insert(&confirmed, about.as_str());
        assert_eq!(enqueue_address(Some(&sender), &about, &mut draft), Ok(()));
        assert_eq!(
            receiver.try_recv().unwrap(),
            Control::Navigate(about.to_string())
        );
        assert_eq!(confirmed, start.as_str());
        confirm_address(&mut confirmed, &mut draft, &about);
        assert_eq!(confirmed, about.as_str());
    }

    #[test]
    fn address_bar_allows_only_the_current_local_origin() {
        let current = url::Url::parse("http://127.0.0.1:8080/").unwrap();
        assert!(allows_local_navigation(
            &current,
            &url::Url::parse("http://127.0.0.1:8080/about?q=local").unwrap()
        ));
        for denied in [
            "https://127.0.0.1:8080/",
            "http://127.0.0.1:8081/",
            "http://localhost:8080/",
            "http://127.0.0.1:8080@attacker.example/",
        ] {
            assert!(
                !allows_local_navigation(&current, &url::Url::parse(denied).unwrap()),
                "accepted {denied}"
            );
        }
    }
}

#[cfg(test)]
mod page_zoom_tests {
    use super::*;

    #[test]
    fn zoom_shortcuts_require_control_or_command_without_altgr() {
        for (key, step) in [
            ("ctrl-=", 10),
            ("ctrl-shift-=", 10),
            ("cmd-=", 10),
            ("ctrl--", -10),
            ("cmd--", -10),
            ("ctrl-0", 0),
        ] {
            assert_eq!(
                page_zoom_step(&gpui::Keystroke::parse(key).unwrap()),
                Some(step),
                "{key}"
            );
        }
        for key in [
            "=",
            "alt-=",
            "ctrl-alt-=",
            "ctrl-shift-0",
            "ctrl-l",
            "ctrl-r",
        ] {
            assert_eq!(
                page_zoom_step(&gpui::Keystroke::parse(key).unwrap()),
                None,
                "{key}"
            );
        }
    }

    #[test]
    fn zoom_requires_an_open_tab_live_frame_and_engine_connection() {
        assert!(can_change_zoom(false, true, true));
        assert!(!can_change_zoom(true, true, true), "closed tab");
        assert!(!can_change_zoom(false, false, true), "no live frame");
        assert!(
            !can_change_zoom(false, true, false),
            "disconnected with a stale frame"
        );
        assert!(!can_change_zoom(false, false, false), "retired view");
    }

    #[test]
    fn page_zoom_has_safe_bounds_and_a_reset() {
        assert_eq!(next_zoom_percent(50, -10), 50);
        assert_eq!(next_zoom_percent(100, 10), 110);
        assert_eq!(next_zoom_percent(300, 10), 300);
        assert_eq!(next_zoom_percent(170, 0), 100);
    }
}

#[cfg(test)]
mod reload_shortcut_tests {
    use super::*;

    #[test]
    fn confirming_the_same_url_keeps_a_draft_but_navigation_discards_it() {
        let start = url::Url::parse("http://127.0.0.1:8000/").unwrap();
        let about = start.join("about").unwrap();
        let mut current = start.to_string();
        let mut draft = Editor::default();
        draft.insert("", "unfinished text");

        confirm_address(&mut current, &mut draft, &start);
        assert_eq!(current, start.as_str());
        assert_eq!(draft.value(&current), "unfinished text");

        confirm_address(&mut current, &mut draft, &about);
        assert_eq!(current, about.as_str());
        assert_eq!(draft.value(&current), about.as_str());
    }

    #[test]
    fn reload_accepts_f5_and_the_platform_primary_modifier() {
        for (macos, input) in [(false, "ctrl-r"), (true, "cmd-r")] {
            let key = gpui::Keystroke::parse(input).unwrap();
            assert!(is_reload_shortcut(&key, macos));
            assert!(!is_reload_shortcut(&key, !macos));
            assert!(is_reload_shortcut(
                &gpui::Keystroke::parse("f5").unwrap(),
                macos
            ));
        }
    }

    #[test]
    fn reload_leaves_altgr_other_commands_and_modified_f5_alone() {
        for input in [
            "r",
            "shift-r",
            "ctrl-alt-r",
            "alt-cmd-r",
            "ctrl-shift-r",
            "cmd-shift-r",
            "ctrl-cmd-r",
            "fn-ctrl-r",
            "ctrl-f5",
            "cmd-f5",
            "alt-f5",
            "shift-f5",
            "ctrl-w",
            "ctrl-l",
            "cmd-0",
            "alt-left",
            "alt-right",
        ] {
            let key = gpui::Keystroke::parse(input).unwrap();
            for macos in [false, true] {
                assert!(!is_reload_shortcut(&key, macos), "{input}");
            }
        }
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::*;

    #[test]
    fn maps_servo_cursor_events_and_ignores_other_engine_events() {
        assert_eq!(
            cursor_style("Cursor(Pointer)"),
            Some(gpui::CursorStyle::PointingHand)
        );
        assert_eq!(cursor_style("Cursor(Text)"), Some(gpui::CursorStyle::IBeam));
        assert_eq!(
            cursor_style("Cursor(Default)"),
            Some(gpui::CursorStyle::Arrow)
        );
        assert_eq!(cursor_style("Title(Some page)"), None);
        assert_eq!(cursor_style("Cursor(unknown)"), None);
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    #[test]
    fn preserves_gpui_scroll_direction_for_servo() {
        assert_eq!(servo_wheel_delta(px(12.)), 12.);
        assert_eq!(servo_wheel_delta(px(-12.)), -12.);
    }
}

#[cfg(test)]
mod tab_shortcut_tests {
    use super::*;

    #[test]
    fn tab_shortcuts_match_the_host_modifier() {
        for (macos, close, restore) in [
            (false, "ctrl-w", "ctrl-shift-t"),
            (true, "cmd-w", "cmd-shift-t"),
        ] {
            for (key, action) in [(close, TabShortcut::Close), (restore, TabShortcut::Restore)] {
                let key = gpui::Keystroke::parse(key).unwrap();
                assert_eq!(tab_shortcut(&key, macos), Some(action));
                assert_eq!(tab_shortcut(&key, !macos), None);
            }
        }
    }

    #[test]
    fn tab_shortcuts_leave_other_commands_text_and_altgr_alone() {
        for input in [
            "w",
            "t",
            "shift-t",
            "ctrl-t",
            "cmd-t",
            "ctrl-shift-w",
            "cmd-shift-w",
            "ctrl-alt-w",
            "ctrl-alt-shift-t",
            "alt-cmd-w",
            "alt-shift-cmd-t",
            "ctrl-cmd-w",
            "ctrl-shift-cmd-t",
            "fn-ctrl-w",
            "fn-cmd-shift-t",
            "ctrl-l",
            "cmd-r",
            "ctrl-0",
        ] {
            let key = gpui::Keystroke::parse(input).unwrap();
            for macos in [false, true] {
                assert_eq!(tab_shortcut(&key, macos), None, "{input}");
            }
        }
    }
}

#[cfg(test)]
mod fullscreen_shortcut_tests {
    use super::*;

    #[test]
    fn fullscreen_accepts_only_the_native_window_shortcut() {
        assert!(is_fullscreen_shortcut(
            &gpui::Keystroke::parse("f11").unwrap(),
            false
        ));
        assert!(is_fullscreen_shortcut(
            &gpui::Keystroke::parse("ctrl-cmd-f").unwrap(),
            true
        ));

        for key in [
            "f",
            "ctrl-f",
            "cmd-f",
            "ctrl-cmd-f",
            "ctrl-f11",
            "alt-f11",
            "shift-f11",
        ] {
            assert!(
                !is_fullscreen_shortcut(&gpui::Keystroke::parse(key).unwrap(), false),
                "{key}"
            );
        }
        for key in [
            "f11",
            "ctrl-f",
            "cmd-f",
            "ctrl-shift-cmd-f",
            "ctrl-alt-cmd-f",
        ] {
            assert!(
                !is_fullscreen_shortcut(&gpui::Keystroke::parse(key).unwrap(), true),
                "{key}"
            );
        }
    }
}

#[cfg(test)]
mod address_focus_tests {
    use super::*;

    #[test]
    fn history_shortcuts_require_only_alt() {
        for (key, action) in [("alt-left", Control::Back), ("alt-right", Control::Forward)] {
            let mut arrow = gpui::Keystroke::parse(key).unwrap();
            assert_eq!(history_shortcut(&arrow), Some(action));
            arrow.modifiers.function = true;
            assert_eq!(history_shortcut(&arrow), None);
        }
        for key in [
            "left",
            "right",
            "ctrl-left",
            "ctrl-right",
            "alt-shift-left",
            "alt-shift-right",
            "ctrl-alt-left",
            "ctrl-alt-right",
            "alt-cmd-left",
            "alt-cmd-right",
            "alt-l",
        ] {
            assert_eq!(
                history_shortcut(&gpui::Keystroke::parse(key).unwrap()),
                None,
                "{key}"
            );
        }
    }

    #[test]
    fn address_shortcut_requires_only_the_host_modifier() {
        for (primary, key, wrong) in [
            (gpui::Modifiers::control(), "ctrl-l", "cmd-l"),
            (gpui::Modifiers::command(), "cmd-l", "ctrl-l"),
        ] {
            let mut valid = gpui::Keystroke::parse(key).unwrap();
            assert!(is_address_shortcut(&valid, primary));
            valid.modifiers.function = true;
            assert!(!is_address_shortcut(&valid, primary));
            for other in [
                wrong,
                "l",
                "alt-l",
                "ctrl-alt-l",
                "ctrl-shift-l",
                "ctrl-cmd-l",
                "ctrl-r",
            ] {
                assert!(
                    !is_address_shortcut(&gpui::Keystroke::parse(other).unwrap(), primary),
                    "{other}"
                );
            }
        }
    }
}

#[cfg(test)]
mod viewport_input_tests {
    use super::*;
    use gpui::point;

    #[test]
    fn page_edit_keys_require_visible_focused_content_and_no_modifiers() {
        for (name, action) in [
            ("left", Control::ArrowLeft),
            ("right", Control::ArrowRight),
            ("delete", Control::Delete),
        ] {
            let key = gpui::Keystroke::parse(name).unwrap();
            assert_eq!(web_edit_key(&key, true, true), Some(action));
            assert_eq!(web_edit_key(&key, false, true), None);
            assert_eq!(web_edit_key(&key, true, false), None);
            for shortcut in ["ctrl-a", "cmd-a", "alt-a", "shift-a", "ctrl-alt-a"] {
                let mut modified = key.clone();
                modified.modifiers = gpui::Keystroke::parse(shortcut).unwrap().modifiers;
                assert_eq!(web_edit_key(&modified, true, true), None);
            }
        }
        for name in ["enter", "backspace", "a", "f5"] {
            let key = gpui::Keystroke::parse(name).unwrap();
            assert_eq!(web_edit_key(&key, true, true), None);
        }
    }

    #[test]
    fn page_scroll_keys_require_plain_keys_and_confirmed_live_content_focus() {
        for (name, command) in [("pageup", Control::PageUp), ("pagedown", Control::PageDown)] {
            let key = gpui::Keystroke::parse(name).unwrap();
            assert_eq!(web_scroll_key(&key, true, true, true), Some(command));
            assert_eq!(web_scroll_key(&key, false, true, true), None);
            assert_eq!(web_scroll_key(&key, true, false, true), None);
            assert_eq!(web_scroll_key(&key, true, true, false), None);
            for modified in [
                gpui::Modifiers {
                    control: true,
                    ..Default::default()
                },
                gpui::Modifiers {
                    alt: true,
                    ..Default::default()
                },
                gpui::Modifiers {
                    shift: true,
                    ..Default::default()
                },
                gpui::Modifiers {
                    platform: true,
                    ..Default::default()
                },
                gpui::Modifiers {
                    function: true,
                    ..Default::default()
                },
            ] {
                let mut key = key.clone();
                key.modifiers = modified;
                assert_eq!(web_scroll_key(&key, true, true, true), None);
            }
        }
        let ordinary = gpui::Keystroke::parse("down").unwrap();
        assert_eq!(web_scroll_key(&ordinary, true, true, true), None);
    }

    fn viewport() -> Bounds<Pixels> {
        Bounds {
            origin: point(px(8.), px(60.)),
            size: size(px(120.), px(100.)),
        }
    }

    #[test]
    fn profiles_match_the_design_and_fullscreen_drops_the_frame() {
        for (value, inset, radius) in [
            (None, 8., 14.),
            (Some("soft"), 8., 14.),
            (Some("compact"), 4., 10.),
            (Some("spacious"), 16., 20.),
            (Some("flush"), 0., 0.),
            (Some("invalid"), 8., 14.),
        ] {
            let selected = Viewport::from_preference(value);
            assert_eq!(selected.for_window(false), Viewport { inset, radius });
            assert_eq!(selected.for_window(true), Viewport::FLUSH);
            assert_eq!(selected.for_window(false), selected);
        }
    }

    #[test]
    fn paint_radius_also_controls_hit_testing() {
        let bounds = viewport();
        let corner = bounds.origin;
        let near = point(px(12.), px(64.));
        assert_eq!(Viewport::FLUSH.pointer(bounds, corner, 2.), Some((0., 0.)));
        assert_eq!(Viewport::COMPACT.pointer(bounds, near, 2.), Some((8., 8.)));
        assert_eq!(Viewport::SPACIOUS.pointer(bounds, near, 2.), None);
        assert_eq!(
            Viewport::SPACIOUS
                .for_window(true)
                .pointer(bounds, near, 2.),
            Some((8., 8.))
        );
    }

    #[test]
    fn window_title_never_shows_a_hidden_tab_or_control_characters() {
        assert_eq!(window_title("   ", false), "Aether");
        assert_eq!(window_title("Aether", false), "Aether");
        assert_eq!(window_title("One\nTwo\0", false), "Aether · One Two");
        assert_eq!(window_title("One", true), "Aether");
        // The same ordinary two words must remain on one line throughout chrome.
        let words = "Тема\u{2028}две\u{2067}строки\u{2069}";
        assert_eq!(window_title(words, false), "Aether · Тема две строки");
        assert_eq!(sidebar::confirmed_tab_title(words), "Тема две строки");
    }

    #[test]
    fn pointer_offsets_from_the_inset_viewport_and_scales_once() {
        let bounds = viewport();
        let pos = point(px(48.), px(90.));
        assert_eq!(Viewport::SOFT.pointer(bounds, pos, 1.), Some((40., 30.)));
        assert_eq!(Viewport::SOFT.pointer(bounds, pos, 2.), Some((80., 60.)));
    }

    #[test]
    fn pointer_rejects_gutters_and_rounded_cutouts() {
        let bounds = viewport();
        for pos in [
            (7., 100.),
            (50., 59.),
            (8., 60.),
            (127., 159.),
            (128., 110.),
        ] {
            assert_eq!(
                Viewport::SOFT.pointer(bounds, point(px(pos.0), px(pos.1)), 1.),
                None
            );
        }
        assert_eq!(
            Viewport::SOFT.pointer(bounds, point(px(8.), px(82.)), 1.),
            Some((0., 22.))
        );
        let tiny = Bounds {
            size: size(px(6.), px(6.)),
            ..bounds
        };
        assert_eq!(
            Viewport::SOFT.pointer(tiny, point(px(11.), px(63.)), 1.),
            Some((3., 3.))
        );
    }
}
