//! How long the network takes for 10 ms of sound: `cargo run --release -p dpdfnet --example speed`.

use std::time::Instant;

use dpdfnet::{Denoiser, HOP};

fn main() {
    let mut denoiser = Denoiser::new(1);
    let mut times: Vec<f64> = (0..3000)
        .map(|i| {
            let mut hop = [std::array::from_fn(|j| {
                ((i * HOP + j) * 7919 % 1009) as f32 / 1e4
            })];
            let started = Instant::now();
            denoiser.process(&mut hop, 0.0);
            started.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let at = |share: f64| times[(times.len() as f64 * share) as usize];
    println!(
        "fastest {:.2} ms, median {:.2} ms, 99 % below {:.2} ms",
        times[0],
        at(0.5),
        at(0.99)
    );
}
