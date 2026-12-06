//! Counters for the Advanced page and the health rule: hook callback time (average, max, and
//! a per-second count of slow callbacks), queue depth, corrections, undos, verify outcomes,
//! hold aborts. The hook writes atomics only. The health rule (SPEC §10): when the hook's p99
//! stays over the threshold for a minute, the app turns itself off and says so.
//! Pure parts (tested): the health window, the averages.
//! Doc: docs/APP.md.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Seconds of history the health rule looks at.
pub const HEALTH_WINDOW_S: usize = 60;
/// Callbacks needed in the window before the rule may fire.
pub const HEALTH_MIN_SAMPLES: u64 = 200;
/// Seconds with callbacks needed in the window before the rule may fire.
pub const HEALTH_MIN_SECONDS: usize = 20;

#[derive(Default)]
pub struct Stats {
    pub callbacks: AtomicU64,
    pub callback_us_sum: AtomicU64,
    pub callback_us_max: AtomicU32,
    /// Callbacks over the slow threshold (set from the settings).
    pub slow: AtomicU64,
    pub slow_threshold_us: AtomicU32,
    pub queue: AtomicU32,
    pub queue_max: AtomicU32,
    pub corrections: AtomicU64,
    pub undos: AtomicU64,
    pub suggestions_taken: AtomicU64,
    pub reverts_retyped: AtomicU64,
    pub holds_aborted: AtomicU64,
    pub held_keys: AtomicU64,
    pub verify_mismatch: AtomicU64,
    pub verify_late: AtomicU64,
    /// WoW link (docs/WOW-LINK.md): corrections the strip confirmed / skipped for no valid
    /// strip (none, black, bad parity, not back in time) / skipped for a strip that did not fit.
    pub link_ok: AtomicU64,
    pub link_none: AtomicU64,
    pub link_mismatch: AtomicU64,
    pub probes_sent: AtomicU64,
    pub probes_seen: AtomicU64,
    pub hook_reinstalls: AtomicU64,
    pub words_typed: AtomicU64,
    /// The last correction's SendInput time, microseconds.
    pub last_send_us: AtomicU32,
    pub send_us_max: AtomicU32,
}

impl Stats {
    pub const fn new() -> Stats {
        Stats {
            callbacks: AtomicU64::new(0),
            callback_us_sum: AtomicU64::new(0),
            callback_us_max: AtomicU32::new(0),
            slow: AtomicU64::new(0),
            slow_threshold_us: AtomicU32::new(1000),
            queue: AtomicU32::new(0),
            queue_max: AtomicU32::new(0),
            corrections: AtomicU64::new(0),
            undos: AtomicU64::new(0),
            suggestions_taken: AtomicU64::new(0),
            reverts_retyped: AtomicU64::new(0),
            holds_aborted: AtomicU64::new(0),
            held_keys: AtomicU64::new(0),
            verify_mismatch: AtomicU64::new(0),
            verify_late: AtomicU64::new(0),
            link_ok: AtomicU64::new(0),
            link_none: AtomicU64::new(0),
            link_mismatch: AtomicU64::new(0),
            probes_sent: AtomicU64::new(0),
            probes_seen: AtomicU64::new(0),
            hook_reinstalls: AtomicU64::new(0),
            words_typed: AtomicU64::new(0),
            last_send_us: AtomicU32::new(0),
            send_us_max: AtomicU32::new(0),
        }
    }

    /// The hook records one callback (microseconds). Atomics only.
    #[inline]
    pub fn hook_callback(&self, us: u32) {
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        self.callback_us_sum.fetch_add(us as u64, Ordering::Relaxed);
        self.callback_us_max.fetch_max(us, Ordering::Relaxed);
        if us > self.slow_threshold_us.load(Ordering::Relaxed) {
            self.slow.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn queue_push(&self) {
        let n = self.queue.fetch_add(1, Ordering::Relaxed) + 1;
        self.queue_max.fetch_max(n, Ordering::Relaxed);
    }

    pub fn queue_pop(&self) {
        let _ = self.queue.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.saturating_sub(1)));
    }

    pub fn callback_avg_us(&self) -> f64 {
        let n = self.callbacks.load(Ordering::Relaxed);
        if n == 0 { 0.0 } else { self.callback_us_sum.load(Ordering::Relaxed) as f64 / n as f64 }
    }

    /// One line for the log and the tooltip.
    pub fn summary(&self) -> String {
        format!(
            "hook n={} avg={:.1}µs max={}µs slow={} queue max={} corrections={} undos={} retyped={} aborts={} held={} verify mismatch={} late={} link ok={} none={} mismatch={} probes {}/{} reinstalls={} send max={}µs",
            self.callbacks.load(Ordering::Relaxed),
            self.callback_avg_us(),
            self.callback_us_max.load(Ordering::Relaxed),
            self.slow.load(Ordering::Relaxed),
            self.queue_max.load(Ordering::Relaxed),
            self.corrections.load(Ordering::Relaxed),
            self.undos.load(Ordering::Relaxed),
            self.reverts_retyped.load(Ordering::Relaxed),
            self.holds_aborted.load(Ordering::Relaxed),
            self.held_keys.load(Ordering::Relaxed),
            self.verify_mismatch.load(Ordering::Relaxed),
            self.verify_late.load(Ordering::Relaxed),
            self.link_ok.load(Ordering::Relaxed),
            self.link_none.load(Ordering::Relaxed),
            self.link_mismatch.load(Ordering::Relaxed),
            self.probes_seen.load(Ordering::Relaxed),
            self.probes_sent.load(Ordering::Relaxed),
            self.hook_reinstalls.load(Ordering::Relaxed),
            self.send_us_max.load(Ordering::Relaxed),
        )
    }
}

/// The process-wide counters (the hook has no handle to pass around).
pub static STATS: Stats = Stats::new();

/// The health rule over per-second buckets of (callbacks, slow callbacks). Sampled by the
/// engine thread from the counters above; pure so it can be tested with made-up numbers.
#[derive(Clone, Debug)]
pub struct Health {
    buckets: Vec<(u64, u64)>,
    head: usize,
    last_second: u64,
    last_total: u64,
    last_slow: u64,
}

impl Default for Health {
    fn default() -> Self {
        Health::new()
    }
}

impl Health {
    pub fn new() -> Health {
        Health { buckets: vec![(0, 0); HEALTH_WINDOW_S], head: 0, last_second: 0, last_total: 0, last_slow: 0 }
    }

    /// Feed the running totals at `second`. Returns true when the rule fires: in every one of
    /// the last `HEALTH_WINDOW_S` seconds that had callbacks (at least `HEALTH_MIN_SECONDS`
    /// of them), over 1 % were slow, with at least `HEALTH_MIN_SAMPLES` callbacks in the
    /// window. One bad second inside a good minute is a blip, not a problem.
    pub fn sample(&mut self, second: u64, total: u64, slow: u64) -> bool {
        if second == self.last_second {
            return false;
        }
        // seconds with no sample are empty buckets
        let gap = (second.saturating_sub(self.last_second)).min(HEALTH_WINDOW_S as u64) as usize;
        for _ in 0..gap {
            self.head = (self.head + 1) % HEALTH_WINDOW_S;
            self.buckets[self.head] = (0, 0);
        }
        self.buckets[self.head] = (total.saturating_sub(self.last_total), slow.saturating_sub(self.last_slow));
        self.last_second = second;
        self.last_total = total;
        self.last_slow = slow;
        let busy: Vec<&(u64, u64)> = self.buckets.iter().filter(|(n, _)| *n > 0).collect();
        let n: u64 = busy.iter().map(|(n, _)| n).sum();
        if n < HEALTH_MIN_SAMPLES || busy.len() < HEALTH_MIN_SECONDS {
            return false;
        }
        // the p99 is over the threshold when more than 1 % of callbacks were slow
        busy.iter().all(|(n, s)| s * 100 > *n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_health_rule_fires_after_a_minute_of_slow_callbacks_and_not_on_a_blip() {
        let mut h = Health::new();
        // a minute of healthy typing: 10 callbacks a second, none slow
        for s in 1..=60 {
            assert!(!h.sample(s, s * 10, 0));
        }
        // one bad second
        assert!(!h.sample(61, 620, 20), "a blip inside a good minute is not a problem");
        // a bad minute: 10 % slow every second
        let mut fired_at = None;
        for s in 62..=130 {
            if h.sample(s, 620 + (s - 61) * 10, 20 + (s - 61)) && fired_at.is_none() {
                fired_at = Some(s);
            }
        }
        assert_eq!(fired_at, Some(120), "fires once the good seconds have left the window (61..120 are bad)");
        // the same second twice is ignored
        assert!(!h.sample(130, 1_000_000, 1_000_000));
    }

    #[test]
    fn too_few_samples_never_fire_and_gaps_are_empty() {
        let mut h = Health::new();
        for s in 1..=19 {
            assert!(!h.sample(s, s * 20, s * 20), "19 bad seconds, 380 callbacks: not a minute yet");
        }
        assert!(h.sample(20, 400, 400), "20 bad seconds with 400 callbacks");
        let mut h = Health::new();
        for s in 1..=30 {
            assert!(!h.sample(s, s * 5, s * 5), "all slow but only {} callbacks", s * 5);
        }
        assert!(!h.sample(1000, 150 + 100, 150 + 100), "999 s later the old buckets are gone");
    }

    #[test]
    fn counters_and_averages() {
        let s = Stats::new();
        s.hook_callback(10);
        s.hook_callback(2000);
        assert_eq!(s.callbacks.load(Ordering::Relaxed), 2);
        assert_eq!(s.callback_us_max.load(Ordering::Relaxed), 2000);
        assert_eq!(s.slow.load(Ordering::Relaxed), 1);
        assert!((s.callback_avg_us() - 1005.0).abs() < 1e-9);
        s.queue_push();
        s.queue_push();
        s.queue_pop();
        s.queue_pop();
        s.queue_pop();
        assert_eq!(s.queue.load(Ordering::Relaxed), 0);
        assert_eq!(s.queue_max.load(Ordering::Relaxed), 2);
        assert!(s.summary().starts_with("hook n=2"));
    }
}
