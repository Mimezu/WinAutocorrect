//! QueryPerformanceCounter helpers and a lock-free histogram for callback timing.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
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

/// Bins of 0.1 µs from 0 to 200 µs (2000 bins), then 1 µs bins up to 2 ms (1800 bins), then overflow.
pub struct Hist {
    fine: Box<[AtomicU32]>,
    coarse: Box<[AtomicU32]>,
    over: AtomicU32,
    count: AtomicU64,
    max_ticks: AtomicU64,
    sum_ticks: AtomicU64,
}

const FINE_BINS: usize = 2000; // 0.1 µs each → 200 µs
const COARSE_BINS: usize = 1800; // 1 µs each → 200 µs .. 2000 µs

impl Hist {
    pub fn new() -> Hist {
        Hist {
            fine: (0..FINE_BINS).map(|_| AtomicU32::new(0)).collect(),
            coarse: (0..COARSE_BINS).map(|_| AtomicU32::new(0)).collect(),
            over: AtomicU32::new(0),
            count: AtomicU64::new(0),
            max_ticks: AtomicU64::new(0),
            sum_ticks: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn record(&self, ticks: i64) {
        let ticks = ticks.max(0);
        let us = ticks_to_us(ticks);
        if us < 200.0 {
            self.fine[(us * 10.0) as usize].fetch_add(1, Ordering::Relaxed);
        } else if us < 2000.0 {
            self.coarse[(us as usize) - 200].fetch_add(1, Ordering::Relaxed);
        } else {
            self.over.fetch_add(1, Ordering::Relaxed);
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        self.sum_ticks.fetch_add(ticks as u64, Ordering::Relaxed);
        self.max_ticks.fetch_max(ticks as u64, Ordering::Relaxed);
    }

    pub fn reset(&self) {
        for b in self.fine.iter().chain(self.coarse.iter()) {
            b.store(0, Ordering::Relaxed);
        }
        self.over.store(0, Ordering::Relaxed);
        self.count.store(0, Ordering::Relaxed);
        self.max_ticks.store(0, Ordering::Relaxed);
        self.sum_ticks.store(0, Ordering::Relaxed);
    }

    pub fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    pub fn max_us(&self) -> f64 {
        ticks_to_us(self.max_ticks.load(Ordering::Relaxed) as i64)
    }

    pub fn mean_us(&self) -> f64 {
        let n = self.count();
        if n == 0 { 0.0 } else { ticks_to_us(self.sum_ticks.load(Ordering::Relaxed) as i64) / n as f64 }
    }

    /// Upper edge of the bin holding percentile `p` (0..1), in µs.
    pub fn percentile_us(&self, p: f64) -> f64 {
        let n = self.count();
        if n == 0 {
            return 0.0;
        }
        let target = ((n as f64) * p).ceil().max(1.0) as u64;
        let mut acc = 0u64;
        for (i, b) in self.fine.iter().enumerate() {
            acc += b.load(Ordering::Relaxed) as u64;
            if acc >= target {
                return (i + 1) as f64 * 0.1;
            }
        }
        for (i, b) in self.coarse.iter().enumerate() {
            acc += b.load(Ordering::Relaxed) as u64;
            if acc >= target {
                return (200 + i + 1) as f64;
            }
        }
        self.max_us()
    }

    pub fn summary(&self) -> String {
        format!(
            "n={} p50={:.1}µs p90={:.1}µs p99={:.1}µs p99.9={:.1}µs max={:.1}µs mean={:.1}µs",
            self.count(),
            self.percentile_us(0.50),
            self.percentile_us(0.90),
            self.percentile_us(0.99),
            self.percentile_us(0.999),
            self.max_us(),
            self.mean_us()
        )
    }
}

/// Percentiles of a plain sample vector (µs).
pub fn pct(v: &mut Vec<f64>, p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let i = (((v.len() as f64) * p).ceil() as usize).clamp(1, v.len()) - 1;
    v[i]
}
