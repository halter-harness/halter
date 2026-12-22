//! Whether the user switched checkpoints of the workspace off, with a flag or in their policy.

use halter_core::checkpoints::{Checkpoints, CheckpointsOff};
use halter_core::policy::Policy;

/// What the record says about checkpoints when the user switched them off: with `flag`, which is
/// `--no-checkpoints`, or in their policy. None when they did neither.
pub(crate) fn switched_off(flag: bool, policy: &Policy) -> Option<Checkpoints> {
    let reason = if flag {
        CheckpointsOff::Flag
    } else if !policy.checkpoints.enabled {
        CheckpointsOff::Policy
    } else {
        return None;
    };
    Some(Checkpoints::Off { reason })
}
