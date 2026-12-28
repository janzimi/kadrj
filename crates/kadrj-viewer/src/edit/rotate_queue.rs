//! Non-blocking debounced quarter-turn rotation state machine (`Idle -> Pending -> Saving`).

use std::time::{Duration, Instant};

use super::EditOp;

/// Debounce window before coalesced `±90°`/`180°` clicks flush to disk.
pub const ROTATE_DEBOUNCE: Duration = Duration::from_millis(500);

/// Converts a quarter-turn [`EditOp`] into clockwise 90-degree steps (`1..=3`).
#[must_use]
pub const fn quarter_turns_from_op(op: EditOp) -> Option<u8> {
    match op {
        EditOp::RotateCw => Some(1),
        EditOp::Rotate180 => Some(2),
        EditOp::RotateCcw => Some(3),
        EditOp::FlipHorizontal
        | EditOp::FlipVertical
        | EditOp::Crop(_)
        | EditOp::Horizon { .. }
        | EditOp::Resize { .. } => None,
    }
}

/// Converts clockwise 90-degree steps (`0..4`) back into a single [`EditOp`].
#[must_use]
pub const fn edit_op_from_quarter_turns(turns: u8) -> Option<EditOp> {
    match turns % 4 {
        1 => Some(EditOp::RotateCw),
        2 => Some(EditOp::Rotate180),
        3 => Some(EditOp::RotateCcw),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotatePhase {
    Idle,
    Pending { deadline: Instant },
    Saving { save_id: u64, target_turns: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RotateSaveJob {
    pub save_id: u64,
    /// Target orientation in clockwise quarter turns (`0..4`) relative to batch start.
    pub target_turns: u8,
    /// Incremental clockwise quarter turns (`1..=3`) relative to what is currently persisted on disk.
    pub delta_turns: u8,
    /// `true` only for the first disk write of a coalesced batch (at most one Trash backup and one `DiskReplaceUndo`).
    pub backup_and_undo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotateCompleteOutcome {
    /// Stale `save_id` that no longer matches the active save.
    Ignored,
    /// Additional clicks arrived while saving; start this follow-up save immediately.
    StartNext(RotateSaveJob),
    /// Coalesced rotation batch fully settled on disk; queue returned to `Idle`.
    Settled {
        /// Net clockwise quarter turns (`0..4`) relative to the batch start.
        net_turns: u8,
        /// `true` if at least one disk write completed in this batch.
        persisted: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RotateFailOutcome {
    /// Quarter turns (`0..4`) already written by an earlier save in this batch.
    pub persisted_turns: u8,
    /// Remaining visible quarter turns (`0..4`) that were not written to disk.
    pub unsaved_turns: u8,
}

#[derive(Debug, Clone)]
pub struct RotateQueue {
    phase: RotatePhase,
    disk_turns: u8,
    displayed_turns: u8,
    batch_persisted: bool,
    next_save_id: u64,
}

impl Default for RotateQueue {
    fn default() -> Self {
        Self {
            phase: RotatePhase::Idle,
            disk_turns: 0,
            displayed_turns: 0,
            batch_persisted: false,
            next_save_id: 0,
        }
    }
}

impl RotateQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn phase(&self) -> RotatePhase {
        self.phase
    }

    #[must_use]
    pub const fn is_idle(&self) -> bool {
        matches!(self.phase, RotatePhase::Idle)
    }

    #[must_use]
    pub const fn is_pending(&self) -> bool {
        matches!(self.phase, RotatePhase::Pending { .. })
    }

    #[must_use]
    pub const fn is_saving(&self) -> bool {
        matches!(self.phase, RotatePhase::Saving { .. })
    }

    #[must_use]
    pub const fn displayed_turns(&self) -> u8 {
        self.displayed_turns
    }

    #[must_use]
    pub const fn pending_deadline(&self) -> Option<Instant> {
        match self.phase {
            RotatePhase::Pending { deadline } => Some(deadline),
            RotatePhase::Idle | RotatePhase::Saving { .. } => None,
        }
    }

    /// Records a rotation click (`delta_turns` clockwise 90-degree steps) and returns the
    /// updated displayed orientation (`0..4`).
    pub fn enqueue(&mut self, delta_turns: u8, now: Instant) -> u8 {
        let step = delta_turns % 4;
        if step == 0 {
            return self.displayed_turns;
        }
        self.displayed_turns = (self.displayed_turns + step) % 4;
        match self.phase {
            RotatePhase::Idle | RotatePhase::Pending { .. } => {
                if self.displayed_turns == self.disk_turns {
                    self.phase = RotatePhase::Idle;
                } else {
                    self.phase = RotatePhase::Pending {
                        deadline: now + ROTATE_DEBOUNCE,
                    };
                }
            }
            RotatePhase::Saving { .. } => {}
        }
        self.displayed_turns
    }

    /// Starts saving if the debounce deadline has elapsed.
    pub fn poll_due(&mut self, now: Instant) -> Option<RotateSaveJob> {
        if let RotatePhase::Pending { deadline } = self.phase
            && now >= deadline
        {
            return self.start_save_if_needed();
        }
        None
    }

    /// Immediately promotes a `Pending` batch into `Saving` (used by flush triggers).
    pub fn flush_now(&mut self) -> Option<RotateSaveJob> {
        if matches!(self.phase, RotatePhase::Pending { .. }) {
            return self.start_save_if_needed();
        }
        None
    }

    /// Cancels a `Pending` batch before it hits disk (e.g. `Ctrl+Z` during debounce).
    pub fn cancel_pending(&mut self) -> bool {
        if matches!(self.phase, RotatePhase::Pending { .. }) {
            self.reset_batch();
            return true;
        }
        false
    }

    /// Processes successful completion of an in-flight save.
    pub fn on_save_succeeded(&mut self, save_id: u64) -> RotateCompleteOutcome {
        let RotatePhase::Saving {
            save_id: active_id,
            target_turns,
        } = self.phase
        else {
            return RotateCompleteOutcome::Ignored;
        };
        if active_id != save_id {
            return RotateCompleteOutcome::Ignored;
        }
        self.disk_turns = target_turns;
        self.batch_persisted = true;
        if let Some(next_job) = self.start_save_if_needed() {
            return RotateCompleteOutcome::StartNext(next_job);
        }
        let net_turns = self.disk_turns;
        let persisted = self.batch_persisted;
        self.reset_batch();
        RotateCompleteOutcome::Settled {
            net_turns,
            persisted,
        }
    }

    /// Processes a failed or cancelled in-flight save and resets the queue to `Idle`.
    pub fn on_save_failed(&mut self, save_id: u64) -> Option<RotateFailOutcome> {
        let RotatePhase::Saving {
            save_id: active_id, ..
        } = self.phase
        else {
            return None;
        };
        if active_id != save_id {
            return None;
        }
        let persisted_turns = if self.batch_persisted {
            self.disk_turns
        } else {
            0
        };
        let unsaved_turns = (self.displayed_turns + 4 - self.disk_turns) % 4;
        self.reset_batch();
        Some(RotateFailOutcome {
            persisted_turns,
            unsaved_turns,
        })
    }

    /// Resets active state when switching files while keeping `save_id` monotonic.
    pub fn reset(&mut self) {
        self.reset_batch();
    }

    fn start_save_if_needed(&mut self) -> Option<RotateSaveJob> {
        if self.displayed_turns == self.disk_turns {
            self.phase = RotatePhase::Idle;
            return None;
        }
        self.next_save_id = self.next_save_id.saturating_add(1).max(1);
        let save_id = self.next_save_id;
        let target_turns = self.displayed_turns;
        let delta_turns = (target_turns + 4 - self.disk_turns) % 4;
        let backup_and_undo = !self.batch_persisted;
        self.phase = RotatePhase::Saving {
            save_id,
            target_turns,
        };
        Some(RotateSaveJob {
            save_id,
            target_turns,
            delta_turns,
            backup_and_undo,
        })
    }

    fn reset_batch(&mut self) {
        self.phase = RotatePhase::Idle;
        self.disk_turns = 0;
        self.displayed_turns = 0;
        self.batch_persisted = false;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        ROTATE_DEBOUNCE, RotateCompleteOutcome, RotateFailOutcome, RotatePhase, RotateQueue,
        edit_op_from_quarter_turns, quarter_turns_from_op,
    };
    use crate::edit::EditOp;

    #[test]
    fn net_zero_rotations_return_to_idle_with_zero_writes() {
        let mut queue = RotateQueue::new();
        let t0 = Instant::now();

        assert_eq!(queue.enqueue(1, t0), 1);
        assert!(queue.is_pending());
        assert_eq!(queue.enqueue(3, t0 + Duration::from_millis(100)), 0);
        assert!(queue.is_idle());
        assert_eq!(queue.poll_due(t0 + Duration::from_secs(2)), None);

        for step in 1..=3 {
            assert_eq!(
                queue.enqueue(1, t0 + Duration::from_millis(50 * step)),
                step as u8
            );
            assert!(queue.is_pending());
        }
        assert_eq!(queue.enqueue(1, t0 + Duration::from_millis(200)), 0);
        assert!(queue.is_idle());
        assert_eq!(queue.flush_now(), None);
    }

    #[test]
    fn coalesces_clicks_during_saving_with_single_backup_and_undo() {
        let mut queue = RotateQueue::new();
        let t0 = Instant::now();

        assert_eq!(queue.enqueue(1, t0), 1);
        assert_eq!(queue.poll_due(t0 + Duration::from_millis(499)), None);
        let job1 = queue.poll_due(t0 + ROTATE_DEBOUNCE).unwrap();
        assert_eq!(job1.target_turns, 1);
        assert_eq!(job1.delta_turns, 1);
        assert!(job1.backup_and_undo);
        assert!(queue.is_saving());

        // Two clicks while save 1 is in flight are never swallowed.
        assert_eq!(queue.enqueue(1, t0 + Duration::from_millis(520)), 2);
        assert_eq!(queue.enqueue(1, t0 + Duration::from_millis(540)), 3);
        assert!(queue.is_saving());

        let next = queue.on_save_succeeded(job1.save_id);
        let RotateCompleteOutcome::StartNext(job2) = next else {
            panic!("expected follow-up save job");
        };
        assert_eq!(job2.target_turns, 3);
        assert_eq!(job2.delta_turns, 2);
        assert!(!job2.backup_and_undo);
        assert_ne!(job1.save_id, job2.save_id);

        let settled = queue.on_save_succeeded(job2.save_id);
        assert_eq!(
            settled,
            RotateCompleteOutcome::Settled {
                net_turns: 3,
                persisted: true,
            }
        );
        assert!(queue.is_idle());
        assert_eq!(queue.displayed_turns(), 0);
    }

    #[test]
    fn clicks_cancelling_during_saving_avoid_extra_write_when_matching_target() {
        let mut queue = RotateQueue::new();
        let t0 = Instant::now();
        queue.enqueue(1, t0);
        let job1 = queue.flush_now().unwrap();
        queue.enqueue(1, t0);
        queue.enqueue(3, t0);
        assert_eq!(queue.displayed_turns(), 1);
        assert_eq!(
            queue.on_save_succeeded(job1.save_id),
            RotateCompleteOutcome::Settled {
                net_turns: 1,
                persisted: true,
            }
        );
    }

    #[test]
    fn failure_after_first_or_second_save_reports_exact_persisted_and_unsaved_turns() {
        let mut queue = RotateQueue::new();
        let t0 = Instant::now();

        queue.enqueue(1, t0);
        let job1 = queue.flush_now().unwrap();
        queue.enqueue(1, t0);
        assert_eq!(
            queue.on_save_failed(job1.save_id),
            Some(RotateFailOutcome {
                persisted_turns: 0,
                unsaved_turns: 2,
            })
        );
        assert!(queue.is_idle());

        queue.enqueue(1, t0);
        let job_a = queue.flush_now().unwrap();
        queue.enqueue(3, t0);
        let RotateCompleteOutcome::StartNext(job_b) = queue.on_save_succeeded(job_a.save_id) else {
            panic!("expected second save returning to 0");
        };
        assert_eq!(job_b.target_turns, 0);
        assert_eq!(job_b.delta_turns, 3);
        assert!(!job_b.backup_and_undo);
        assert_eq!(
            queue.on_save_failed(job_b.save_id),
            Some(RotateFailOutcome {
                persisted_turns: 1,
                unsaved_turns: 3,
            })
        );
        assert!(queue.is_idle());
    }

    #[test]
    fn cancel_pending_and_stale_save_ids_behave_safely() {
        let mut queue = RotateQueue::new();
        let t0 = Instant::now();
        queue.enqueue(2, t0);
        assert!(matches!(queue.phase(), RotatePhase::Pending { .. }));
        assert!(queue.cancel_pending());
        assert!(queue.is_idle());
        assert!(!queue.cancel_pending());

        queue.enqueue(1, t0);
        let job = queue.flush_now().unwrap();
        queue.reset();
        assert_eq!(
            queue.on_save_succeeded(job.save_id),
            RotateCompleteOutcome::Ignored
        );
        assert_eq!(queue.on_save_failed(job.save_id), None);
        assert_eq!(quarter_turns_from_op(EditOp::RotateCw), Some(1));
        assert_eq!(quarter_turns_from_op(EditOp::Rotate180), Some(2));
        assert_eq!(quarter_turns_from_op(EditOp::RotateCcw), Some(3));
        assert_eq!(quarter_turns_from_op(EditOp::FlipHorizontal), None);
        assert_eq!(edit_op_from_quarter_turns(0), None);
        assert_eq!(edit_op_from_quarter_turns(1), Some(EditOp::RotateCw));
        assert_eq!(edit_op_from_quarter_turns(2), Some(EditOp::Rotate180));
        assert_eq!(edit_op_from_quarter_turns(3), Some(EditOp::RotateCcw));
    }
}
