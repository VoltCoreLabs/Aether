//! An ordinary, window-local chrome preference; does not touch the renderer or tab.
use super::{Palette, PreviewSide, StartPage, appearance};
use gpui::{App, Context, FocusHandle, Toggled, div, prelude::*, px, rgb};
use std::rc::Rc;

pub(super) struct WindowSidebar {
    pub(super) focus: FocusHandle,
    action: Rc<()>,
}

pub(super) struct SideAction {
    occurrence: Rc<()>,
    from: PreviewSide,
}

impl SideAction {
    pub(super) fn apply(&self, page: &mut StartPage, cx: &mut Context<StartPage>) {
        if page.appearance.expanded
            && !page.appearance.themes.is_open()
            && !page.command_palette.is_open()
            && !page.tab_context.is_open()
            && page.split_preview.is_none()
            && !page.sidebar_grab.blocks_pointer()
            && page.sidebar_preview == Some(self.from)
            && Rc::ptr_eq(&page.appearance.sidebar.action, &self.occurrence)
        {
            page.sidebar_preview = Some(match self.from {
                PreviewSide::Left => PreviewSide::Right,
                PreviewSide::Right => PreviewSide::Left,
            });
            page.appearance.sidebar.invalidate();
            // The same switch keeps focus; no page/rail/width state is reconstructed.
            cx.notify();
        }
    }
}

impl WindowSidebar {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            action: Rc::new(()),
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.action = Rc::new(());
    }

    pub(super) fn command(&self, from: PreviewSide) -> SideAction {
        SideAction {
            occurrence: self.action.clone(),
            from,
        }
    }

    pub(super) fn control(
        &self,
        side: PreviewSide,
        colors: Palette,
        cx: &mut Context<StartPage>,
    ) -> impl IntoElement + use<> {
        let right = side == PreviewSide::Right;
        let action = self.command(side);
        let label = "Панель вкладок справа";
        appearance::control("appearance-sidebar-right", label, &self.focus, colors)
            .aria_toggled(if right { Toggled::True } else { Toggled::False })
            .gap(px(8.))
            .on_click(cx.listener(move |page, _, _, cx| action.apply(page, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(right, |track| track.justify_end())
                    .w(px(28.))
                    .h(px(16.))
                    .px(px(2.))
                    .rounded(px(8.))
                    .bg(rgb(if right {
                        colors.accent
                    } else {
                        colors.secondary
                    }))
                    .child(div().size(px(12.)).rounded(px(6.)).bg(rgb(colors.surface))),
            )
            .child(label)
    }
}
