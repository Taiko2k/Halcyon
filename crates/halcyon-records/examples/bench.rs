//! How long the simulation takes: `cargo run --release -p halcyon-records --example bench [COUNT] [STEPS BETWEEN]`.

use std::time::Instant;

use glam::{Quat, Vec3};
use halcyon_records::{STEP, World};

fn main() {
    let count: u32 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(100);
    let every: u32 = std::env::args().nth(2).and_then(|a| a.parse().ok()).unwrap_or(8);
    let spread = 0.45 * (count as f32 / 100.0).sqrt().max(1.0);
    let mut w = World::new(0.0);
    let (mut times, mut settled) = (Vec::new(), None);
    let mut step = |w: &mut World| {
        let t = Instant::now();
        w.step();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    };
    for id in 0..count {
        let a = id as f32 * 2.4;
        let r = spread * ((id * 7 % 10) as f32 / 10.0).sqrt();
        let rot = Quat::from_rotation_y(a) * Quat::from_rotation_x(-1.3 + 0.5 * (a * 1.7).sin());
        w.put(id, Vec3::new(r * a.cos(), 4.0, r * a.sin()), rot, Vec3::NEG_Y, Vec3::new(a.sin(), 0.5, a.cos()));
        (0..every).for_each(|_| step(&mut w));
    }
    for n in 0..(20.0 / STEP) as u32 {
        if w.at_rest() {
            settled = Some(n as f32 * STEP);
            break;
        }
        step(&mut w);
    }
    let n = times.len();
    let mean = times.iter().sum::<f64>() / n as f64;
    times.sort_by(f64::total_cmp);
    println!("{count} records, {n} steps of {:.1} ms: mean {mean:.3} ms, 99 % below {:.3} ms, most {:.3} ms", STEP * 1000.0, times[n * 99 / 100], times[n - 1]);
    println!("at rest {} s after the last one, highest at {:.2} m", settled.map_or("not even 20".into(), |s| format!("{s:.1}")), w.places().map(|p| p.1.y).fold(0.0, f32::max));
}
