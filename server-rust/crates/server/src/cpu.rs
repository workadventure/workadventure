//! Process CPU pressure, sampled once for all rooms. Without a supported clock the flag stays false.
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(target_os = "linux", test))]
use std::time::Duration;

#[derive(Default)]
pub struct CpuTracker {
    overheated: AtomicBool,
}

impl CpuTracker {
    pub fn overheated(&self) -> bool {
        self.overheated.load(Ordering::Relaxed)
    }

    #[cfg(any(target_os = "linux", test))]
    fn sample(&self, cpu: Duration, elapsed: Duration, cores: usize, threshold: u32) {
        // Process time sums every worker. Round to a whole percent of the available CPU capacity.
        let capacity = elapsed.as_nanos() * cores as u128;
        if capacity == 0 {
            return;
        }
        let percent = (100 * cpu.as_nanos() + capacity / 2) / capacity;
        let hot = percent > u128::from(threshold);
        if self.overheated.swap(hot, Ordering::Relaxed) != hot {
            if hot {
                tracing::warn!(%percent, threshold, "High CPU usage, suppressing intermediate moves");
            } else {
                tracing::info!(%percent, threshold, "CPU usage recovered, resuming intermediate moves");
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub async fn monitor(self: std::sync::Arc<Self>, threshold: u32, mut shutdown: tokio::sync::watch::Receiver<bool>) {
        use rustix::time::{ClockId, clock_gettime};
        use std::time::Instant;

        let process_time = || {
            let time = clock_gettime(ClockId::ProcessCPUTime);
            Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
        };
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let (mut wall, mut cpu) = (Instant::now(), process_time());
        while !*shutdown.borrow() {
            tokio::select! {
                _ = shutdown.changed() => break,
                _ = tokio::time::sleep(Duration::from_millis(100)) => {
                    let (now, used) = (Instant::now(), process_time());
                    self.sample(used.saturating_sub(cpu), now.duration_since(wall), cores, threshold);
                    (wall, cpu) = (now, used);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_pressure_rounds_before_comparing_and_recovers_at_the_threshold() {
        let tracker = CpuTracker::default();
        let sample = |ms| tracker.sample(Duration::from_millis(ms), Duration::from_millis(100), 2, 80);
        assert!(!tracker.overheated());
        sample(160);
        assert!(!tracker.overheated());
        sample(161);
        assert!(tracker.overheated());
        sample(160);
        assert!(!tracker.overheated());
        tracker.sample(Duration::from_millis(300), Duration::from_millis(200), 2, 70);
        assert!(tracker.overheated());
    }

    #[test]
    fn zero_threshold_suppresses_moves_only_while_cpu_usage_is_positive() {
        let tracker = CpuTracker::default();
        tracker.sample(Duration::from_millis(1), Duration::from_millis(100), 1, 0);
        assert!(tracker.overheated());
        tracker.sample(Duration::ZERO, Duration::from_millis(100), 1, 0);
        assert!(!tracker.overheated());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn monitor_stops_on_shutdown() {
        let (shutdown, receiver) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(std::sync::Arc::new(CpuTracker::default()).monitor(80, receiver));
        tokio::task::yield_now().await;
        shutdown.send_replace(true);
        tokio::time::timeout(Duration::from_secs(1), task).await.unwrap().unwrap();
    }
}
