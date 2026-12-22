use std::f32::consts::{PI, TAU};

use super::Rgba;
use super::paint::Paint;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Glyph {
    Left,
    Right,
    Down,
    UpDown,
    Check,
    Cross,
    Refresh,
    Bulb,
    Widget,
}

fn arc(cx: f32, cy: f32, r: f32, from: f32, sweep: f32) -> Vec<[f32; 2]> {
    let steps = ((sweep.abs() * r).ceil() as usize).clamp(8, 48);
    (0..=steps)
        .map(|i| {
            let a = from + sweep * i as f32 / steps as f32;
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

impl Paint {
    /// A glyph in the square of side `size` centred on `(cx, cy)`.
    pub fn glyph(&mut self, glyph: Glyph, [cx, cy]: [f32; 2], size: f32, color: Rgba) {
        let s = size / 24.0;
        let at = |x: f32, y: f32| [cx + (x - 12.0) * s, cy + (y - 12.0) * s];
        let line = (size * 0.12).max(1.25);
        let mut stroke =
            |points: Vec<[f32; 2]>, closed: bool| self.stroke(points, closed, line, None, color);
        match glyph {
            Glyph::Left => stroke(vec![at(15.0, 5.0), at(8.0, 12.0), at(15.0, 19.0)], false),
            Glyph::Right => stroke(vec![at(9.0, 5.0), at(16.0, 12.0), at(9.0, 19.0)], false),
            Glyph::Down => stroke(vec![at(5.0, 9.0), at(12.0, 16.0), at(19.0, 9.0)], false),
            Glyph::UpDown => {
                stroke(vec![at(7.0, 9.0), at(12.0, 4.0), at(17.0, 9.0)], false);
                stroke(vec![at(7.0, 15.0), at(12.0, 20.0), at(17.0, 15.0)], false);
            }
            Glyph::Check => stroke(vec![at(4.0, 12.5), at(9.5, 18.0), at(20.0, 7.0)], false),
            Glyph::Cross => {
                stroke(vec![at(6.0, 6.0), at(18.0, 18.0)], false);
                stroke(vec![at(18.0, 6.0), at(6.0, 18.0)], false);
            }
            Glyph::Refresh => {
                stroke(arc(cx, cy, 8.5 * s, -0.35, -1.75 * PI), false);
                stroke(vec![at(20.5, 3.5), at(20.0, 9.2), at(14.3, 8.7)], false);
            }
            Glyph::Bulb => {
                stroke(arc(cx, cy - 2.5 * s, 7.0 * s, 0.75 * PI, 1.5 * PI), false);
                stroke(
                    vec![
                        at(7.05, 14.45),
                        at(9.0, 17.5),
                        at(15.0, 17.5),
                        at(16.95, 14.45),
                    ],
                    false,
                );
                stroke(vec![at(9.5, 21.5), at(14.5, 21.5)], false);
            }
            Glyph::Widget => {
                for (x, y) in [(3.5, 3.5), (13.5, 3.5), (3.5, 13.5)] {
                    let [left, top] = at(x, y);
                    self.outline([left, top, 7.0 * s, 7.0 * s], 1.8 * s, line, color);
                }
                self.stroke([at(17.0, 13.5), at(17.0, 20.5)], false, line, None, color);
                self.stroke([at(13.5, 17.0), at(20.5, 17.0)], false, line, None, color);
            }
        }
    }

    /// A rounded box's edge, drawn along `rect`.
    pub fn outline(&mut self, [x, y, w, h]: [f32; 4], radius: f32, width: f32, color: Rgba) {
        let r = radius.min(w / 2.0).min(h / 2.0);
        let corner = |cx: f32, cy: f32, from: f32| {
            (0..=10).map(move |i| {
                let a = from + TAU / 4.0 * i as f32 / 10.0;
                [cx + r * a.cos(), cy + r * a.sin()]
            })
        };
        let points: Vec<[f32; 2]> = corner(x + w - r, y + r, -PI / 2.0)
            .chain(corner(x + w - r, y + h - r, 0.0))
            .chain(corner(x + r, y + h - r, PI / 2.0))
            .chain(corner(x + r, y + r, PI))
            .collect();
        self.stroke(points, true, width, None, color);
    }
}
