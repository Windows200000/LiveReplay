//! Touch gestures for the map views (app on touch screens and website): one finger moves the
//! view, a pinch zooms, two fingers turn (twist) and tilt (move up / down together), a long
//! press or a double tap is the right-click. Mouse input is left to the views.
//!
//! Movement comes from the fingers themselves (tracked by id), not from the pointer: browsers
//! may move the pointer from one finger to another when a finger is added or lifted, which
//! would make the view jump.

use egui::{Pos2, Response, TouchId, TouchPhase, Ui, Vec2};
use std::collections::BTreeMap;

/// How long a finger must rest (without moving) for the right-click.
const LONG_PRESS: f64 = 0.55;
/// How far one finger must move before it moves the view (taps jitter a little).
const SLOP: f32 = 6.0;

#[derive(Default)]
pub struct Touch {
    /// The last pointer input was a finger (a mouse move ends it).
    active: bool,
    long_fired: bool,
    last_pos: Option<Pos2>,
    /// Fingers down now, by id.
    fingers: BTreeMap<TouchId, Pos2>,
    /// Where the first finger went down.
    start: Option<Pos2>,
    /// The fingers (since the first went down) belong to this view.
    owned: bool,
    /// The fingers have moved the view (past the slop, or two fingers).
    moved: bool,
    /// Two fingers were down since all fingers were last lifted.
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
    /// Between the two fingers (for zooming around them).
    pub center: Option<Pos2>,
    /// Long press or double tap: where (the right-click).
    pub context_at: Option<Pos2>,
    /// The release that ends a long press is not a click.
    pub suppress_click: bool,
}

impl Touch {
    pub fn read(&mut self, ui: &Ui, r: &Response) -> Gesture {
        let (touching, now, down, dragging, start, origin, latest, events) = ui.input(|i| {
            let ev: Vec<(TouchId, TouchPhase, Pos2)> = i
                .events
                .iter()
                .filter_map(|e| match *e {
                    egui::Event::Touch { id, phase, pos, .. } => Some((id, phase, pos)),
                    _ => None,
                })
                .collect();
            (
                i.any_touches(),
                i.time,
                i.pointer.primary_down(),
                i.pointer.is_decidedly_dragging(),
                i.pointer.press_start_time(),
                i.pointer.press_origin(),
                i.pointer.latest_pos(),
                ev,
            )
        });
        if touching || !events.is_empty() {
            self.active = true;
            self.last_pos = latest.or(self.last_pos);
        } else if latest.is_some() && !down {
            // A pointer that hovers is a mouse.
            self.active = false;
        }
        let mut g = Gesture { touch: self.active, pan: Vec2::ZERO, zoom: 1.0, rotate: 0.0, two_finger: Vec2::ZERO, center: None, context_at: None, suppress_click: false };

        // Follow every finger.
        let before = self.fingers.clone();
        let no_events = events.is_empty();
        for (id, phase, pos) in events {
            match phase {
                TouchPhase::Start | TouchPhase::Move => {
                    self.fingers.insert(id, pos);
                }
                TouchPhase::End | TouchPhase::Cancel => {
                    self.fingers.remove(&id);
                }
            }
        }
        if !touching && no_events {
            // (Kept in step with egui if an end was missed.)
            self.fingers.clear();
        }
        if before.is_empty() && !self.fingers.is_empty() {
            // The first finger: the gesture belongs to the view under it (the topmost one: the
            // corner minimap over the 3D view takes it for itself).
            let p = *self.fingers.values().next().unwrap();
            self.start = Some(p);
            self.owned = r.rect.contains(p) && (r.contains_pointer() || r.is_pointer_button_down_on() || r.hovered());
            self.moved = false;
            self.was_multi = false;
        }
        if self.fingers.len() >= 2 {
            self.was_multi = true;
        }
        if !self.active {
            self.long_fired = false;
            return g;
        }

        // Movement: only fingers that were down last frame and still are.
        let both: Vec<(Pos2, Pos2)> = self.fingers.iter().filter_map(|(id, p)| before.get(id).map(|b| (*b, *p))).collect();
        if self.owned {
            if self.fingers.len() >= 2 && both.len() >= 2 {
                let ((a0, a1), (b0, b1)) = (both[0], both[1]);
                let (d0, d1) = (b0 - a0, b1 - a1);
                g.two_finger = ((a1 - a0) + (b1 - b0)) / 2.0;
                if d0.length() > 1.0 && d1.length() > 1.0 {
                    g.zoom = d1.length() / d0.length();
                    let mut a = d1.angle() - d0.angle();
                    if a > std::f32::consts::PI {
                        a -= std::f32::consts::TAU;
                    } else if a < -std::f32::consts::PI {
                        a += std::f32::consts::TAU;
                    }
                    g.rotate = a;
                }
                g.center = Some(a1 + d1 / 2.0);
                self.moved = true;
            } else if self.fingers.len() == 1 && both.len() == 1 {
                let (p0, p1) = both[0];
                if !self.moved && self.start.is_some_and(|s| (p1 - s).length() > SLOP) {
                    self.moved = true;
                }
                if self.moved {
                    g.pan = p1 - p0;
                }
            }
        }

        // Long press: resting finger, inside this view.
        if touching && self.owned && !self.was_multi && down && !dragging && !self.moved && !self.long_fired {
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
        if r.double_clicked() && !self.was_multi {
            g.context_at = r.interact_pointer_pos().or(self.last_pos);
        }
        // A second finger never makes the first one's taps count.
        if self.was_multi {
            g.suppress_click = true;
        }
        g
    }
}
