//! Hit-test the line actually painted in the address field, not an estimated character width.
use super::{Palette, StartPage};
use aether::omnibox;
use gpui::{
    Bounds, Context, Modifiers, MouseDownEvent, Pixels, Point, ShapedLine, SharedString,
    TruncateFrom, Window, canvas, prelude::*, px, rgb, size,
};
use std::{cell::RefCell, rc::Rc};

pub(super) type Layout = Rc<RefCell<Option<Painted>>>;

#[derive(Clone)]
pub(super) struct Painted {
    source: SharedString,
    focused: bool,
    pub(super) line: ShapedLine,
    pub(super) visible: usize,
    pub(super) bounds: Bounds<Pixels>,
    pub(super) origin: Point<Pixels>,
}

impl Painted {
    pub(super) fn index(&self, current: &str, window_x: Pixels) -> Option<usize> {
        // A new draft or engine confirmation may have arrived before repaint.
        if self.source.as_ref() != current || self.bounds.size.width <= px(0.) {
            return None;
        }
        let x = window_x.clamp(self.bounds.left(), self.bounds.right()) - self.origin.x;
        if x <= px(0.) {
            return Some(0);
        }
        let Some(glyph) = self.line.index_for_x(x).filter(|byte| *byte < self.visible) else {
            // Blank trailing space, placeholder or the ellipsis on a blurred field:
            // never select bytes that weren't visible.
            return Some(self.visible);
        };
        let span = omnibox::grapheme_span(current, glyph);
        let end = span.end.min(self.visible);
        let left = self.line.x_for_index(span.start);
        let right = self.line.x_for_index(end);
        Some(if (x - left).abs() <= (x - right).abs() {
            span.start
        } else {
            end
        })
    }
}

pub(super) fn press(
    page: &mut StartPage,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut Context<StartPage>,
) {
    let extend = event.modifiers == Modifiers::shift();
    if (extend || event.modifiers == Modifiers::default())
        && let Some(byte) = page
            .address_line
            .borrow()
            .as_ref()
            .and_then(|line| line.index(page.address_value(), event.position.x))
    {
        page.address_input.point_at(&page.address, byte, extend);
        cx.notify();
    }
    // Compute from the last visible line before focusing can reveal/scroll it.
    window.focus(&page.address_focus, cx);
}

// Keep a visible caret where it was. Moving inside a long visible slice must
// not slide the glyphs away from the mouse before a following Shift-click.
fn scroll_for_caret(previous: Pixels, caret: Pixels, width: Pixels, line_width: Pixels) -> Pixels {
    if width <= px(0.) {
        return px(0.);
    }
    let ink = px(2.).min(width);
    let far = (line_width + ink - width).max(px(0.));
    previous
        .max(caret + ink - width)
        .min(caret)
        .clamp(px(0.), far)
}

pub(super) fn text(page: &StartPage, focused: bool, colors: Palette) -> impl IntoElement + use<> {
    let source: SharedString = page.address_value().to_owned().into();
    let placeholder = source.is_empty();
    let text = if placeholder {
        "Введите адрес".into()
    } else {
        source.clone()
    };
    let selection = page.address_input.selection(&page.address);
    let head = page.address_input.selection_head(&page.address);
    let geometry = page.address_line.clone();
    canvas(
        move |bounds, window, cx| {
            let style = window.text_style();
            let mut run = style.to_run(text.len());
            if placeholder {
                run.color = rgb(colors.secondary).into();
            }
            let runs = [run];
            let font_size = style.font_size.to_pixels(window.rem_size());
            let mut line = window
                .text_system()
                .shape_line(text.clone(), font_size, &runs, None);
            let mut visible = source.len();
            // The unfocused field keeps the same end-ellipsis convention as GPUI text.
            if !focused && line.width > bounds.size.width {
                let (shown, short_runs) = cx
                    .text_system()
                    .line_wrapper(style.font(), font_size)
                    .truncate_line(
                        text.clone(),
                        bounds.size.width,
                        "…",
                        &runs,
                        TruncateFrom::End,
                    );
                if shown != text {
                    visible = visible.min(shown.len().saturating_sub("…".len()));
                    line = window
                        .text_system()
                        .shape_line(shown, font_size, &short_runs, None);
                }
            }
            let caret = line.x_for_index(head);
            let scroll = if focused {
                let previous = geometry
                    .borrow()
                    .as_ref()
                    .filter(|old| old.focused && old.source == source)
                    .map_or(px(0.), |old| old.bounds.left() - old.origin.x);
                scroll_for_caret(previous, caret, bounds.size.width, line.width)
            } else {
                px(0.)
            };
            let painted = Painted {
                source,
                focused,
                line,
                visible,
                bounds,
                origin: bounds.origin - gpui::point(scroll, px(0.)),
            };
            *geometry.borrow_mut() = Some(painted.clone());
            painted
        },
        move |bounds, painted, window, cx| {
            let Painted { line, origin, .. } = painted;
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                if focused && !selection.is_empty() {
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
                if focused && selection.is_empty() {
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(origin.x + line.x_for_index(head), bounds.top() + px(2.)),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scroll_only_far_enough_to_reveal_the_moving_edge() {
        let scroll = |old, caret, width, end| {
            f32::from(scroll_for_caret(px(old), px(caret), px(width), px(end)))
        };
        assert_eq!(scroll(0., 200., 90., 205.), 112.);
        assert_eq!(scroll(112., 150., 90., 205.), 112.);
        assert_eq!(scroll(112., 90., 90., 205.), 90.);
        assert_eq!(scroll(112., 205., 90., 205.), 117.);
        assert_eq!(scroll(112., 50., 90., 50.), 0.);
        assert_eq!(scroll(112., 200., 0., 205.), 0.);
        assert_eq!(scroll(112., 200., 1., 205.), 200.);
    }
}
