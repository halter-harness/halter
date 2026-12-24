//! Finds out how much memory this machine has for models, and what they would run on.

use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::model_fit::{Machine, ModelChip};

/// Where the program of NVIDIA's driver is. The folders in `PATH` aren't searched, since a command
/// that the model ran could have put another program there.
const NVIDIA_PROGRAMS: [&str; 2] = [
    "/usr/bin/nvidia-smi",
    "/run/current-system/sw/bin/nvidia-smi",
];

/// How long a program that knows the hardware may take. The one of NVIDIA wakes the card first.
const WAIT: Duration = Duration::from_secs(5);

/// The least memory of a graphics card worth its name, in bytes. A chip in the processor that takes
/// a piece of the machine's memory has less, and speeds nothing up.
const SMALLEST_CARD: u64 = 4_000_000_000;

/// The memory of this machine could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Halter can't tell how much memory this machine has")]
pub struct UnknownMemory;

impl Machine {
    /// This machine, or none when Halter runs no models on one like it: on an Intel Mac or on Linux
    /// for ARM. The programs `sysctl` on a Mac and `nvidia-smi` on Linux are asked. A card whose
    /// memory can't be read counts as none.
    ///
    /// Dropping the future ends them.
    pub async fn this_one() -> Result<Option<Machine>, UnknownMemory> {
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            let said = said_by("/usr/sbin/sysctl", &["-n", "hw.memsize"]).await;
            let bytes = said.and_then(|said| said.trim().parse().ok());
            return Ok(Some(Machine {
                memory_bytes: bytes.ok_or(UnknownMemory)?,
                chip: ModelChip::SharedMemory,
            }));
        }
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            let asked = ["--query-gpu=memory.total", "--format=csv,noheader,nounits"];
            let program = NVIDIA_PROGRAMS.iter().find(|it| Path::new(it).exists());
            let nvidia = match program {
                Some(program) => said_by(program, &asked).await.unwrap_or_default(),
                None => String::new(),
            };
            let memory = fs::read_to_string("/proc/meminfo").map_err(|_| UnknownMemory)?;
            let cards = nvidia_cards(&nvidia).chain(amd_cards(Path::new("/sys/class/drm")));
            return Ok(Some(Machine {
                memory_bytes: memory_in(&memory).ok_or(UnknownMemory)?,
                chip: chip_of(cards),
            }));
        }
        Ok(None)
    }
}

/// What `program` prints, or none when it isn't there, fails or takes too long.
async fn said_by(program: &str, arguments: &[&str]) -> Option<String> {
    let mut asked = Command::new(program);
    asked
        .args(arguments)
        .env_clear()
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

/// What models run on in a machine with `cards`. llama.cpp spreads a model over all of them.
fn chip_of(cards: impl Iterator<Item = u64>) -> ModelChip {
    let real = cards.filter(|bytes| *bytes >= SMALLEST_CARD);
    match real.fold(0, u64::saturating_add) {
        0 => ModelChip::Processor,
        bytes => ModelChip::Card(bytes),
    }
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
    fn all_cards_count_and_a_chip_in_the_processor_does_not() {
        let cards = nvidia_cards("8192\n24564\n[N/A]\n");
        assert_eq!(
            chip_of(cards),
            ModelChip::Card((8_192 + 24_564) * 1024 * 1024)
        );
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
    async fn this_machine_has_memory_where_halter_runs_models() {
        let runs_models = cfg!(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_arch = "x86_64"),
        ));
        let machine = Machine::this_one().await.unwrap();
        assert_eq!(
            machine.is_some_and(|it| it.memory_bytes > 1 << 30),
            runs_models
        );
    }

    #[tokio::test]
    async fn a_program_that_is_missing_or_fails_says_nothing() {
        assert_eq!(said_by("/bin/echo", &["64"]).await.as_deref(), Some("64\n"));
        let variables = said_by("/usr/bin/env", &[]).await;
        assert_eq!(variables.as_deref(), Some(""));
        assert_eq!(said_by("/bin/sh", &["-c", "echo 64; exit 1"]).await, None);
        assert_eq!(said_by("/made/up/program", &[]).await, None);
    }
}
