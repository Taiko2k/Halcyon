//! Covers as the graphics card takes them: 4x4 blocks of 8 bytes (BC1), with all smaller sizes, an
//! eighth of the memory of plain pixels.

/// A square picture whose side is a power of two.
#[derive(Clone, PartialEq, Eq)]
pub struct Cover {
    pub side: u32,
    /// One after the other, down to 4 px.
    pub blocks: Vec<u8>,
}

impl std::fmt::Debug for Cover {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Cover({} px)", self.side)
    }
}

/// So many sizes a cover has.
pub fn levels(side: u32) -> u32 {
    side.ilog2() - 1
}

/// The bytes of one size.
pub fn bytes(side: u32) -> usize {
    (side as usize / 4).pow(2) * 8
}

impl Cover {
    /// From straight sRGB, 4 bytes per pixel.
    pub fn new(side: u32, mut rgba: Vec<u8>) -> Option<Self> {
        if !side.is_power_of_two() || side < 4 || rgba.len() != (side * side * 4) as usize {
            return None;
        }
        let mut blocks = Vec::new();
        let mut n = side as usize;
        loop {
            for y in (0..n).step_by(4) {
                for x in (0..n).step_by(4) {
                    blocks.extend(block(&std::array::from_fn(|i| {
                        let at = ((y + i / 4) * n + x + i % 4) * 4;
                        [rgba[at], rgba[at + 1], rgba[at + 2]].map(f32::from)
                    })));
                }
            }
            if n == 4 {
                return Some(Self { side, blocks });
            }
            rgba = half(n, &rgba);
            n /= 2;
        }
    }
}

fn half(n: usize, from: &[u8]) -> Vec<u8> {
    let m = n / 2;
    let mut out = Vec::with_capacity(m * m * 4);
    for y in 0..m {
        for x in 0..m {
            for c in 0..4 {
                let at = |dx, dy| f32::from(from[((y * 2 + dy) * n + x * 2 + dx) * 4 + c]);
                // Nearly as light mixes: the squares.
                let sum = at(0, 0).powi(2) + at(1, 0).powi(2) + at(0, 1).powi(2) + at(1, 1).powi(2);
                out.push((sum / 4.0).sqrt().round() as u8);
            }
        }
    }
    out
}

fn pack(c: [f32; 3]) -> u16 {
    let part = |v: f32, most: f32| (v.clamp(0.0, 255.0) / 255.0 * most).round() as u16;
    part(c[0], 31.0) << 11 | part(c[1], 63.0) << 5 | part(c[2], 31.0)
}

fn unpack(c: u16) -> [f32; 3] {
    [f32::from(c >> 11) / 31.0, f32::from(c >> 5 & 63) / 63.0, f32::from(c & 31) / 31.0].map(|v| v * 255.0)
}

/// Two colours, and for each pixel which mix of them it is.
fn block(px: &[[f32; 3]; 16]) -> [u8; 8] {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mean = [0, 1, 2].map(|c| px.iter().map(|p| p[c]).sum::<f32>() / 16.0);
    let off = px.map(|p| [p[0] - mean[0], p[1] - mean[1], p[2] - mean[2]]);
    // The direction in which the colours differ most.
    let mut axis = [0.6, 0.7, 0.4];
    for _ in 0..4 {
        let next = off.iter().fold([0.0; 3], |s, o| {
            let d = dot(*o, axis);
            [s[0] + o[0] * d, s[1] + o[1] * d, s[2] + o[2] * d]
        });
        let len = dot(next, next).sqrt();
        if len < 1e-3 {
            break;
        }
        axis = next.map(|v| v / len);
    }
    let along = off.map(|o| dot(o, axis));
    let (low, high) = along.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    // A little inside, so that the two in between come closer to the rest.
    let inset = (high - low) / 32.0;
    let end = |t: f32| pack([0, 1, 2].map(|c| mean[c] + axis[c] * t));
    let (mut a, mut b) = (end(high - inset), end(low + inset));
    if a < b {
        (a, b) = (b, a);
    }
    let mut bits = 0u32;
    // With both the same, all are the first one.
    if a != b {
        let (ca, cb) = (unpack(a), unpack(b));
        let mix = |t: f32| [0, 1, 2].map(|c| ca[c] + (cb[c] - ca[c]) * t);
        let all = [ca, cb, mix(1.0 / 3.0), mix(2.0 / 3.0)];
        for (i, p) in px.iter().enumerate() {
            let far = |c: &[f32; 3]| (0..3).map(|k| (p[k] - c[k]).powi(2)).sum::<f32>();
            let best = (0..4).min_by(|x, y| far(&all[*x]).total_cmp(&far(&all[*y]))).unwrap();
            bits |= (best as u32) << (2 * i);
        }
    }
    let mut out = [0; 8];
    out[..2].copy_from_slice(&a.to_le_bytes());
    out[2..4].copy_from_slice(&b.to_le_bytes());
    out[4..].copy_from_slice(&bits.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(b: &[u8]) -> [[f32; 3]; 16] {
        let (a, c) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
        assert!(a >= c, "that would be the other mode");
        let bits = u32::from_le_bytes(b[4..8].try_into().unwrap());
        let (ca, cb) = (unpack(a), unpack(c));
        std::array::from_fn(|i| {
            let t = [0.0, 1.0, 1.0 / 3.0, 2.0 / 3.0][(bits >> (2 * i) & 3) as usize];
            [0, 1, 2].map(|k| ca[k] + (cb[k] - ca[k]) * t)
        })
    }

    #[test]
    fn colours_come_back_nearly_as_they_were() {
        let ramp: [[f32; 3]; 16] = std::array::from_fn(|i| [i as f32 * 16.0, 255.0 - i as f32 * 12.0, 40.0]);
        for px in [ramp, [[200.0, 30.0, 90.0]; 16], [[0.0; 3]; 16], [[255.0; 3]; 16]] {
            for (p, q) in px.iter().zip(read(&block(&px))) {
                assert!((0..3).all(|k| (p[k] - q[k]).abs() < 45.0), "{p:?} became {q:?}");
            }
        }
    }

    #[test]
    fn it_has_all_sizes() {
        let c = Cover::new(64, vec![128; 64 * 64 * 4]).unwrap();
        assert_eq!(levels(64), 5);
        assert_eq!(c.blocks.len(), [64, 32, 16, 8, 4].map(bytes).iter().sum::<usize>());
        assert!(Cover::new(60, vec![0; 60 * 60 * 4]).is_none() && Cover::new(64, vec![0; 9]).is_none());
    }
}
