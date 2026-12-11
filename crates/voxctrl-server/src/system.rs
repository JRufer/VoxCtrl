//! Live load on the machine the server runs on: CPU, memory, GPU and the
//! model queues, sampled once a second, with the last few minutes kept so a
//! page can draw them. Served at `GET /admin/v1/system` (JSON) and drawn by
//! the live page at `GET /status`; the latest values also go into `/metrics`.
//!
//! Where the numbers come from:
//!
//! - CPU and memory: `/proc/stat`, `/proc/meminfo` and `/proc/<pid>/*`. Inside
//!   Docker these are the host's, which is what someone watching the server
//!   wants. Off Linux they are absent (`null`).
//! - The server's own share counts the helper programs it started as well
//!   (the Cohere Transcribe and LLM sidecars, one per worker): that is where
//!   those models' CPU time and memory are, and without them a server
//!   running 50 Cohere workers reads as idle and 20 MB.
//! - GPU: `nvidia-smi`, left running with `-lms` so it reports on its own
//!   instead of being started every second. Whole-GPU figures, so another
//!   program on the same card counts too. With no NVIDIA GPU (or no
//!   `nvidia-smi` in the container) the GPU list is empty and `gpu_note`
//!   says why.
//!
//! Sampling costs a few file reads a second and one idle `nvidia-smi`. It
//! starts with the server; nothing is sampled when this module is unused (the
//! tests).

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::queue::Pool;

/// How often a sample is taken.
pub const INTERVAL: Duration = Duration::from_secs(1);
/// How many samples are kept: five minutes at one a second.
pub const HISTORY: usize = 300;
/// Linux's clock tick for `/proc/self/stat`: 100 on every architecture the
/// server is built for.
const CLOCK_TICKS: f64 = 100.0;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Sample {
    /// Unix time in milliseconds.
    pub t: u64,
    /// The whole machine's CPU use since the last sample, 0 to 100.
    pub cpu_percent: Option<f32>,
    /// CPU use of this server and the helper programs it started, in percent
    /// of one core (400 = four cores busy), as `top` shows it.
    pub process_cpu_percent: Option<f32>,
    pub mem_used_bytes: Option<u64>,
    pub mem_total_bytes: Option<u64>,
    /// Resident memory of this server and the helper programs it started,
    /// with a model file that several helpers map counted once. Memory the
    /// system moved to swap is not in it.
    pub process_rss_bytes: Option<u64>,
    pub gpus: Vec<Gpu>,
    pub pools: Vec<PoolSample>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Gpu {
    pub index: u32,
    pub name: String,
    pub util_percent: Option<f32>,
    pub mem_used_bytes: Option<u64>,
    pub mem_total_bytes: Option<u64>,
    pub temperature_c: Option<f32>,
    pub power_watts: Option<f32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PoolSample {
    pub name: &'static str,
    pub workers: usize,
    /// Model instances running a request at the moment of the sample.
    pub busy: usize,
    /// Requests waiting for one at that moment.
    pub waiting: usize,
    /// Requests that got a model instance since the last sample.
    pub started: u64,
    /// Share of the workers' time spent on requests since the last sample,
    /// 0 to 100. Catches requests too short to be seen in `busy`.
    pub util_percent: f32,
}

/// What `/admin/v1/system` answers.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub interval_ms: u64,
    pub cores: usize,
    /// The server's version, and the CPU it runs on (`/proc/cpuinfo`), so a
    /// load test's report says what machine it measured.
    pub version: &'static str,
    pub cpu_model: Option<String>,
    /// Why there are no GPU figures, when there are none.
    pub gpu_note: Option<String>,
    pub latest: Option<Sample>,
    /// Oldest first, after `since` when it was given.
    pub history: Vec<Sample>,
}

/// "model name" from `/proc/cpuinfo`; `None` off Linux.
fn cpu_model() -> Option<String> {
    static MODEL: OnceLock<Option<String>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
            text.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_owned())
        })
        .clone()
}

pub struct Monitor {
    inner: Mutex<Inner>,
    gpus: Mutex<GpuState>,
}

struct Inner {
    history: VecDeque<Sample>,
    pools: Vec<(Weak<Pool>, u64, u64)>,
}

#[derive(Default)]
struct GpuState {
    latest: Vec<Gpu>,
    note: Option<String>,
    updated: Option<Instant>,
}

static MONITOR: OnceLock<Arc<Monitor>> = OnceLock::new();

/// The server's monitor, started on first use.
pub fn monitor() -> &'static Arc<Monitor> {
    MONITOR.get_or_init(|| {
        let monitor = Arc::new(Monitor {
            inner: Mutex::new(Inner { history: VecDeque::with_capacity(HISTORY), pools: Vec::new() }),
            gpus: Mutex::new(GpuState { note: Some("Waiting for nvidia-smi.".into()), ..Default::default() }),
        });
        let m = monitor.clone();
        let _ = std::thread::Builder::new().name("system-sampler".into()).spawn(move || m.sample_loop());
        let m = monitor.clone();
        let _ = std::thread::Builder::new().name("gpu-sampler".into()).spawn(move || m.gpu_loop());
        monitor
    })
}

impl Monitor {
    /// Report this pool's load with each sample.
    pub fn watch(&self, pool: &Arc<Pool>) {
        let mut inner = lock(&self.inner);
        let (started, busy_ms) = pool_totals(pool);
        inner.pools.push((Arc::downgrade(pool), started, busy_ms));
    }

    pub fn report(&self, since: Option<u64>) -> Report {
        let inner = lock(&self.inner);
        let gpu_note = lock(&self.gpus).note.clone();
        Report {
            interval_ms: INTERVAL.as_millis() as u64,
            cores: cores(),
            version: env!("CARGO_PKG_VERSION"),
            cpu_model: cpu_model(),
            gpu_note,
            latest: inner.history.back().cloned(),
            history: inner.history.iter().filter(|s| since.is_none_or(|t| s.t > t)).cloned().collect(),
        }
    }

    pub fn latest(&self) -> Option<Sample> {
        lock(&self.inner).history.back().cloned()
    }

    fn sample_loop(self: Arc<Self>) {
        let mut cpu = CpuMeter::default();
        let mut last = Instant::now();
        loop {
            let elapsed = last.elapsed().as_secs_f64().max(0.001);
            last = Instant::now();
            let family = read_family();
            let (cpu_percent, process_cpu_percent) = cpu.measure(family.as_deref());
            let (mem_used_bytes, mem_total_bytes) = read_meminfo().unzip();
            let gpus = {
                let g = lock(&self.gpus);
                // A reading more than a few seconds old means nvidia-smi
                // stopped reporting: show nothing rather than stale figures.
                if g.updated.is_some_and(|u| u.elapsed() < INTERVAL * 5) {
                    g.latest.clone()
                } else {
                    Vec::new()
                }
            };
            let mut inner = lock(&self.inner);
            inner.pools.retain(|(p, _, _)| p.strong_count() > 0);
            let pools = inner
                .pools
                .iter_mut()
                .filter_map(|(weak, last_started, last_busy_ms)| {
                    let pool = weak.upgrade()?;
                    let load = pool.load();
                    let (started, busy_ms) = pool_totals(&pool);
                    let sample = PoolSample {
                        name: pool.name(),
                        workers: load.workers,
                        busy: load.busy,
                        waiting: load.waiting,
                        started: started.saturating_sub(*last_started),
                        util_percent: (busy_ms.saturating_sub(*last_busy_ms) as f64
                            / (elapsed * 1000.0 * load.workers.max(1) as f64)
                            * 100.0)
                            .clamp(0.0, 100.0) as f32,
                    };
                    (*last_started, *last_busy_ms) = (started, busy_ms);
                    Some(sample)
                })
                .collect();
            let sample = Sample {
                t: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
                cpu_percent,
                process_cpu_percent,
                mem_used_bytes,
                mem_total_bytes,
                process_rss_bytes: family.as_deref().map(|f| family_resident_bytes(std::process::id(), f)),
                gpus,
                pools,
            };
            if inner.history.len() == HISTORY {
                inner.history.pop_front();
            }
            inner.history.push_back(sample);
            drop(inner);
            std::thread::sleep(INTERVAL);
        }
    }

    fn gpu_loop(self: Arc<Self>) {
        let mut wait = INTERVAL;
        loop {
            let note = match self.run_nvidia_smi() {
                Ok(()) => {
                    wait = INTERVAL;
                    "nvidia-smi stopped reporting.".to_string()
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    "No NVIDIA GPU visible: nvidia-smi was not found. In Docker, give the container the GPU \
                     (see docs/server.md, \"Watching the load\")."
                        .to_string()
                }
                Err(e) => format!("nvidia-smi could not be run: {e}"),
            };
            {
                let mut g = lock(&self.gpus);
                g.latest.clear();
                g.updated = None;
                g.note = Some(note);
            }
            // Try again now and then: a driver can come back after an update.
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(300));
        }
    }

    /// Runs `nvidia-smi` in its own reporting loop until it exits.
    fn run_nvidia_smi(&self) -> std::io::Result<()> {
        let mut child = Command::new("nvidia-smi")
            .args([
                "--query-gpu=index,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw",
                "--format=csv,noheader,nounits",
                &format!("-lms={}", INTERVAL.as_millis()),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().expect("piped above");
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(gpu) = parse_gpu_line(&line) {
                self.store_gpu(gpu);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        Ok(())
    }

    /// nvidia-smi prints one line per GPU each round: keep the latest of each.
    fn store_gpu(&self, gpu: Gpu) {
        let mut g = lock(&self.gpus);
        match g.latest.iter_mut().find(|known| known.index == gpu.index) {
            Some(known) => *known = gpu,
            None => {
                g.latest.push(gpu);
                g.latest.sort_by_key(|known| known.index);
            }
        }
        g.note = None;
        g.updated = Some(Instant::now());
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn pool_totals(pool: &Pool) -> (u64, u64) {
    (pool.counters.admitted.load(Ordering::Relaxed), pool.counters.service.sum_ms())
}

fn cores() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

/// One line of `nvidia-smi --format=csv,noheader,nounits`. A value the card
/// does not report reads `[N/A]` or `[Not Supported]` and becomes `None`.
pub fn parse_gpu_line(line: &str) -> Option<Gpu> {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    let [index, name, util, used, total, temp, power] = fields[..] else { return None };
    let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
    let mib = |s: &str| num(s).map(|v| (v as f64 * 1024.0 * 1024.0) as u64);
    Some(Gpu {
        index: index.parse().ok()?,
        name: name.to_string(),
        util_percent: num(util),
        mem_used_bytes: mib(used),
        mem_total_bytes: mib(total),
        temperature_c: num(temp),
        power_watts: num(power),
    })
}

/// Busy and total jiffies from the `cpu` line of `/proc/stat`.
pub fn parse_proc_stat(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|f| f.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest is inside user).
    let total: u64 = v.iter().take(8).sum();
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some((total - idle, total))
}

/// Used and total bytes from `/proc/meminfo`; used = total - available.
pub fn parse_meminfo(meminfo: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        let line = meminfo.lines().find(|l| l.starts_with(name))?;
        let kb: u64 = line[name.len()..].trim().trim_end_matches("kB").trim().parse().ok()?;
        Some(kb * 1024)
    };
    let total = field("MemTotal:")?;
    let available = field("MemAvailable:")?;
    Some((total.saturating_sub(available), total))
}

/// utime + stime, in clock ticks, from `/proc/self/stat`.
pub fn parse_self_stat(stat: &str) -> Option<u64> {
    // The command name is in parentheses and may hold spaces: count after it.
    let rest = &stat[stat.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    // After ")": state is field 3, utime field 14, stime field 15.
    Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
}

pub(crate) fn read_meminfo() -> Option<(u64, u64)> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// One process of the server's family: itself or a helper it started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Member {
    pub pid: u32,
    /// utime + stime so far, in clock ticks.
    pub ticks: u64,
    /// Resident memory that is this process's alone: its heap and stacks
    /// (`RssAnon`) and shared memory (`RssShmem`).
    pub private_bytes: u64,
    /// Resident pages of files it has mapped (`RssFile`): its program, and a
    /// model whose weights are memory-mapped. Every process mapping the same
    /// file counts the same pages, which are in memory once.
    pub file_bytes: u64,
}

/// Resident memory of the whole family, counting a file mapped by several
/// helpers once. Each Cohere sidecar maps the same model file, so adding up
/// their `VmRSS` would count the weights once per worker (50 workers of a
/// 370 MB model would read as 18 GB while using 2). The server's own mapped
/// files are its program, which no helper shares, so they count in full.
pub fn family_resident_bytes(me: u32, family: &[Member]) -> u64 {
    let private: u64 = family.iter().map(|p| p.private_bytes).sum();
    let own_files = family.iter().find(|p| p.pid == me).map_or(0, |p| p.file_bytes);
    let shared_files = family.iter().filter(|p| p.pid != me).map(|p| p.file_bytes).max().unwrap_or(0);
    private + own_files + shared_files
}

/// Memory the family holds that is not shared file pages: what one more
/// copy of the model costs is this divided by the copies (`advice.rs`).
pub fn family_private_bytes(family: &[Member]) -> u64 {
    family.iter().map(|p| p.private_bytes).sum()
}

/// The pid and parent pid from `/proc/<pid>/stat`.
pub fn parse_stat_parent(stat: &str) -> Option<(u32, u32)> {
    let pid = stat.split_whitespace().next()?.parse().ok()?;
    // After ")": state, then the parent's pid.
    let rest = &stat[stat.rfind(')')? + 1..];
    Some((pid, rest.split_whitespace().nth(1)?.parse().ok()?))
}

/// `root` and every process below it, given each process's `(pid, parent)`.
pub fn family_pids(root: u32, procs: &[(u32, u32)]) -> Vec<u32> {
    let mut family = vec![root];
    let mut next = 0;
    while let Some(&parent) = family.get(next) {
        next += 1;
        for &(pid, ppid) in procs {
            if ppid == parent && !family.contains(&pid) {
                family.push(pid);
            }
        }
    }
    family
}

/// `(private, file)` resident bytes from `/proc/<pid>/status`: `RssAnon` +
/// `RssShmem`, and `RssFile`. A kernel before 4.5 has only `VmRSS`, which is
/// then all counted as private. A kernel thread has none of them.
pub fn parse_status_rss(status: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        let line = status.lines().find(|l| l.starts_with(name))?;
        let kb: u64 = line[name.len()..].trim().trim_end_matches("kB").trim().parse().ok()?;
        Some(kb * 1024)
    };
    match (field("RssAnon:"), field("RssFile:")) {
        (Some(anon), Some(file)) => Some((anon + field("RssShmem:").unwrap_or(0), file)),
        _ => field("VmRSS:").map(|rss| (rss, 0)),
    }
}

/// This server and the processes it started, from `/proc`. `None` off Linux.
/// One pass over `/proc` a second: a few hundred small reads on a busy host,
/// a handful inside a container.
fn read_family() -> Option<Vec<Member>> {
    let me = std::process::id();
    let mut stats = Vec::new();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        if !entry.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        // A process can end between the listing and the read.
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
        if let Some((pid, ppid)) = parse_stat_parent(&stat) {
            stats.push((pid, ppid, stat));
        }
    }
    let parents: Vec<(u32, u32)> = stats.iter().map(|(pid, ppid, _)| (*pid, *ppid)).collect();
    let family = family_pids(me, &parents);
    let members: Vec<Member> = stats
        .iter()
        .filter(|(pid, _, _)| family.contains(pid))
        .filter_map(|(pid, _, stat)| {
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
            let (private_bytes, file_bytes) = parse_status_rss(&status).unwrap_or((0, 0));
            Some(Member { pid: *pid, ticks: parse_self_stat(stat)?, private_bytes, file_bytes })
        })
        .collect();
    members.iter().any(|m| m.pid == me).then_some(members)
}

/// The private memory of the server and its helpers now, for `advice.rs`.
/// `None` off Linux.
pub fn read_family_private_bytes() -> Option<u64> {
    read_family().map(|f| family_private_bytes(&f))
}

/// Clock ticks the family used between two readings. A helper that ended in
/// between no longer counts; one that started counts from its first tick.
pub fn family_ticks_between(before: &[Member], now: &[Member]) -> u64 {
    now.iter()
        .map(|p| {
            let was = before.iter().find(|b| b.pid == p.pid).map_or(0, |b| b.ticks);
            p.ticks.saturating_sub(was)
        })
        .sum()
}

#[derive(Default)]
struct CpuMeter {
    machine: Option<(u64, u64)>,
    process: Option<(Vec<Member>, Instant)>,
}

impl CpuMeter {
    fn measure(&mut self, family: Option<&[Member]>) -> (Option<f32>, Option<f32>) {
        let machine = std::fs::read_to_string("/proc/stat").ok().and_then(|s| parse_proc_stat(&s));
        let machine_percent = match (self.machine, machine) {
            (Some((b0, t0)), Some((b1, t1))) if t1 > t0 => {
                Some(((b1.saturating_sub(b0)) as f64 / (t1 - t0) as f64 * 100.0) as f32)
            }
            _ => None,
        };
        self.machine = machine;

        let now = Instant::now();
        let process_percent = match (&self.process, family) {
            (Some((before, at)), Some(family)) => {
                let secs = now.duration_since(*at).as_secs_f64();
                (secs > 0.0).then(|| (family_ticks_between(before, family) as f64 / CLOCK_TICKS / secs * 100.0) as f32)
            }
            _ => None,
        };
        self.process = family.map(|f| (f.to_vec(), now));
        (machine_percent, process_percent)
    }
}

/// The latest sample as Prometheus gauges, for `/metrics`.
pub fn render_metrics(sample: &Sample) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let mut gauge = |name: &str, help: &str, rows: Vec<(String, f64)>| {
        if rows.is_empty() {
            return;
        }
        let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} gauge");
        for (labels, value) in rows {
            let _ = writeln!(out, "{name}{labels} {value}");
        }
    };
    let one = |v: Option<f64>| v.map(|v| vec![(String::new(), v)]).unwrap_or_default();
    gauge("voxctrl_system_cpu_percent", "Whole-machine CPU use, 0 to 100.", one(sample.cpu_percent.map(f64::from)));
    gauge(
        "voxctrl_process_cpu_percent",
        "CPU use of this server and its helper programs, in percent of one core.",
        one(sample.process_cpu_percent.map(f64::from)),
    );
    gauge(
        "voxctrl_system_memory_used_bytes",
        "Memory in use on the machine.",
        one(sample.mem_used_bytes.map(|v| v as f64)),
    );
    gauge("voxctrl_system_memory_total_bytes", "Memory on the machine.", one(sample.mem_total_bytes.map(|v| v as f64)));
    gauge(
        "voxctrl_process_resident_bytes",
        "Resident memory of this server and its helper programs.",
        one(sample.process_rss_bytes.map(|v| v as f64)),
    );
    let per_gpu = |pick: fn(&Gpu) -> Option<f64>| -> Vec<(String, f64)> {
        sample
            .gpus
            .iter()
            .filter_map(|g| {
                let name = g.name.replace(['\\', '"', '\n'], "");
                pick(g).map(|v| (format!("{{gpu=\"{}\",name=\"{name}\"}}", g.index), v))
            })
            .collect()
    };
    gauge(
        "voxctrl_gpu_utilization_percent",
        "GPU busy, 0 to 100 (whole card).",
        per_gpu(|g| g.util_percent.map(f64::from)),
    );
    gauge(
        "voxctrl_gpu_memory_used_bytes",
        "GPU memory in use (whole card).",
        per_gpu(|g| g.mem_used_bytes.map(|v| v as f64)),
    );
    gauge("voxctrl_gpu_memory_total_bytes", "GPU memory.", per_gpu(|g| g.mem_total_bytes.map(|v| v as f64)));
    gauge("voxctrl_gpu_temperature_celsius", "GPU temperature.", per_gpu(|g| g.temperature_c.map(f64::from)));
    gauge("voxctrl_gpu_power_watts", "GPU power draw.", per_gpu(|g| g.power_watts.map(f64::from)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_nvidia_smi_line() {
        let gpu = parse_gpu_line("0, NVIDIA GeForce RTX 4090, 37, 14512, 24564, 52, 118.42").unwrap();
        assert_eq!(gpu.index, 0);
        assert_eq!(gpu.name, "NVIDIA GeForce RTX 4090");
        assert_eq!(gpu.util_percent, Some(37.0));
        assert_eq!(gpu.mem_used_bytes, Some(14512 * 1024 * 1024));
        assert_eq!(gpu.mem_total_bytes, Some(24564 * 1024 * 1024));
        assert_eq!(gpu.power_watts, Some(118.42));
    }

    #[test]
    fn a_value_the_card_does_not_report_is_none() {
        let gpu = parse_gpu_line("1, Tesla T4, [N/A], 100, 15360, 40, [Not Supported]").unwrap();
        assert_eq!(gpu.util_percent, None);
        assert_eq!(gpu.power_watts, None);
        assert!(parse_gpu_line("garbage").is_none());
    }

    #[test]
    fn reads_proc_stat() {
        let stat = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 2 3 4\n";
        assert_eq!(parse_proc_stat(stat), Some((150, 1000)));
    }

    #[test]
    fn reads_meminfo() {
        let m = "MemTotal:       32000000 kB\nMemFree:  1000 kB\nMemAvailable:   20000000 kB\n";
        assert_eq!(parse_meminfo(m), Some((12_000_000 * 1024, 32_000_000 * 1024)));
    }

    #[test]
    fn reads_self_stat_even_with_spaces_in_the_name() {
        let stat = "1234 (voxctrl server) S 1 1234 1234 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 8 0 100 0 0";
        assert_eq!(parse_self_stat(stat), Some(300));
    }

    #[test]
    fn the_family_is_the_server_and_everything_below_it() {
        assert_eq!(parse_stat_parent("77 (cohere side car) S 12 77 77 0"), Some((77, 12)));
        // 12 is the server; 77 and 78 its sidecars; 90 a child of 77; 5 unrelated.
        let procs = [(1, 0), (5, 1), (12, 1), (77, 12), (78, 12), (90, 77)];
        let mut family = family_pids(12, &procs);
        family.sort();
        assert_eq!(family, vec![12, 77, 78, 90]);
        assert_eq!(parse_status_rss("Name:\tx\nVmRSS:\t  409600 kB\n"), Some((409_600 * 1024, 0)));
        let status = "VmRSS:\t 400 kB\nRssAnon:\t 30 kB\nRssFile:\t 368 kB\nRssShmem:\t 2 kB\n";
        assert_eq!(parse_status_rss(status), Some((32 * 1024, 368 * 1024)));
        assert_eq!(parse_status_rss("Name:\tkthreadd\n"), None);
    }

    /// Measured with Cohere Nano: the weights (368 MiB) are mapped by every
    /// sidecar and held once; each sidecar adds about 30 MiB of its own.
    #[test]
    fn a_model_file_mapped_by_every_helper_is_counted_once() {
        const MIB: u64 = 1 << 20;
        let mut family = vec![Member { pid: 12, ticks: 0, private_bytes: 20 * MIB, file_bytes: 15 * MIB }];
        for pid in 100..108 {
            family.push(Member { pid, ticks: 0, private_bytes: 30 * MIB, file_bytes: 368 * MIB });
        }
        assert_eq!(family_resident_bytes(12, &family), (20 + 15 + 8 * 30 + 368) * MIB);
        assert_eq!(family_private_bytes(&family), (20 + 8 * 30) * MIB);
        // The server alone: everything it holds.
        assert_eq!(family_resident_bytes(12, &family[..1]), 35 * MIB);
    }

    #[test]
    fn cpu_time_counts_helpers_that_started_and_forgets_ones_that_ended() {
        let m = |pid, ticks| Member { pid, ticks, private_bytes: 0, file_bytes: 0 };
        let before = [m(12, 100), m(77, 500), m(78, 900)];
        // 77 worked 50 ticks, 78 ended, 79 is new with 30 ticks.
        let now = [m(12, 110), m(77, 550), m(79, 30)];
        assert_eq!(family_ticks_between(&before, &now), 90);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_process_is_counted_in_the_servers_memory() {
        let alone = read_family_private_bytes().expect("readable on Linux");
        let mut child = Command::new("sleep").arg("30").spawn().expect("sleep");
        let family = read_family().expect("readable on Linux");
        let _ = child.kill();
        let _ = child.wait();
        assert!(family.iter().any(|p| p.pid == child.id()), "{family:?}");
        assert!(alone > 0);
    }

    #[test]
    fn metrics_leave_out_what_was_not_measured() {
        let sample = Sample {
            t: 0,
            cpu_percent: Some(12.5),
            process_cpu_percent: None,
            mem_used_bytes: None,
            mem_total_bytes: None,
            process_rss_bytes: None,
            gpus: vec![parse_gpu_line("0, RTX \"4090\", 37, 1, 2, 50, 100").unwrap()],
            pools: vec![],
        };
        let text = render_metrics(&sample);
        assert!(text.contains("voxctrl_system_cpu_percent 12.5"));
        assert!(!text.contains("voxctrl_process_cpu_percent"));
        assert!(text.contains("voxctrl_gpu_utilization_percent{gpu=\"0\",name=\"RTX 4090\"} 37"));
    }

    #[test]
    fn samples_cpu_and_pools_on_linux() {
        let pool = Pool::new("transcription", crate::queue::Limits::default());
        let m = monitor();
        m.watch(&pool);
        let deadline = Instant::now() + Duration::from_secs(5);
        while m.report(None).history.len() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let report = m.report(None);
        let latest = report.latest.expect("a sample");
        if cfg!(target_os = "linux") {
            assert!(latest.cpu_percent.is_some());
            assert!(latest.mem_total_bytes.is_some());
            assert!(latest.process_rss_bytes.is_some());
        }
        assert!(latest.pools.iter().any(|p| p.name == "transcription" && p.workers >= 1));
        assert!(m.report(Some(latest.t)).history.is_empty());
    }
}
