//! Makes the frames of a film softer at its corners and at its beginning, for one that floats with
//! nothing around it. The pixels are multiplied by their alpha, as the compositor wants them.

#[derive(Clone, Copy, Debug, Default)]
pub struct Soft {
    /// Radius of the corners, for each px of the longer side.
    pub corner: f32,
    /// It fades in for so long, s.
    pub fade: f64,
}

/// Light is what is multiplied, but the bytes aren't light.
fn dim(px: &mut [u8], alpha: f32) {
    let k = alpha.powf(1.0 / 2.2);
    px[..3].iter_mut().for_each(|v| *v = (f32::from(*v) * k).round() as u8);
    px[3] = (f32::from(px[3]) * alpha).round() as u8;
}

impl Soft {
    /// `age`: of this frame, from the beginning, s.
    pub fn apply(&self, frame: &mut [u8], w: usize, age: f64) {
        if w == 0 || frame.len() / 4 < w {
            return;
        }
        if age < self.fade {
            let alpha = ((age + 0.01) / self.fade).min(1.0) as f32;
            frame.chunks_exact_mut(4).for_each(|p| dim(p, alpha));
        }
        let h = frame.len() / 4 / w;
        let r = (self.corner * w.max(h) as f32).min(w.min(h) as f32 * 0.5);
        if r <= 0.0 {
            return;
        }
        // The compositor samples up to the edge of the quad. End on transparent
        // texels, with a short transition proportional to the picture's size.
        let width = (w.max(h) as f32 / 640.0).clamp(1.0, 6.0).min(r);
        let n = r.ceil() as usize;
        let edge = width.ceil() as usize;
        for y in 0..h.div_ceil(2) {
            let row = y < edge;
            let columns = if row { w.div_ceil(2) } else if y < n { n } else { edge };
            for x in 0..columns {
                // Signed distance inside the rounded rectangle, from texel centres.
                let inset = if x < n && y < n {
                    r - (r - x as f32 - 0.5).hypot(r - y as f32 - 0.5)
                } else {
                    x.min(y) as f32 + 0.5
                };
                let alpha = ((inset - 0.5) / width).clamp(0.0, 1.0);
                if alpha >= 1.0 {
                    continue;
                }
                let mut paint = |x: usize, y: usize| dim(&mut frame[(y * w + x) * 4..][..4], alpha);
                paint(x, y);
                if x != w - 1 - x {
                    paint(w - 1 - x, y);
                }
                if y != h - 1 - y {
                    paint(x, h - 1 - y);
                    if x != w - 1 - x {
                        paint(w - 1 - x, h - 1 - y);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_four_edges_fade_to_clear_without_softening_the_picture() {
        let (w, h) = (1921, 1081);
        let mut frame = vec![255; w * h * 4];
        Soft { corner: 0.022, fade: 0.0 }.apply(&mut frame, w, 1.0);
        let pixel = |x, y| &frame[(y * w + x) * 4..][..4];
        for i in 0..=4 {
            let p = pixel(i, h / 2);
            assert_eq!(p, pixel(w - 1 - i, h / 2));
            assert_eq!(p, pixel(w / 2, i));
            assert_eq!(p, pixel(w / 2, h - 1 - i));
        }
        assert_eq!(pixel(0, h / 2), [0; 4]);
        assert!(pixel(1, h / 2)[3] > 0 && pixel(1, h / 2)[3] < pixel(2, h / 2)[3]);
        assert_eq!(pixel(4, h / 2), [255; 4]);
    }

    #[test]
    fn corners_are_cut_and_the_rest_is_left_alone() {
        let (w, h) = (640, 360);
        let mut f = vec![255; w * h * 4];
        let soft = Soft { corner: 0.022, fade: 0.1 };
        soft.apply(&mut f, w, 1.0);
        let at = |f: &[u8], x: usize, y: usize| f[(y * w + x) * 4..][..4].to_vec();
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(at(&f, x, y), [0; 4]);
        }
        for (x, y) in [(20, 1), (1, 20), (15, 15), (w / 2, h / 2)] {
            assert_eq!(at(&f, x, y), [255; 4]);
        }
        soft.apply(&mut f, w, 0.04);
        assert_eq!(at(&f, w / 2, h / 2)[3], 128);
        // Tiny ones too, and without any wish nothing happens.
        soft.apply(&mut [255; 16], 2, 0.0);
        let mut f = [9; 64];
        Soft::default().apply(&mut f, 4, 0.0);
        assert_eq!(f, [9; 64]);
    }
}
