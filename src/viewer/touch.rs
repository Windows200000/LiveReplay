//! Touch gestures for the map views (app on touch screens and website): one finger moves the
//! view, a pinch zooms, two fingers turn (twist) and tilt (move up / down together), a long
//! press or a double tap is the right-click. Mouse input is left to the views.

use egui::{Pos2, Response, Ui, Vec2};

/// How long a finger must rest (without moving) for the right-click.
const LONG_PRESS: f64 = 0.55;

#[derive(Default)]
pub struct Touch {
    /// The last pointer input was a finger (a mouse move ends it).
    active: bool,
    long_fired: bool,
    last_pos: Option<Pos2>,
    /// Fingers down last frame.
    fingers: usize,
    /// Frames to ignore movement for, after the number of fingers changed (positions jump then).
    settle: u8,
    /// Two fingers were used since all fingers were last lifted: one finger left doesn't pan.
    was_multi: bool,
}

/// This frame's gestures.
pub struct Gesture {
    /// A finger is (or was last) used: views ignore their mouse drag mapping.
    pub touch: bool,
    /// One finger moving (points).
    pub pan: Vec2,
    /// Pinch factor (> 1 = fingers apart = zoom in).
    pub zoom: f32,
    /// Two-finger twist (radians, clockwise positive on screen).
    pub rotate: f32,
    /// Two fingers moving together (points).
    pub two_finger: Vec2,
    /// Long press or double tap: where (the right-click).
    pub context_at: Option<Pos2>,
    /// The release that ends a long press is not a click.
    pub suppress_click: bool,
}

impl Touch {
    pub fn read(&mut self, ui: &Ui, r: &Response) -> Gesture {
        let (touching, multi, now, down, dragging, start, origin, latest) = ui.input(|i| {
            (
                i.any_touches(),
                i.multi_touch(),
                i.time,
                i.pointer.primary_down(),
                i.pointer.is_decidedly_dragging(),
                i.pointer.press_start_time(),
                i.pointer.press_origin(),
                i.pointer.latest_pos(),
            )
        });
        if touching {
            self.active = true;
            self.last_pos = latest.or(self.last_pos);
        } else if latest.is_some() && !down {
            // A pointer that hovers is a mouse.
            self.active = false;
        }
        let mut g = Gesture { touch: self.active, pan: Vec2::ZERO, zoom: 1.0, rotate: 0.0, two_finger: Vec2::ZERO, context_at: None, suppress_click: false };
        if !self.active {
            self.long_fired = false;
            return g;
        }
        // Two fingers act on the view under them (the topmost one: the corner minimap over the
        // 3D view takes them for itself).
        let fingers = multi.map_or(usize::from(touching), |m| m.num_touches.max(1));
        if fingers != self.fingers {
            self.settle = 2;
            self.fingers = fingers;
        }
        if fingers >= 2 {
            self.was_multi = true;
        } else if fingers == 0 {
            self.was_multi = false;
        }
        let settling = self.settle > 0;
        self.settle = self.settle.saturating_sub(1);
        let two = multi.filter(|m| m.num_touches >= 2 && (r.contains_pointer() || r.dragged()) && r.rect.contains(m.center_pos));
        if settling {
            // A finger was just added or lifted: no movement this frame.
        } else if let Some(m) = two {
            g.zoom = m.zoom_delta;
            g.rotate = m.rotation_delta;
            g.two_finger = m.translation_delta;
        } else if touching && r.dragged() && !self.was_multi {
            g.pan = r.drag_delta();
        }
        // Long press: resting finger, inside this view.
        if touching && two.is_none() && down && !dragging && !self.long_fired {
            if let (Some(t0), Some(p)) = (start, origin) {
                if r.rect.contains(p) {
                    if now - t0 >= LONG_PRESS {
                        self.long_fired = true;
                        g.context_at = Some(p);
                    } else {
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
                    }
                }
            }
        }
        if !touching {
            g.suppress_click = self.long_fired;
            self.long_fired = false;
        }
        if r.double_clicked() {
            g.context_at = r.interact_pointer_pos().or(self.last_pos);
        }
        // A second finger never makes the first one's taps count.
        if two.is_some() {
            g.suppress_click = true;
        }
        g
    }
}
