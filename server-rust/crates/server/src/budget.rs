//! Memory budgets shared by every session. A bound per connection is not enough: 400 connections that each
//! keep 4 MiB for a resume already make 1.6 GB (measured: the server was OOM-killed at 1 GB in a 400-player
//! room). A budget caps the sum.

use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;

/// A queue keeps the corresponding immutable Bytes alive until it releases this key.
/// Equal contents in distinct allocations still cost memory separately.
#[derive(Debug, Hash, PartialEq, Eq, Clone, Copy)]
pub(crate) struct SharedPayload {
    address: usize,
    len: usize,
}

#[derive(Debug)]
pub struct Budget {
    used: AtomicUsize,
    max: usize,
    recipients: Mutex<FxHashMap<SharedPayload, usize>>,
}

impl Budget {
    pub fn new(max: usize) -> Self {
        Self { used: AtomicUsize::new(0), max, recipients: Mutex::default() }
    }

    pub(crate) fn reserve_shared(&self, bytes: &Bytes, limited: bool) -> Option<SharedPayload> {
        let payload = SharedPayload { address: bytes.as_ptr() as usize, len: bytes.len() };
        let mut recipients = self.recipients.lock();
        if let Some(count) = recipients.get_mut(&payload) {
            if limited && self.exceeded() {
                return None;
            }
            *count += 1;
        } else {
            if limited {
                if !self.try_add(payload.len) {
                    return None;
                }
            } else {
                self.add(payload.len);
            }
            recipients.insert(payload, 1);
        }
        Some(payload)
    }

    pub(crate) fn release(&self, mut bytes: usize, shared: &mut Vec<SharedPayload>) {
        if shared.is_empty() {
            self.sub(bytes);
            return;
        }
        let mut recipients = self.recipients.lock();
        for payload in shared.drain(..) {
            let count = recipients.get_mut(&payload).expect("queued payload");
            *count -= 1;
            if *count == 0 {
                recipients.remove(&payload);
            } else {
                bytes -= payload.len;
            }
        }
        self.sub(bytes);
    }

    pub fn add(&self, n: usize) {
        self.used.fetch_add(n, Ordering::Relaxed);
    }

    pub fn sub(&self, n: usize) {
        self.used.fetch_sub(n, Ordering::Relaxed);
    }

    pub fn used(&self) -> usize {
        self.used.load(Ordering::Relaxed)
    }

    pub fn utilization(&self) -> f64 {
        if self.max == 0 { 0.0 } else { self.used() as f64 / self.max as f64 }
    }

    pub fn exceeded(&self) -> bool {
        self.used() > self.max
    }

    /// Check and charge in a single operation across concurrent producers.
    pub fn try_add(&self, n: usize) -> bool {
        self.used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(n).filter(|&total| total <= self.max)
            })
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_producer_can_claim_the_last_bytes() {
        let budget = Budget::new(100);
        budget.add(90);
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        budget.try_add(10)
                    })
                })
                .collect();
            assert_eq!(workers.into_iter().map(|h| h.join().unwrap()).filter(|&ok| ok).count(), 1);
        });
        assert_eq!(budget.used(), 100);
        assert!(!budget.try_add(usize::MAX));
        budget.sub(100);
        assert_eq!(budget.used(), 0);
    }
}
