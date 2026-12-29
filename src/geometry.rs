use pulse_ui::egui::{Pos2, Rect, Vec2, vec2};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Region {
    pub const FULL: Self = Self {
        left: 0.,
        top: 0.,
        right: 1.,
        bottom: 1.,
    };

    pub fn valid(self) -> bool {
        self.left >= 0.
            && self.right <= 1.
            && self.top >= 0.
            && self.bottom <= 1.
            && self.left < self.right
            && self.top < self.bottom
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn zoom(self, factor: f32, [x, y]: [f32; 2]) -> Option<Self> {
        if !self.valid()
            || !(1.0..=6.0).contains(&factor)
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return None;
        }
        if factor == 1. {
            return Some(self);
        }
        let width = (self.right - self.left) / factor;
        let height = (self.bottom - self.top) / factor;
        let left = self.left + (self.right - self.left - width) * x;
        let top = self.top + (self.bottom - self.top - height) * y;
        let result = Self {
            left,
            top,
            right: (left + width).min(self.right),
            bottom: (top + height).min(self.bottom),
        };
        result.valid().then_some(result)
    }

    pub fn selection(image: Rect, start: Pos2, end: Pos2) -> Option<Self> {
        if !image.contains(start) || !image.is_positive() {
            return None;
        }
        let r = Rect::from_two_pos(start, image.clamp(end));
        if r.width() < 3. || r.height() < 3. {
            return None;
        }
        let a = (r.min - image.min) / image.size();
        let b = (r.max - image.min) / image.size();
        Some(Self {
            left: a.x,
            top: a.y,
            right: b.x,
            bottom: b.y,
        })
    }

    pub fn within(self, parent: Rect) -> Rect {
        Rect::from_min_max(
            parent.min + parent.size() * vec2(self.left, self.top),
            parent.min + parent.size() * vec2(self.right, self.bottom),
        )
    }

    // Round readbacks out, but never display a pixel straddling a crop edge.
    pub fn pixels(self, [w, h]: [usize; 2], outer: bool) -> Option<Pixels> {
        if !self.valid() {
            return None;
        }
        let start = |x: f32| (if outer { x.floor() } else { x.ceil() }) as usize;
        let end = |x: f32| (if outer { x.ceil() } else { x.floor() }) as usize;
        let x = start(self.left * w as f32);
        let y = start(self.top * h as f32);
        let right = end(self.right * w as f32).min(w);
        let bottom = end(self.bottom * h as f32).min(h);
        (x < right && y < bottom).then(|| Pixels {
            x,
            y,
            w: right - x,
            h: bottom - y,
        })
    }

    pub fn drag(self, delta: Vec2, resize: bool, snap: bool) -> Self {
        let quantize = |v: f32| if snap { (v * 20.).round() / 20. } else { v };
        if resize {
            Self {
                right: quantize(self.right + delta.x).clamp((self.left + 0.1).min(1.), 1.),
                bottom: quantize(self.bottom + delta.y).clamp((self.top + 0.12).min(1.), 1.),
                ..self
            }
        } else {
            let w = self.right - self.left;
            let h = self.bottom - self.top;
            let left = quantize(self.left + delta.x).clamp(0., 1. - w);
            let top = quantize(self.top + delta.y).clamp(0., 1. - h);
            Self {
                left,
                top,
                right: left + w,
                bottom: top + h,
            }
        }
    }

    pub fn cell(i: usize, n: usize) -> Self {
        let cols = (n as f32).sqrt().ceil() as usize;
        let rows = n.div_ceil(cols);
        let (col, row) = (i % cols, i / cols);
        Self {
            left: col as f32 / cols as f32,
            top: row as f32 / rows as f32,
            right: (col + 1) as f32 / cols as f32,
            bottom: (row + 1) as f32 / rows as f32,
        }
    }
}

impl Pixels {
    pub fn fit(self, [width, height]: [usize; 2]) -> Self {
        let w = self.w.min(self.h * width / height).max(1);
        let h = self.h.min(self.w * height / width).max(1);
        Self {
            x: self.x + (self.w - w) / 2,
            y: self.y + (self.h - h) / 2,
            w,
            h,
        }
    }

    pub fn includes(self, other: Self) -> bool {
        self.x <= other.x
            && self.y <= other.y
            && self.x + self.w >= other.x + other.w
            && self.y + self.h >= other.y + other.h
    }
}

pub fn fit(bounds: Rect, [w, h]: [usize; 2]) -> Rect {
    let ratio = (bounds.width() / w as f32).min(bounds.height() / h as f32);
    Rect::from_center_size(bounds.center(), vec2(w as f32, h as f32) * ratio)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulse_ui::egui::pos2;

    #[test]
    fn reverse_drag_clips_at_image_not_letterbox() {
        let image = fit(
            Rect::from_min_size(pos2(10., 20.), vec2(400., 400.)),
            [800, 400],
        );
        let crop = Region::selection(image, pos2(310., 220.), pos2(-30., 20.)).unwrap();
        assert_eq!(
            crop.pixels([800, 400], false),
            Some(Pixels {
                x: 0,
                y: 0,
                w: 600,
                h: 200
            })
        );
        assert_eq!(crop.pixels([400, 200], false).unwrap().w, 300);
        assert!(Region::selection(image, pos2(30., 30.), image.max).is_none());
        assert!(Region::selection(image, image.center(), image.center()).is_none());
    }

    #[test]
    fn shared_readback_respects_each_crop_and_fractional_edges() {
        let a = Region {
            left: 0.13,
            top: 0.25,
            right: 0.49,
            bottom: 0.75,
        };
        let b = Region {
            left: 0.6,
            right: 0.89,
            ..a
        };
        let union = a.union(b).pixels([10, 8], true).unwrap();
        assert_eq!(
            union,
            Pixels {
                x: 1,
                y: 2,
                w: 8,
                h: 4
            }
        );
        let crop = a.pixels([10, 8], false).unwrap();
        assert_eq!(
            crop,
            Pixels {
                x: 2,
                y: 2,
                w: 2,
                h: 4
            }
        );
        assert!(union.includes(crop));
        assert!(!b.pixels([10, 8], true).unwrap().includes(crop));
    }

    #[test]
    fn zoom_pan_clamps_to_chosen_crop() {
        let a = Region {
            left: 0.125,
            top: 0.25,
            right: 0.875,
            bottom: 0.75,
        };
        let z = a
            .zoom(2., [1., 0.])
            .unwrap()
            .pixels([80, 40], false)
            .unwrap();
        assert_eq!(
            z,
            Pixels {
                x: 40,
                y: 10,
                w: 30,
                h: 10
            }
        );
        assert!(a.zoom(0.9, [0.5; 2]).is_none());
        assert!(a.zoom(2., [-0.1, 0.2]).is_none());
    }

    #[test]
    fn grid_drag_and_resize_remain_on_canvas() {
        for n in 1..=12 {
            for i in 0..n {
                let cell = Region::cell(i, n);
                assert!(cell.valid());
                for j in 0..i {
                    let prev = Region::cell(j, n);
                    assert!(cell.left >= prev.right || cell.top >= prev.bottom);
                }
                for delta in [vec2(4., -2.), vec2(-3., 7.)] {
                    assert!(cell.drag(delta, false, true).valid());
                    assert!(cell.drag(delta, true, false).valid());
                }
            }
        }
    }
}
