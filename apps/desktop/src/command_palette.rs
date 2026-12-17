//! The native command palette lists only available browser actions.

const SIDE_INSET: f32 = 8.;
const DIALOG_WIDTH: f32 = 640.;

fn dialog_width(viewport_width: f32) -> f32 {
    (viewport_width - 2. * SIDE_INSET).clamp(0., DIALOG_WIDTH)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Command {
    Reload,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    Back,
    Forward,
}

impl Command {
    const ALL: [Self; 6] = [
        Self::Reload,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ResetZoom,
        Self::Back,
        Self::Forward,
    ];

    fn is_history(self) -> bool {
        matches!(self, Self::Back | Self::Forward)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Reload => "Обновить страницу",
            Self::ZoomIn => "Увеличить масштаб",
            Self::ZoomOut => "Уменьшить масштаб",
            Self::ResetZoom => "Сбросить масштаб",
            Self::Back => "Назад",
            Self::Forward => "Вперёд",
        }
    }
}

#[derive(Clone, Copy)]
struct HistoryDirections {
    back: bool,
    forward: bool,
}

#[derive(Clone, Copy)]
struct PageActions {
    live: bool,
    zoom: u16,
    min_zoom: u16,
    max_zoom: u16,
    history: Option<HistoryDirections>,
}

// Bind a selected or rendered history action to the view it was offered for.
#[derive(Clone, Copy)]
struct Offer<B> {
    command: Command,
    binding: Option<B>,
}

impl<B: Copy + Eq> Offer<B> {
    fn targets(self, current: Option<B>) -> bool {
        !self.command.is_history() || current.is_some() && self.binding == current
    }

    fn dispatchable(self, choices: &[Command], current: Option<B>) -> bool {
        self.targets(current) && choices.contains(&self.command)
    }
}

fn commands(query: &str, page: PageActions) -> Vec<Command> {
    if !page.live {
        return Vec::new();
    }
    let query = query.to_lowercase();
    Command::ALL
        .into_iter()
        .filter(|command| match command {
            Command::Reload => true,
            Command::ZoomIn => page.zoom < page.max_zoom,
            Command::ZoomOut => page.zoom > page.min_zoom,
            Command::ResetZoom => page.zoom != 100,
            Command::Back => page.history.is_some_and(|history| history.back),
            Command::Forward => page.history.is_some_and(|history| history.forward),
        })
        .filter(|command| {
            let label = command.label().to_lowercase();
            query.split_whitespace().all(|word| label.contains(word))
        })
        .collect()
}

fn step(choices: &[Command], current: Option<Command>, forward: bool) -> Option<Command> {
    let len = choices.len();
    if len == 0 {
        return None;
    }
    let index = current.and_then(|selected| choices.iter().position(|&item| item == selected));
    let next = match (index, forward) {
        (Some(index), true) => (index + 1) % len,
        (Some(index), false) => (index + len - 1) % len,
        (None, true) => 0,
        (None, false) => len - 1,
    };
    Some(choices[next])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(zoom: u16) -> PageActions {
        PageActions {
            live: true,
            zoom,
            min_zoom: 50,
            max_zoom: 300,
            history: None,
        }
    }

    #[test]
    fn dialog_caps_regular_width_and_leaves_insets_when_narrow() {
        assert_eq!(dialog_width(960.), 640.);
        assert_eq!(dialog_width(656.), 640.);
        assert_eq!(dialog_width(655.), 639.);
        assert_eq!(dialog_width(420.), 404.);
        assert_eq!(dialog_width(16.), 0.);
        assert_eq!(dialog_width(8.), 0.);
    }

    #[test]
    fn filter_is_local_unicode_and_matches_each_search_word() {
        assert_eq!(commands("  МАСШТАБ   УВЕЛ  ", live(100)), [Command::ZoomIn]);
        assert_eq!(commands("СТРАНИЦ", live(100)), [Command::Reload]);
        assert!(commands("распечатать", live(110)).is_empty());
    }

    #[test]
    fn choices_follow_live_state_and_zoom_bounds() {
        assert_eq!(
            commands("", live(100)),
            [Command::Reload, Command::ZoomIn, Command::ZoomOut],
        );
        assert_eq!(
            commands("масштаб", live(50)),
            [Command::ZoomIn, Command::ResetZoom],
        );
        assert_eq!(
            commands("", live(300)),
            [Command::Reload, Command::ZoomOut, Command::ResetZoom],
        );
        assert!(
            commands(
                "",
                PageActions {
                    live: false,
                    ..live(110)
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn only_a_live_page_with_confirmed_history_offers_supported_directions() {
        for (history, expected) in [
            (None, &[][..]),
            (
                Some(HistoryDirections {
                    back: false,
                    forward: false,
                }),
                &[][..],
            ),
            (
                Some(HistoryDirections {
                    back: true,
                    forward: false,
                }),
                &[Command::Back][..],
            ),
            (
                Some(HistoryDirections {
                    back: false,
                    forward: true,
                }),
                &[Command::Forward][..],
            ),
            (
                Some(HistoryDirections {
                    back: true,
                    forward: true,
                }),
                &[Command::Back, Command::Forward][..],
            ),
        ] {
            let page = PageActions {
                history,
                ..live(100)
            };
            let visible = commands("", page);
            assert_eq!(visible.first(), Some(&Command::Reload));
            assert_eq!(
                &visible[..3],
                &[Command::Reload, Command::ZoomIn, Command::ZoomOut]
            );
            assert_eq!(
                visible
                    .into_iter()
                    .filter(|command| command.is_history())
                    .collect::<Vec<_>>(),
                expected,
            );
            assert!(
                commands(
                    "",
                    PageActions {
                        live: false,
                        ..page
                    }
                )
                .is_empty()
            );
        }
    }

    #[test]
    fn real_history_directions_use_the_existing_local_search() {
        let page = PageActions {
            history: Some(HistoryDirections {
                back: true,
                forward: true,
            }),
            ..live(100)
        };
        assert_eq!(commands("  НАЗАД ", page), [Command::Back]);
        assert_eq!(commands("ВПЕРЁД", page), [Command::Forward]);
        assert!(commands("вперёд", live(100)).is_empty());
    }

    #[test]
    fn a_stale_history_offer_cannot_dispatch_after_route_or_flag_changes() {
        let live_history = PageActions {
            history: Some(HistoryDirections {
                back: true,
                forward: true,
            }),
            ..live(100)
        };
        let bound = Some(1_u8);
        for command in [Command::Back, Command::Forward] {
            let offered = Offer {
                command,
                binding: bound,
            };
            assert!(offered.dispatchable(&commands("", live_history), bound));
            assert!(!offered.dispatchable(&commands("", live_history), Some(2)));
            assert!(!offered.dispatchable(&commands("", live_history), None));
            assert!(
                !Offer {
                    command,
                    binding: None
                }
                .dispatchable(&commands("", live_history), bound)
            );
            let other_direction = HistoryDirections {
                back: command == Command::Forward,
                forward: command == Command::Back,
            };
            let revoked = PageActions {
                history: Some(other_direction),
                ..live_history
            };
            assert!(!offered.dispatchable(&commands("", revoked), bound));
            assert!(!offered.dispatchable(&commands("", live(100)), bound));
            assert!(!offered.dispatchable(
                &commands(
                    "",
                    PageActions {
                        live: false,
                        ..live_history
                    }
                ),
                bound
            ));
        }
        let reload = Offer {
            command: Command::Reload,
            binding: bound,
        };
        assert!(reload.dispatchable(&commands("", live(100)), Some(2)));
    }

    #[test]
    fn selection_moves_only_among_current_visible_commands() {
        let choices = [Command::Reload, Command::ZoomOut];
        assert_eq!(step(&choices, None, true), Some(Command::Reload));
        assert_eq!(
            step(&choices, Some(Command::ZoomIn), false),
            Some(Command::ZoomOut)
        );
        assert_eq!(
            step(&choices, Some(Command::ZoomOut), true),
            Some(Command::Reload)
        );
        assert_eq!(
            step(&choices, Some(Command::Reload), false),
            Some(Command::ZoomOut)
        );
        assert_eq!(step(&[], Some(Command::Reload), true), None);
    }
}

#[cfg(feature = "native-ui")]
pub(super) use ui::CommandPalette;

#[cfg(feature = "native-ui")]
mod ui {
    use super::super::{ContentSurface, HistoryAvailability, StartPage, density::ToolbarMetrics};
    use super::{
        Command, HistoryDirections, Offer, PageActions, SIDE_INSET, commands, dialog_width, step,
    };
    use aether::omnibox::{EditKey, Editor};
    use aether::theme::Palette;
    use browser_domain::registry::Binding;
    use gpui::{
        App, Context, FocusHandle, KeyDownEvent, Keystroke, Modifiers, Role, Window, div,
        prelude::*, px, rgb,
    };
    use render_bridge::control::{Control, MAX_PAGE_ZOOM, MIN_PAGE_ZOOM};

    const QUERY_LIMIT: usize = 128;
    const ROW_HEIGHT: f32 = 44.;
    const ROW_RADIUS: f32 = 11.;
    const DIALOG_RADIUS: f32 = 18.;

    pub(crate) struct CommandPalette {
        open: bool,
        trigger: FocusHandle,
        search: FocusHandle,
        previous: Option<FocusHandle>,
        query: Editor,
        selected: Option<Offer<Binding>>,
    }

    fn shortcut(key: &Keystroke) -> bool {
        matches!(std::env::consts::OS, "windows" | "linux")
            && key.key.eq_ignore_ascii_case("p")
            && key.modifiers
                == Modifiers {
                    control: true,
                    shift: true,
                    ..Modifiers::default()
                }
    }

    // Shape one line and keep its caret in view without resizing the result list.
    fn query_line(query: &Editor, colors: Palette, focused: bool) -> impl IntoElement + use<> {
        let value = query.value("");
        let placeholder = value.is_empty();
        let text = if placeholder {
            "Найти команду"
        } else {
            value
        }
        .to_owned();
        let caret_byte = query.selection("").end;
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
                let caret = line.x_for_index(caret_byte);
                let scroll = (caret + px(2.) - bounds.size.width).max(px(0.));
                let origin = bounds.origin - gpui::point(scroll, px(0.));
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    let inset = if placeholder { px(6.) } else { px(0.) };
                    let _ = line.paint(
                        origin + gpui::point(inset, px(0.)),
                        bounds.size.height,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                    if focused {
                        window.paint_quad(gpui::fill(
                            gpui::Bounds::new(
                                gpui::point(origin.x + caret, bounds.top() + px(2.)),
                                gpui::size(px(2.), px(16.)),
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
    }

    impl CommandPalette {
        pub(crate) fn new(cx: &App) -> Self {
            Self {
                open: false,
                trigger: cx.focus_handle().tab_stop(true),
                search: cx.focus_handle(),
                previous: None,
                query: Editor::default(),
                selected: None,
            }
        }

        pub(crate) fn is_open(&self) -> bool {
            self.open
        }

        pub(crate) fn keep_focus(&self, window: &mut Window, cx: &mut App) {
            window.focus(&self.search, cx);
        }

        pub(crate) fn has_focus(&self, window: &Window) -> bool {
            self.search.is_focused(window)
        }

        fn choices(page: &StartPage) -> Vec<Command> {
            commands(
                page.command_palette.query.value(""),
                PageActions {
                    live: page.content_surface() == ContentSurface::Live,
                    zoom: page.requested_zoom,
                    min_zoom: MIN_PAGE_ZOOM,
                    max_zoom: MAX_PAGE_ZOOM,
                    history: match page.history {
                        HistoryAvailability::Snapshot { back, forward } => {
                            Some(HistoryDirections { back, forward })
                        }
                        HistoryAvailability::Unknown => None,
                    },
                },
            )
        }

        fn offer(page: &StartPage, command: Command) -> Offer<Binding> {
            Offer {
                command,
                binding: page.registry.for_tab(page.tab),
            }
        }

        fn first_offer(page: &StartPage) -> Option<Offer<Binding>> {
            Self::choices(page)
                .first()
                .copied()
                .map(|command| Self::offer(page, command))
        }

        fn open(page: &mut StartPage, window: &mut Window, cx: &mut Context<StartPage>) {
            let previous = window.focused(cx);
            let palette = &mut page.command_palette;
            palette.open = true;
            palette.previous = previous;
            palette.query.cancel();
            palette.keep_focus(window, cx);
            page.command_palette.selected = Self::first_offer(page);
            cx.notify();
        }

        fn dismiss(
            page: &mut StartPage,
            window: &mut Window,
            cx: &mut Context<StartPage>,
            resetting_zoom: bool,
        ) {
            page.command_palette.open = false;
            page.command_palette.query.cancel();
            page.command_palette.selected = None;
            let live = page.content_surface() == ContentSurface::Live;
            let previous = page.command_palette.previous.take().filter(|previous| {
                (*previous != page.focus || live)
                    && (*previous != page.zoom_focus
                        || live && !resetting_zoom && page.page_zoom != 100)
            });
            window.focus(previous.as_ref().unwrap_or(&page.address_focus), cx);
            cx.notify();
        }

        fn invoke(
            page: &mut StartPage,
            offer: Offer<Binding>,
            window: &mut Window,
            cx: &mut Context<StartPage>,
        ) {
            // A rendered row or keyboard selection can outlive its binding or
            // the concrete stock-history snapshot that made it eligible.
            if !page.command_palette.open
                || !offer.dispatchable(&Self::choices(page), page.registry.for_tab(page.tab))
            {
                return;
            }
            let command = offer.command;
            Self::dismiss(page, window, cx, command == Command::ResetZoom);
            match command {
                Command::Reload => page.send(Control::Reload),
                Command::Back => page.send(Control::Back),
                Command::Forward => page.send(Control::Forward),
                Command::ZoomIn => page.change_zoom(10, window, cx),
                Command::ZoomOut => page.change_zoom(-10, window, cx),
                Command::ResetZoom => page.change_zoom(0, window, cx),
            }
        }

        pub(crate) fn capture_key(
            page: &mut StartPage,
            event: &KeyDownEvent,
            window: &mut Window,
            cx: &mut Context<StartPage>,
        ) {
            let key = &event.keystroke;
            if shortcut(key) {
                cx.stop_propagation();
                if !event.is_held {
                    if page.command_palette.open {
                        Self::dismiss(page, window, cx, false);
                    } else {
                        Self::open(page, window, cx);
                    }
                }
                return;
            }
            if !page.command_palette.open {
                return;
            }
            // No chord or printable key entered in the palette belongs to the webpage.
            cx.stop_propagation();
            if key.modifiers != Modifiers::default() && key.modifiers != Modifiers::shift() {
                return;
            }
            match key.key.as_str() {
                "escape" => Self::dismiss(page, window, cx, false),
                "tab" => page.command_palette.keep_focus(window, cx),
                "up" | "down" if !key.modifiers.shift => {
                    let choices = Self::choices(page);
                    let current = page.command_palette.selected.map(|offer| offer.command);
                    page.command_palette.selected = step(&choices, current, key.key == "down")
                        .map(|command| Self::offer(page, command));
                    cx.notify();
                }
                "enter" if !event.is_held && !key.modifiers.shift => {
                    if let Some(offer) = page.command_palette.selected {
                        Self::invoke(page, offer, window, cx);
                    }
                }
                "enter" | "up" | "down" => {}
                _ => {
                    let edit = match key.key.as_str() {
                        "left" => Some(EditKey::Left),
                        "right" => Some(EditKey::Right),
                        "home" => Some(EditKey::Home),
                        "end" => Some(EditKey::End),
                        "backspace" => Some(EditKey::Backspace),
                        "delete" => Some(EditKey::Delete),
                        _ => None,
                    };
                    let query = &mut page.command_palette.query;
                    if let Some(edit) = edit {
                        query.edit("", edit);
                    } else {
                        let text = if key.key == "space" {
                            Some(" ")
                        } else {
                            key.key_char.as_deref()
                        };
                        if let Some(text) = text {
                            let retained = query.value("").len() - query.selection("").len();
                            if retained.saturating_add(text.len()) <= QUERY_LIMIT {
                                query.insert("", text);
                            }
                        }
                    }
                    page.command_palette.selected = Self::first_offer(page);
                    cx.notify();
                }
            }
        }

        pub(crate) fn button(
            &self,
            colors: Palette,
            metrics: ToolbarMetrics,
            cx: &mut Context<StartPage>,
        ) -> impl IntoElement + use<> {
            div()
                .id("commands-toggle")
                .role(Role::Button)
                .aria_label("Палитра команд")
                .aria_expanded(self.open)
                .when(
                    matches!(std::env::consts::OS, "windows" | "linux"),
                    |button| button.aria_keyshortcuts("Control+Shift+P"),
                )
                .track_focus(&self.trigger)
                .h(px(metrics.button))
                .flex()
                .flex_none()
                .items_center()
                .px(px(6.))
                .rounded(px(10.))
                .border_2()
                .border_color(gpui::transparent_black())
                .text_size(px(12.))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(colors.hover)))
                .active(|style| style.bg(rgb(colors.active)))
                .focus_visible(|style| style.border_color(rgb(colors.accent)))
                .on_click(cx.listener(|page, _, window, cx| {
                    if !page.command_palette.open {
                        Self::open(page, window, cx);
                    }
                }))
                .child("Команды")
        }

        pub(crate) fn overlay(
            page: &StartPage,
            colors: Palette,
            metrics: ToolbarMetrics,
            window: &Window,
            cx: &mut Context<StartPage>,
        ) -> impl IntoElement + use<> {
            let palette = &page.command_palette;
            let choices = Self::choices(page);
            let query = palette.query.value("");
            let focused = palette.has_focus(window);
            let binding = page.registry.for_tab(page.tab);
            let rows = choices.iter().copied().map(|command| {
                let offer = Offer { command, binding };
                let active = palette
                    .selected
                    .is_some_and(|active| active.command == command && active.targets(binding));
                let label = command.label();
                div()
                    .id(label)
                    .role(Role::ListBoxOption)
                    .aria_label(label)
                    .aria_selected(active)
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_h(px(ROW_HEIGHT))
                    .px(px(8.))
                    .rounded(px(ROW_RADIUS))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .hover(|style| style.bg(rgb(colors.hover)))
                    .when(active, |row| {
                        row.bg(rgb(colors.active))
                            .border_color(rgb(colors.accent))
                            .aria_active_descendant()
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |page, _, window, cx| {
                        cx.stop_propagation();
                        Self::invoke(page, offer, window, cx);
                    }))
                    .child(label)
            });
            let has_choices = !choices.is_empty();
            div()
                .id("commands-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_start()
                .justify_center()
                .px(px(SIDE_INSET))
                .pt(px(metrics.height + 8.))
                .pb(px(8.))
                .bg(gpui::rgba((colors.window << 8) | 0x68))
                .on_click(cx.listener(|page, _, window, cx| {
                    Self::dismiss(page, window, cx, false);
                }))
                .child(
                    div()
                        .id("commands-dialog")
                        .role(Role::Dialog)
                        .aria_label("Палитра команд")
                        .w(px(dialog_width(window.viewport_size().width.into())))
                        .max_w_full()
                        .max_h_full()
                        .overflow_y_scroll()
                        .rounded(px(DIALOG_RADIUS))
                        .border_1()
                        .border_color(rgb(colors.border))
                        .p(px(8.))
                        .bg(rgb(colors.surface))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .id("commands-search")
                                .role(Role::EditableComboBox)
                                .aria_label("Поиск команды")
                                .aria_value(query.to_owned())
                                .aria_expanded(true)
                                .track_focus(&palette.search)
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .min_h(px(36.))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .px(px(8.))
                                        .border_2()
                                        .border_color(rgb(if focused {
                                            colors.accent
                                        } else {
                                            colors.border
                                        }))
                                        .rounded(px(12.))
                                        .bg(rgb(colors.secondary_surface))
                                        .child(query_line(&palette.query, colors, focused)),
                                )
                                .child(
                                    div()
                                        .id("commands-results")
                                        .role(Role::ListBox)
                                        .aria_label("Доступные команды")
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .children(rows)
                                        .when(!has_choices, |list| {
                                            list.child(
                                                div()
                                                    .id("commands-empty")
                                                    .role(Role::Status)
                                                    .p(px(8.))
                                                    .text_color(rgb(colors.secondary))
                                                    .child(
                                                        if page.content_surface() == ContentSurface::Live {
                                                            "Нет совпадений"
                                                        } else {
                                                            "Команды появятся, когда страница откроется"
                                                        },
                                                    ),
                                            )
                                        }),
                                ),
                        ),
                )
        }
    }

    #[cfg(test)]
    #[test]
    fn shortcut_is_exact_and_leaves_altgr_alone() {
        let key = Keystroke::parse("ctrl-shift-p").unwrap();
        assert_eq!(
            shortcut(&key),
            matches!(std::env::consts::OS, "windows" | "linux"),
        );
        for false_shortcut in ["ctrl-p", "shift-p", "ctrl-alt-shift-p", "ctrl-shift-q"] {
            assert!(!shortcut(&Keystroke::parse(false_shortcut).unwrap()));
        }
        let mut with_function = key;
        with_function.modifiers.function = true;
        assert!(!shortcut(&with_function));
    }
}
