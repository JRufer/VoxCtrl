//! Lending idle CPU cores to the requests that are running.
//!
//! With the speech model on the CPU, each copy gets `cores / copies` threads
//! (`voxctrl_inference::set_inference_thread_share`), so that a full server
//! does not start more threads than it has cores. That is right when every
//! copy is busy, and wasteful when one is: eight copies on eight cores run a
//! lone dictation on one core while seven stand idle. Measured with Cohere
//! Nano on a Ryzen 7 5800X3D, ten seconds of audio took 1.2 s on one thread,
//! 0.35 s on four and 0.2 s on eight, while eight copies on one thread each
//! gave the most audio per second when all were busy.
//!
//! So a request is lent cores that nothing else is using, up to a cap, and
//! never fewer than its copy's share. The count is taken when the request
//! starts and given back when it ends; a request does not change threads
//! part-way. Under full load the idle cores are gone and every request runs
//! on its share, as before.

use std::sync::atomic::{AtomicUsize, Ordering};

/// The machine's physical cores and how many are lent out now.
pub struct Cores {
    total: usize,
    lent: AtomicUsize,
}

/// Cores lent to one request; given back when dropped.
pub struct Lease<'a> {
    cores: &'a Cores,
    threads: usize,
}

impl Cores {
    pub fn new(total: usize) -> Self {
        Self { total: total.max(1), lent: AtomicUsize::new(0) }
    }

    pub fn total(&self) -> usize {
        self.total
    }

    /// Threads for a request that starts now: the idle cores, at most `cap`
    /// and at least `share` (its copy's fixed share, which it may always
    /// use, so a server with more copies than cores behaves as it did).
    pub fn lend(&self, share: usize, cap: usize) -> Lease<'_> {
        let share = share.max(1);
        let mut lent = self.lent.load(Ordering::SeqCst);
        loop {
            let idle = self.total.saturating_sub(lent);
            let threads = idle.min(cap).max(share);
            match self.lent.compare_exchange(lent, lent + threads, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return Lease { cores: self, threads },
                Err(now) => lent = now,
            }
        }
    }
}

impl Lease<'_> {
    pub fn threads(&self) -> usize {
        self.threads
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.cores.lent.fetch_sub(self.threads, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lone_request_gets_the_idle_cores_up_to_its_cap() {
        let cores = Cores::new(8);
        assert_eq!(cores.lend(1, 4).threads(), 4);
        assert_eq!(cores.lend(1, 2).threads(), 2);
        assert_eq!(cores.lend(1, 64).threads(), 8);
    }

    #[test]
    fn later_requests_get_what_is_left_and_never_less_than_their_share() {
        let cores = Cores::new(8);
        let a = cores.lend(1, 4);
        let b = cores.lend(1, 4);
        assert_eq!((a.threads(), b.threads()), (4, 4));
        // Nothing idle: the share, as on a server before this.
        let c = cores.lend(1, 4);
        assert_eq!(c.threads(), 1);
        drop(a);
        // 5 lent, 3 idle.
        assert_eq!(cores.lend(1, 4).threads(), 3);
        drop(b);
        drop(c);
        assert_eq!(cores.lend(2, 4).threads(), 4);
    }

    #[test]
    fn a_full_server_settles_on_one_thread_per_request() {
        let cores = Cores::new(8);
        let mut running: Vec<Lease> = (0..8).map(|_| cores.lend(1, 4)).collect();
        // The first two took four each; as requests end and start under full
        // load, each new one finds at most what one ending request gave back.
        for _ in 0..64 {
            running.remove(0);
            running.push(cores.lend(1, 4));
        }
        assert!(
            running.iter().all(|l| l.threads() == 1),
            "{:?}",
            running.iter().map(Lease::threads).collect::<Vec<_>>()
        );
    }
}
