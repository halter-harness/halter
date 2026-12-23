//! The seccomp filter that keeps the process it holds from starting another.
//!
//! A limit on the number of processes does the same for most users, and the reader sets one too.
//! Linux does not hold root to that limit, not even in a user namespace of its own.

/// The numbers of the calls that start a process or a thread: `clone`, `clone3`, `fork` and
/// `vfork`. The last two exist only on x86-64.
#[cfg(target_arch = "x86_64")]
const STARTING_CALLS: [u32; 4] = [56, 435, 57, 58];
#[cfg(target_arch = "aarch64")]
const STARTING_CALLS: [u32; 2] = [220, 435];
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const STARTING_CALLS: [u32; 0] = [];

/// What the kernel calls the processor that this binary is built for.
#[cfg(target_arch = "x86_64")]
const PROCESSOR: u32 = 0xC000_003E;
#[cfg(target_arch = "aarch64")]
const PROCESSOR: u32 = 0xC000_00B7;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const PROCESSOR: u32 = 0;

/// The first number of x86-64's second set of calls, which numbers `clone` differently. No call
/// of the first set, or of another processor, is this high.
const SECOND_SET: u32 = 0x4000_0000;

/// Where the kernel puts the call's number, and the processor whose numbers it uses.
const CALL_NUMBER: u32 = 0;
const CALL_PROCESSOR: u32 = 4;

/// The instructions used: load a 32-bit word, skip ahead when it equals or is at least a number,
/// and end with an answer.
const LOAD: u16 = 0x20;
const SKIP_IF_EQUAL: u16 = 0x15;
const SKIP_IF_AT_LEAST: u16 = 0x35;
const ANSWER: u16 = 0x06;

/// The two answers: let the call through, or make it fail with EPERM.
const ALLOW: u32 = 0x7FFF_0000;
const REFUSE: u32 = 0x0005_0000 | 1;

/// The filter as bubblewrap takes it: eight bytes an instruction, in the machine's byte order.
/// None on a processor whose call numbers are not listed here.
pub(crate) fn process_filter() -> Option<Vec<u8>> {
    if STARTING_CALLS.is_empty() {
        return None;
    }
    let refused = u8::try_from(STARTING_CALLS.len()).ok()?;
    // How many instructions follow each check before the one that refuses.
    let mut left = refused + 1;
    let mut filter = Vec::new();
    let mut add = |code: u16, if_true: u8, number: u32| {
        filter.extend(code.to_ne_bytes());
        filter.extend([if_true, 0]);
        filter.extend(number.to_ne_bytes());
    };
    add(LOAD, 0, CALL_PROCESSOR);
    add(SKIP_IF_EQUAL, 1, PROCESSOR);
    add(ANSWER, 0, REFUSE);
    add(LOAD, 0, CALL_NUMBER);
    for call in STARTING_CALLS {
        add(SKIP_IF_EQUAL, left, call);
        left -= 1;
    }
    add(SKIP_IF_AT_LEAST, left, SECOND_SET);
    add(ANSWER, 0, ALLOW);
    add(ANSWER, 0, REFUSE);
    Some(filter)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the filter answers to call `number` of `processor`.
    fn answer(filter: &[u8], processor: u32, number: u32) -> u32 {
        let instructions: Vec<&[u8]> = filter.chunks(8).collect();
        let mut loaded = 0;
        let mut at = 0;
        loop {
            let instruction = instructions[at];
            let code = u16::from_ne_bytes([instruction[0], instruction[1]]);
            let value = u32::from_ne_bytes(instruction[4..].try_into().unwrap());
            let skips = match code {
                LOAD => {
                    loaded = if value == CALL_NUMBER {
                        number
                    } else {
                        processor
                    };
                    false
                }
                SKIP_IF_EQUAL => loaded == value,
                SKIP_IF_AT_LEAST => loaded >= value,
                ANSWER => return value,
                other => panic!("the filter holds no instruction {other}"),
            };
            at += 1 + if skips {
                usize::from(instruction[2])
            } else {
                0
            };
        }
    }

    #[test]
    fn only_calls_that_start_a_process_and_calls_of_another_set_are_refused() {
        let Some(filter) = process_filter() else {
            return;
        };
        for call in STARTING_CALLS {
            assert_eq!(answer(&filter, PROCESSOR, call), REFUSE, "{call}");
            assert_eq!(answer(&filter, PROCESSOR, call + 1000), ALLOW, "{call}");
        }
        for call in [0, 1, 59, 221, 434, SECOND_SET - 1] {
            assert_eq!(answer(&filter, PROCESSOR, call), ALLOW, "{call}");
        }
        for call in [SECOND_SET, SECOND_SET + 56] {
            assert_eq!(answer(&filter, PROCESSOR, call), REFUSE, "{call}");
        }
        assert_eq!(answer(&filter, PROCESSOR ^ 1, 0), REFUSE);
    }
}
