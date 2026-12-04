//! QueryPerformanceCounter helpers (spikes/keys/src/qpc.rs, without the histogram: the
//! counters live in `stats`).

use std::sync::OnceLock;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

static FREQ: OnceLock<i64> = OnceLock::new();

pub fn freq() -> i64 {
    *FREQ.get_or_init(|| unsafe {
        let mut f = 0i64;
        let _ = QueryPerformanceFrequency(&mut f);
        f.max(1)
    })
}

#[inline]
pub fn now() -> i64 {
    let mut t = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
    }
    t
}

#[inline]
pub fn ticks_to_us(ticks: i64) -> f64 {
    ticks as f64 * 1_000_000.0 / freq() as f64
}

#[inline]
pub fn ticks_to_ms(ticks: i64) -> u64 {
    (ticks.max(0) as u128 * 1000 / freq() as u128) as u64
}
