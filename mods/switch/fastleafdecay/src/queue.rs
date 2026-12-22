//! The leaves waiting for their turn to fall: what is queued, when it is due, how many may be
//! handled in one tick. Free of the game's API, so it has tests.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

/// The most positions waiting at once per level, against a forest felled in one go. A position
/// that doesn't fit is dropped: the game's own random tick still takes that leaf, only later.
pub const MAX_QUEUED: usize = 20_000;

/// The positions the six neighbours of `pos` stand at.
pub fn neighbours(pos: [i32; 3]) -> [[i32; 3]; 6] {
    let [x, y, z] = pos;
    [
        [x.wrapping_add(1), y, z],
        [x.wrapping_sub(1), y, z],
        [x, y.wrapping_add(1), z],
        [x, y.wrapping_sub(1), z],
        [x, y, z.wrapping_add(1)],
        [x, y, z.wrapping_sub(1)],
    ]
}

/// A tiny xorshift generator for the delays: they only need to look uneven.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A tick count in `min..=max` (swapped when given the wrong way round, `min` at least 1).
    pub fn delay(&mut self, min: i64, max: i64) -> i64 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        let lo = lo.max(1);
        let hi = hi.max(lo);
        let span = (hi - lo + 1) as u64;
        lo + (self.next() % span) as i64
    }
}

/// One level's waiting leaves, with the level's own tick count as the clock.
#[derive(Debug, Default)]
pub struct Queue {
    /// The level's ticks so far (`tick` adds one).
    now: i64,
    seq: u64,
    heap: BinaryHeap<Reverse<(i64, u64, [i32; 3])>>,
    queued: HashSet<[i32; 3]>,
}

impl Queue {
    #[cfg(test)]
    pub fn new() -> Queue {
        Queue::default()
    }

    /// The level's clock.
    #[cfg(test)]
    pub fn now(&self) -> i64 {
        self.now
    }

    /// How many positions wait.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// Lets one tick of the level pass.
    pub fn tick(&mut self) {
        self.now = self.now.saturating_add(1);
    }

    /// Queues `pos` to come due `delay` ticks from now. False when it already waits or the queue
    /// is full.
    pub fn push(&mut self, pos: [i32; 3], delay: i64) -> bool {
        if self.queued.len() >= MAX_QUEUED || !self.queued.insert(pos) {
            return false;
        }
        self.seq = self.seq.wrapping_add(1);
        self.heap.push(Reverse((self.now.saturating_add(delay.max(1)), self.seq, pos)));
        true
    }

    /// Takes up to `budget` positions that are due, the earliest first.
    pub fn take_due(&mut self, budget: usize) -> Vec<[i32; 3]> {
        let mut out = Vec::new();
        while out.len() < budget {
            match self.heap.peek() {
                Some(Reverse((due, _, _))) if *due <= self.now => {}
                _ => break,
            }
            if let Some(Reverse((_, _, pos))) = self.heap.pop() {
                self.queued.remove(&pos);
                out.push(pos);
            }
        }
        out
    }

    /// Forgets everything (the server stops, the setting is switched off).
    pub fn clear(&mut self) {
        self.heap.clear();
        self.queued.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_due_before_its_time() {
        let mut q = Queue::new();
        assert!(q.push([1, 2, 3], 3));
        q.tick();
        q.tick();
        assert!(q.take_due(10).is_empty());
        q.tick();
        assert_eq!(q.take_due(10), vec![[1, 2, 3]]);
        assert!(q.is_empty());
    }

    #[test]
    fn a_position_waits_once() {
        let mut q = Queue::new();
        assert!(q.push([0, 0, 0], 2));
        assert!(!q.push([0, 0, 0], 1));
        assert_eq!(q.len(), 1);
        q.tick();
        q.tick();
        assert_eq!(q.take_due(10).len(), 1);
        // Once taken it may be queued again.
        assert!(q.push([0, 0, 0], 1));
    }

    #[test]
    fn the_budget_limits_each_tick_and_the_earliest_go_first() {
        let mut q = Queue::new();
        q.push([3, 0, 0], 3);
        q.push([1, 0, 0], 1);
        q.push([2, 0, 0], 2);
        for _ in 0..5 {
            q.tick();
        }
        assert_eq!(q.take_due(2), vec![[1, 0, 0], [2, 0, 0]]);
        assert_eq!(q.take_due(2), vec![[3, 0, 0]]);
        assert!(q.take_due(2).is_empty());
    }

    #[test]
    fn the_queue_has_a_ceiling() {
        let mut q = Queue::new();
        for i in 0..MAX_QUEUED as i32 {
            assert!(q.push([i, 0, 0], 5));
        }
        assert!(!q.push([-1, -1, -1], 5));
        assert_eq!(q.len(), MAX_QUEUED);
        q.clear();
        assert!(q.is_empty());
        assert!(q.push([-1, -1, -1], 5));
    }

    #[test]
    fn a_zero_or_negative_delay_still_waits_a_tick() {
        let mut q = Queue::new();
        q.push([0, 0, 0], 0);
        q.push([1, 0, 0], -9);
        assert!(q.take_due(10).is_empty());
        q.tick();
        assert_eq!(q.take_due(10).len(), 2);
    }

    #[test]
    fn neighbours_are_the_six_sides() {
        let n = neighbours([10, 64, -3]);
        assert_eq!(n.len(), 6);
        for p in n {
            let d = (p[0] - 10).abs() + (p[1] - 64).abs() + (p[2] + 3).abs();
            assert_eq!(d, 1);
        }
        // At the edge of the number range nothing panics.
        let _ = neighbours([i32::MAX, i32::MIN, i32::MAX]);
    }

    #[test]
    fn delays_stay_in_range() {
        let mut r = Rng::new(12345);
        let mut seen = HashSet::new();
        for _ in 0..500 {
            let d = r.delay(4, 12);
            assert!((4..=12).contains(&d));
            seen.insert(d);
        }
        assert!(seen.len() > 4, "the delays should vary");
        // Wrong way round, zero and equal bounds are tolerated.
        assert!((3..=7).contains(&r.delay(7, 3)));
        assert_eq!(r.delay(0, 0), 1);
        assert_eq!(r.delay(5, 5), 5);
        let _ = Rng::new(0).delay(1, i64::MAX);
    }
}
