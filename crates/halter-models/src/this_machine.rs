//! Finds out how much memory this machine has for models, and what they would run on.

use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::model_fit::{Machine, ModelChip};

/// How long a program that knows the hardware may take. The one of NVIDIA wakes the card first.
const WAIT: Duration = Duration::from_secs(5);

/// The least memory of a graphics card worth its name, in bytes. A chip in the processor that takes
/// a piece of the machine's memory has less, and speeds nothing up.
const SMALLEST_CARD: u64 = 4_000_000_000;

impl Machine {
    /// This machine, or none when Halter runs no models on one like it: on an Intel Mac or on Linux
    /// for ARM. The programs `sysctl` on a Mac and `nvidia-smi` on Linux are asked.
    ///
    /// Dropping the future ends them.
    pub async fn this_one() -> Option<Machine> {
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            let bytes = said_by("/usr/sbin/sysctl", &["-n", "hw.memsize"]).await?;
            return Some(Machine {
                memory_bytes: bytes.trim().parse().ok()?,
                chip: ModelChip::SharedMemory,
            });
        }
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            let asked = ["--query-gpu=memory.total", "--format=csv,noheader,nounits"];
            let nvidia = said_by("nvidia-smi", &asked).await.unwrap_or_default();
            let memory = fs::read_to_string("/proc/meminfo").ok()?;
            let cards = nvidia_cards(&nvidia).chain(amd_cards(Path::new("/sys/class/drm")));
            return Some(Machine {
                memory_bytes: memory_in(&memory)?,
                chip: chip_of(cards),
            });
        }
        None
    }
}

/// What `program` prints, or none when it isn't there, fails or takes too long.
async fn said_by(program: &str, arguments: &[&str]) -> Option<String> {
    let mut asked = Command::new(program);
    asked
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let said = tokio::time::timeout(WAIT, asked.output())
        .await
        .ok()?
        .ok()?;
    said.status
        .success()
        .then(|| String::from_utf8(said.stdout).ok())?
}

/// The memory in the text of `/proc/meminfo`, in bytes.
fn memory_in(text: &str) -> Option<u64> {
    let total = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kibibytes: u64 = total.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kibibytes.checked_mul(1024)
}

/// The memory of each card in what `nvidia-smi` said, in bytes. It gives mebibytes.
fn nvidia_cards(said: &str) -> impl Iterator<Item = u64> {
    let numbers = said
        .lines()
        .filter_map(|line| line.trim().parse::<u64>().ok());
    numbers.filter_map(|mebibytes| mebibytes.checked_mul(1024 * 1024))
}

/// The memory of each AMD card in the folder `cards` of Linux, in bytes.
fn amd_cards(cards: &Path) -> impl Iterator<Item = u64> {
    // A folder that isn't there has no cards.
    let cards = fs::read_dir(cards).into_iter().flatten().flatten();
    cards.filter_map(|card| {
        let told = card.path().join("device/mem_info_vram_total");
        fs::read_to_string(told).ok()?.trim().parse().ok()
    })
}

/// What models run on in a machine with `cards`. llama.cpp gets the largest one.
fn chip_of(cards: impl Iterator<Item = u64>) -> ModelChip {
    let largest = cards.filter(|bytes| *bytes >= SMALLEST_CARD).max();
    largest.map_or(ModelChip::Processor, ModelChip::Card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_of_a_linux_machine_is_read_in_bytes() {
        let text = "MemFree:          100 kB\nMemTotal:       65536000 kB\nBuffers: 5 kB\n";
        assert_eq!(memory_in(text), Some(67_108_864_000));
        assert_eq!(memory_in("MemFree: 100 kB\n"), None);
        assert_eq!(memory_in("MemTotal: many\n"), None);
    }

    #[test]
    fn the_largest_card_counts_and_a_chip_in_the_processor_does_not() {
        let cards = nvidia_cards("8192\n24564\n[N/A]\n");
        assert_eq!(chip_of(cards), ModelChip::Card(24_564 * 1024 * 1024));
        assert_eq!(chip_of([536_870_912].into_iter()), ModelChip::Processor);
        assert_eq!(
            chip_of([SMALLEST_CARD].into_iter()),
            ModelChip::Card(SMALLEST_CARD)
        );
        assert_eq!(chip_of(nvidia_cards("")), ModelChip::Processor);
    }

    #[test]
    fn the_memory_of_amd_cards_is_read_from_their_folders() {
        let folder = std::env::temp_dir().join(format!("halter-cards-{}", std::process::id()));
        for (card, bytes) in [("card0", Some("17163091968\n")), ("card0-DP-1", None)] {
            let device = folder.join(card).join("device");
            fs::create_dir_all(&device).unwrap();
            if let Some(bytes) = bytes {
                fs::write(device.join("mem_info_vram_total"), bytes).unwrap();
            }
        }
        let found: Vec<u64> = amd_cards(&folder).collect();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(found, [17_163_091_968]);
        assert_eq!(amd_cards(&folder).count(), 0);
    }

    #[tokio::test]
    async fn a_program_that_is_missing_or_fails_says_nothing() {
        assert_eq!(said_by("/bin/echo", &["64"]).await.as_deref(), Some("64\n"));
        assert_eq!(said_by("/bin/sh", &["-c", "echo 64; exit 1"]).await, None);
        assert_eq!(said_by("/made/up/program", &[]).await, None);
    }
}
