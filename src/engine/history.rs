//! Fixed-capacity rolling series.

use std::collections::VecDeque;

#[derive(Debug, Clone)]
pub struct Ring<T> {
    cap: usize,
    items: VecDeque<T>,
}

impl<T: Copy> Ring<T> {
    pub fn new(cap: usize) -> Self {
        assert!(cap > 0, "ring capacity must be positive");
        Self { cap, items: VecDeque::with_capacity(cap) }
    }

    pub fn push(&mut self, value: T) {
        if self.items.len() == self.cap {
            self.items.pop_front();
        }
        self.items.push_back(value);
    }

    /// Oldest first.
    pub fn to_vec(&self) -> Vec<T> {
        self.items.iter().copied().collect()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
}

/// Bytes per second from two cumulative counters. A counter that went
/// backwards (adapter reset, wrap) yields 0 instead of a huge spike.
pub fn rate(previous: u64, current: u64, elapsed_secs: f64) -> u64 {
    if elapsed_secs <= 0.0 || current < previous {
        return 0;
    }
    ((current - previous) as f64 / elapsed_secs).round() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_drops_oldest_when_full() {
        let mut r = Ring::new(3);
        for v in 1..=5 {
            r.push(v);
        }
        assert_eq!(r.to_vec(), vec![3, 4, 5]);
        assert_eq!(r.len(), 3);
    }

    #[test]
    fn rate_handles_resets_and_zero_time() {
        assert_eq!(rate(100, 300, 2.0), 100);
        assert_eq!(rate(300, 100, 1.0), 0);
        assert_eq!(rate(0, 100, 0.0), 0);
    }
}
