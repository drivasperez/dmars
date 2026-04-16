//! Per-warrior runtime state: process queue (FIFO of pending PCs) and
//! identity. The queue is a fixed-size ring buffer sized to
//! `max_processes` — pmars caps each warrior at `taskNum` processes and we
//! mirror that.

use crate::sim::core::LoadedWarrior;

#[derive(Debug)]
pub struct Warrior {
    pub id: usize,
    pub name: Option<String>,
    pub position: u32,
    pub length: u32,
    queue: Box<[u32]>,
    head: u32,
    tail: u32,
    len: u32,
    capacity: u32,
}

impl Warrior {
    pub fn new(id: usize, name: Option<String>, loaded: LoadedWarrior, max_processes: u32) -> Self {
        assert!(max_processes > 0, "max_processes must be positive");
        let capacity = max_processes;
        let mut queue = vec![0u32; capacity as usize].into_boxed_slice();
        queue[0] = loaded.start_pc;
        Self {
            id,
            name,
            position: loaded.position,
            length: loaded.length,
            queue,
            head: 0,
            tail: 1,
            len: 1,
            capacity,
        }
    }

    /// Number of live processes.
    #[inline]
    pub fn processes(&self) -> u32 {
        self.len
    }

    #[inline]
    pub fn is_alive(&self) -> bool {
        self.len > 0
    }

    /// Dequeue the next PC for this warrior. Returns `None` if dead.
    #[inline]
    pub fn pop(&mut self) -> Option<u32> {
        if self.len == 0 {
            return None;
        }
        let pc = self.queue[self.head as usize];
        self.head += 1;
        if self.head == self.capacity {
            self.head = 0;
        }
        self.len -= 1;
        Some(pc)
    }

    /// Enqueue a PC at the tail. No-op if at capacity (matches pmars: SPL
    /// silently drops when the warrior is at `taskNum`).
    #[inline]
    pub fn push(&mut self, pc: u32) {
        if self.len == self.capacity {
            return;
        }
        self.queue[self.tail as usize] = pc;
        self.tail += 1;
        if self.tail == self.capacity {
            self.tail = 0;
        }
        self.len += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(start_pc: u32) -> LoadedWarrior {
        LoadedWarrior { position: 0, length: 1, start_pc }
    }

    #[test]
    fn starts_with_one_process_at_start_pc() {
        let w = Warrior::new(0, None, loaded(42), 8);
        assert_eq!(w.processes(), 1);
        assert!(w.is_alive());
    }

    #[test]
    fn pop_returns_start_pc_then_empty() {
        let mut w = Warrior::new(0, None, loaded(42), 8);
        assert_eq!(w.pop(), Some(42));
        assert_eq!(w.pop(), None);
        assert!(!w.is_alive());
    }

    #[test]
    fn push_and_pop_round_robin() {
        let mut w = Warrior::new(0, None, loaded(0), 4);
        // queue: [0]
        w.push(1);
        w.push(2);
        // queue: [0, 1, 2]
        assert_eq!(w.pop(), Some(0));
        assert_eq!(w.pop(), Some(1));
        w.push(3);
        assert_eq!(w.pop(), Some(2));
        assert_eq!(w.pop(), Some(3));
        assert_eq!(w.pop(), None);
    }

    #[test]
    fn ring_wraps_around_capacity() {
        let mut w = Warrior::new(0, None, loaded(0), 4);
        for i in 0..3 {
            w.push(100 + i);
        }
        // len=4, full
        for i in 0..4 {
            let want = if i == 0 { 0 } else { 100 + i - 1 };
            assert_eq!(w.pop(), Some(want));
        }
        // refill — exercises wrap.
        for i in 0..4 {
            w.push(200 + i);
        }
        for i in 0..4 {
            assert_eq!(w.pop(), Some(200 + i));
        }
    }

    #[test]
    fn push_at_capacity_is_silent_drop() {
        let mut w = Warrior::new(0, None, loaded(0), 2);
        w.push(1); // len=2, full
        w.push(99); // dropped
        assert_eq!(w.pop(), Some(0));
        assert_eq!(w.pop(), Some(1));
        assert_eq!(w.pop(), None);
    }
}
