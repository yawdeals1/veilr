//! Screenshots queued for the next Coding help request (SCR-005, F-CD-04).
//!
//! The add-screenshot hotkey pushes a shot here; the Code request then sends the queued
//! shots plus one of the current screen, so the queue holds at most
//! [`MAX_QUEUED`] = [`MAX_SHOTS_PER_REQUEST`] − 1. Shots stay in memory only (SCR-004).

use std::sync::{Mutex, MutexGuard};

use veilr_contract::{CapturedImage, MAX_SHOTS_PER_REQUEST};

use crate::CaptureError;

/// Most shots the queue holds (the request adds one more of the current screen).
pub const MAX_QUEUED: usize = MAX_SHOTS_PER_REQUEST - 1;

/// A bounded, in-memory queue of screenshots.
#[derive(Debug, Default)]
pub struct ShotQueue(Mutex<Vec<CapturedImage>>);

impl ShotQueue {
    fn lock(&self) -> MutexGuard<'_, Vec<CapturedImage>> {
        // Plain data; a panic mid-push can't leave it inconsistent.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether another shot fits.
    pub fn has_room(&self) -> bool {
        self.lock().len() < MAX_QUEUED
    }

    /// Adds a shot. Returns how many are queued now, or [`CaptureError::QueueFull`].
    pub fn push(&self, shot: CapturedImage) -> Result<usize, CaptureError> {
        let mut q = self.lock();
        if q.len() >= MAX_QUEUED {
            return Err(CaptureError::QueueFull);
        }
        q.push(shot);
        Ok(q.len())
    }

    /// Takes every queued shot, oldest first, leaving the queue empty.
    pub fn take(&self) -> Vec<CapturedImage> {
        std::mem::take(&mut *self.lock())
    }

    /// Number of queued shots.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// True when nothing is queued.
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Drops every queued shot.
    pub fn clear(&self) {
        self.lock().clear();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn shot(n: u8) -> CapturedImage {
        CapturedImage {
            bytes: vec![n],
            mime: "image/png".into(),
            width: 1,
            height: 1,
        }
    }

    #[test]
    fn holds_three_then_refuses_and_take_empties_in_order() {
        let q = ShotQueue::default();
        for n in 1..=3 {
            assert_eq!(q.push(shot(n)).unwrap(), usize::from(n));
        }
        assert!(!q.has_room());
        assert!(matches!(q.push(shot(4)), Err(CaptureError::QueueFull)));
        let got: Vec<u8> = q.take().iter().map(|s| s.bytes[0]).collect();
        assert_eq!(got, vec![1, 2, 3]);
        assert!(q.is_empty());
    }
}
