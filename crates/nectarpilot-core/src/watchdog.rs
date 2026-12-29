use std::time::Duration;

/// Deterministic stall detector driven by explicit elapsed durations.
///
/// The runtime feeds it progress ticks; tests can drive it without sleeping.
#[derive(Debug, Clone)]
pub struct StallDetector {
    timeout: Duration,
    stalled_for: Duration,
    triggered: u32,
}

impl StallDetector {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            stalled_for: Duration::ZERO,
            triggered: 0,
        }
    }

    /// Feed one tick. Returns `true` on the tick that crosses the timeout.
    pub fn on_tick(&mut self, progressed: bool, elapsed: Duration) -> bool {
        if progressed {
            self.stalled_for = Duration::ZERO;
            return false;
        }
        self.stalled_for = self.stalled_for.saturating_add(elapsed);
        if self.stalled_for >= self.timeout {
            self.stalled_for = Duration::ZERO;
            self.triggered += 1;
            true
        } else {
            false
        }
    }

    pub fn stalled_for(&self) -> Duration {
        self.stalled_for
    }

    pub fn trigger_count(&self) -> u32 {
        self.triggered
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers_after_timeout_without_progress() {
        let mut detector = StallDetector::new(Duration::from_secs(3));
        assert!(!detector.on_tick(false, Duration::from_secs(1)));
        assert!(!detector.on_tick(false, Duration::from_secs(1)));
        assert!(detector.on_tick(false, Duration::from_secs(1)));
        assert_eq!(detector.trigger_count(), 1);
    }

    #[test]
    fn progress_resets_counter() {
        let mut detector = StallDetector::new(Duration::from_secs(3));
        assert!(!detector.on_tick(false, Duration::from_secs(2)));
        assert!(!detector.on_tick(true, Duration::from_secs(1)));
        assert_eq!(detector.stalled_for(), Duration::ZERO);
        assert!(!detector.on_tick(false, Duration::from_secs(2)));
    }
}
