use super::Engine;
use servo::{
    DevicePoint, InputEvent, Key, KeyState, KeyboardEvent, Modifiers, MouseButton,
    MouseButtonAction, MouseButtonEvent, MouseMoveEvent, WheelDelta, WheelEvent, WheelMode,
};

pub enum Action {
    Move,
    Down,
    Up,
    Wheel(f64),
}
fn point(x: f32, y: f32, scale: f32, size: (u32, u32)) -> Option<DevicePoint> {
    let p = DevicePoint::new(x * scale, y * scale);
    (scale > 0. && (0.0..size.0 as f32).contains(&p.x) && (0.0..size.1 as f32).contains(&p.y))
        .then_some(p)
}
impl Engine {
    pub fn focus(&self, on: bool) {
        if let Some(view) = self.visible_view() {
            view.set_focused(on);
        }
    }
    pub fn cursor(&self) -> Option<servo::Cursor> {
        self.visible_view().map(servo::WebView::cursor)
    }
    pub fn pointer(&self, x: f32, y: f32, scale: f32, action: Action) {
        let (Some(view), Some(p)) = (self.visible_view(), point(x, y, scale, self.size)) else {
            return;
        };
        let p = p.into();
        let event = match action {
            Action::Move => InputEvent::MouseMove(MouseMoveEvent::new(p)),
            Action::Down | Action::Up => InputEvent::MouseButton(MouseButtonEvent::new(
                if matches!(action, Action::Down) {
                    MouseButtonAction::Down
                } else {
                    MouseButtonAction::Up
                },
                MouseButton::Primary,
                p,
            )),
            Action::Wheel(y) if y.is_finite() => InputEvent::Wheel(WheelEvent::new(
                WheelDelta {
                    x: 0.,
                    y,
                    z: 0.,
                    mode: WheelMode::DeltaPixel,
                },
                p,
                Modifiers::default(),
            )),
            _ => return,
        };
        view.notify_input_event(event);
    }
    pub fn key(&self, key: Key, down: bool) {
        if let Some(view) = self.visible_view()
            && view.focused()
        {
            view.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                if down { KeyState::Down } else { KeyState::Up },
                key,
            )));
        }
    }
    pub fn edit_key(&self, enter: bool) {
        self.tap_named(if enter {
            servo::NamedKey::Enter
        } else {
            servo::NamedKey::Backspace
        });
    }
    pub fn arrow_left(&self) {
        self.tap_named(servo::NamedKey::ArrowLeft);
    }
    pub fn arrow_right(&self) {
        self.tap_named(servo::NamedKey::ArrowRight);
    }
    pub fn delete_forward(&self) {
        self.tap_named(servo::NamedKey::Delete);
    }
    pub fn scroll_page(&self, down: bool) {
        self.tap_named(if down {
            servo::NamedKey::PageDown
        } else {
            servo::NamedKey::PageUp
        });
    }
    fn tap_named(&self, name: servo::NamedKey) {
        let key = Key::Named(name);
        self.key(key.clone(), true);
        self.key(key, false);
    }
    pub fn text(&self, text: &str) {
        for c in text.chars() {
            let key = Key::Character(c.to_string());
            self.key(key.clone(), true);
            self.key(key, false);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scaled_points_are_clipped() {
        assert_eq!(point(11., 8., 2., (320, 180)).unwrap().x, 22.);
        for scale in [0., -1., f32::NAN, f32::INFINITY] {
            assert!(point(0., 0., scale, (320, 180)).is_none());
        }
        assert!(point(160., 0., 2., (320, 180)).is_none());
        assert!(point(0., 180., 1., (320, 180)).is_none());
    }
}
