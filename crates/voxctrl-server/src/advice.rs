//! Whether the machine can carry the number of model copies it is asked to:
//! warnings for the log, for `/admin/v1/capacity` and, through it, for the
//! pages that change `transcription_workers`.
//!
//! Two things go wrong when the number is too high, and neither shows up as
//! an error until it is too late:
//!
//! - On a CPU, copies beyond the cores add no speed. Each copy already gets
//!   `cores / copies` threads (at least one), so 50 copies on 8 cores are 50
//!   threads taking turns, and every request is slower for it.
//! - Each copy takes the model's memory again. When the machine runs out,
//!   Linux first swaps (everything stalls) and then kills a process: the
//!   server, or whatever else the host runs.
//!
//! What a copy costs is measured, not looked up: the private memory of the
//! server and its helper programs divided by the copies loaded. Private,
//! because weights that are memory-mapped from the model file (Cohere on a
//! CPU) are held once however many copies map them: there an idle copy
//! costs tens of megabytes, not the model's size. The figure is too low
//! when part of the memory is already in swap, and a copy needs more while
//! it transcribes (Cohere Nano: about 30 MB idle, up to 260 MB on a 30 s
//! clip), which is why only four fifths of free memory is offered and low
//! free memory is warned about on its own.

use serde::Serialize;

/// Free memory below this share of the machine's is "almost out".
const LOW_MEMORY_SHARE: f64 = 0.10;
/// Memory more copies may take: the rest is left for requests in flight
/// (a model needs working memory for each) and the system.
const USABLE_SHARE_OF_FREE: f64 = 0.80;

/// What is known about the machine and the model on it. `None` where it
/// could not be measured (off Linux).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Machine {
    /// The speech model runs on the CPU, so copies compete for cores.
    pub on_cpu: bool,
    pub physical_cores: usize,
    pub mem_total_bytes: Option<u64>,
    /// Total less what `/proc/meminfo` calls available.
    pub mem_used_bytes: Option<u64>,
    /// Private resident memory of the server and its helpers (not mapped
    /// files: see the module notes).
    pub family_rss_bytes: Option<u64>,
    /// Copies of the speech model loaded now.
    pub workers: usize,
}

/// The part of `/admin/v1/capacity` a settings page needs to warn before a
/// number is saved.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Advice {
    pub on_cpu: bool,
    pub physical_cores: usize,
    pub mem_total_bytes: Option<u64>,
    pub mem_available_bytes: Option<u64>,
    /// About what one more idle copy takes, from the copies loaded now;
    /// more while it transcribes.
    pub per_worker_bytes: Option<u64>,
    /// The most copies this machine should run, where that can be told: the
    /// cores on a CPU, and what fits in free memory. `None` when neither
    /// limits it (a GPU with memory to spare) or nothing could be measured.
    pub recommended_max_workers: Option<usize>,
    /// What is wrong with the number running now, in plain sentences.
    pub warnings: Vec<String>,
}

impl Machine {
    /// Measure the machine now.
    pub fn measure(on_cpu: bool, workers: usize) -> Self {
        let (mem_used_bytes, mem_total_bytes) = crate::system::read_meminfo().unzip();
        Self {
            on_cpu,
            physical_cores: voxctrl_inference::physical_cores(),
            mem_total_bytes,
            mem_used_bytes,
            family_rss_bytes: crate::system::read_family_private_bytes(),
            workers,
        }
    }

    fn mem_available(&self) -> Option<u64> {
        Some(self.mem_total_bytes?.saturating_sub(self.mem_used_bytes?))
    }

    /// The server's memory per loaded copy. The server itself is small next
    /// to a model, so it is not taken out first.
    fn per_worker(&self) -> Option<u64> {
        let rss = self.family_rss_bytes?;
        (self.workers > 0 && rss > 0).then(|| rss / self.workers as u64)
    }

    /// The most copies that fit in memory: the ones loaded, and as many more
    /// as the usable part of free memory holds.
    fn fits_in_memory(&self) -> Option<usize> {
        let per = self.per_worker()?.max(1);
        let usable = (self.mem_available()? as f64 * USABLE_SHARE_OF_FREE) as u64;
        Some(self.workers + (usable / per) as usize)
    }

    fn recommended_max(&self) -> Option<usize> {
        let by_cores = self.on_cpu.then_some(self.physical_cores.max(1));
        let by_memory = self.fits_in_memory();
        let max = match (by_cores, by_memory) {
            (Some(c), Some(m)) => c.min(m),
            (Some(c), None) => c,
            // Off a CPU, host memory rarely limits the copies (the GPU's
            // does), so only say so when it is nearly gone.
            (None, Some(m)) if self.low_on_memory() => m,
            _ => return None,
        };
        Some(max.clamp(1, crate::config::MAX_WORKERS))
    }

    fn low_on_memory(&self) -> bool {
        match (self.mem_available(), self.mem_total_bytes) {
            (Some(free), Some(total)) => (free as f64) < total as f64 * LOW_MEMORY_SHARE,
            _ => false,
        }
    }

    /// What is wrong with running `workers` copies on this machine. Empty
    /// when nothing is. `workers` may be the number running or one being
    /// considered.
    pub fn warnings_for(&self, workers: usize) -> Vec<String> {
        let mut out = Vec::new();
        let cores = self.physical_cores.max(1);
        if self.on_cpu && workers > cores {
            out.push(format!(
                "{workers} copies of the speech model share {cores} CPU core(s). Copies beyond the cores add no \
                 speed, only memory and slower requests: set transcription workers to {cores} or fewer."
            ));
        }
        if workers > self.workers {
            if let (Some(per), Some(free)) = (self.per_worker(), self.mem_available()) {
                let need = per.saturating_mul((workers - self.workers) as u64);
                if need as f64 > free as f64 * USABLE_SHARE_OF_FREE {
                    out.push(format!(
                        "{} more copies need about {} of memory and {} is free. When memory runs out the system \
                         stalls and then kills the server.",
                        workers - self.workers,
                        gib(need),
                        gib(free)
                    ));
                }
            }
        } else if self.low_on_memory() {
            if let (Some(free), Some(total)) = (self.mem_available(), self.mem_total_bytes) {
                out.push(format!(
                    "The machine is almost out of memory: {} of {} is free with {} copies of the speech model \
                     loaded. Under load the system may stall and kill the server: lower transcription workers or \
                     free memory.",
                    gib(free),
                    gib(total),
                    self.workers
                ));
            }
        }
        out
    }

    pub fn advice(&self) -> Advice {
        Advice {
            on_cpu: self.on_cpu,
            physical_cores: self.physical_cores,
            mem_total_bytes: self.mem_total_bytes,
            mem_available_bytes: self.mem_available(),
            per_worker_bytes: self.per_worker(),
            recommended_max_workers: self.recommended_max(),
            warnings: self.warnings_for(self.workers),
        }
    }
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    /// The machine of the first real load test: 8 cores, 32 GB, 50 copies of
    /// a 0.5 GB model, 1 GB free.
    fn overloaded() -> Machine {
        Machine {
            on_cpu: true,
            physical_cores: 8,
            mem_total_bytes: Some(32 * GB),
            mem_used_bytes: Some(31 * GB),
            family_rss_bytes: Some(25 * GB),
            workers: 50,
        }
    }

    #[test]
    fn warns_about_more_copies_than_cores_and_about_full_memory() {
        let advice = overloaded().advice();
        assert_eq!(advice.warnings.len(), 2, "{:?}", advice.warnings);
        assert!(advice.warnings[0].contains("50 copies") && advice.warnings[0].contains("8 CPU core"));
        assert!(advice.warnings[1].contains("almost out of memory"));
        assert_eq!(advice.recommended_max_workers, Some(8));
        assert_eq!(advice.per_worker_bytes, Some(GB / 2));
    }

    #[test]
    fn a_number_that_fits_gets_no_warning() {
        let m = Machine { mem_used_bytes: Some(6 * GB), family_rss_bytes: Some(4 * GB), workers: 8, ..overloaded() };
        assert!(m.advice().warnings.is_empty());
        assert_eq!(m.advice().recommended_max_workers, Some(8));
        assert!(m.warnings_for(4).is_empty());
    }

    #[test]
    fn warns_before_loading_copies_that_will_not_fit() {
        // 4 copies of 2 GB loaded, 6 GB free: two more fit, six do not.
        let m = Machine {
            on_cpu: false,
            physical_cores: 8,
            mem_total_bytes: Some(16 * GB),
            mem_used_bytes: Some(10 * GB),
            family_rss_bytes: Some(8 * GB),
            workers: 4,
        };
        assert!(m.warnings_for(6).is_empty());
        let w = m.warnings_for(10);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("6 more copies need about 12.0 GB") && w[0].contains("6.0 GB is free"), "{w:?}");
        // On a GPU the cores do not limit the copies, and memory is not low.
        assert_eq!(m.advice().recommended_max_workers, None);
    }

    #[test]
    fn memory_limits_the_copies_below_the_cores_on_a_small_machine() {
        // 2 copies of 1.5 GB on 4 GB with 0.3 GB free: no room for a third.
        let m = Machine {
            on_cpu: true,
            physical_cores: 8,
            mem_total_bytes: Some(4 * GB),
            mem_used_bytes: Some(4 * GB - 3 * GB / 10),
            family_rss_bytes: Some(3 * GB),
            workers: 2,
        };
        assert_eq!(m.advice().recommended_max_workers, Some(2));
        assert!(m.warnings_for(3).iter().any(|w| w.contains("1 more copies need")));
    }

    #[test]
    fn says_nothing_about_memory_it_could_not_measure() {
        let m = Machine { on_cpu: true, physical_cores: 4, workers: 4, ..Default::default() };
        let advice = m.advice();
        assert!(advice.warnings.is_empty());
        assert_eq!(advice.recommended_max_workers, Some(4));
        assert_eq!(advice.mem_available_bytes, None);
        assert_eq!(m.warnings_for(9).len(), 1);
    }
}
