use std::collections::VecDeque;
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

// ---------------------------------------------------------------------------
// Wave 1 watchdogs and budgets
// ---------------------------------------------------------------------------

/// Action recommended by [`CaptureWatchdog`] after a frame/failure update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureAction {
    /// Capture is healthy (or still within tolerance); keep going.
    None,
    /// Transient failure/stall below the demotion threshold; retry capture.
    Retry,
    /// Consecutive failures reached the threshold; demote to the next mode.
    DemoteMode,
    /// Capture device was lost; wait out the cooldown before retrying.
    DeviceLostCooldown,
}

/// Tracks frame stalls, consecutive capture failures, capture-mode demotion
/// triggers, and device-lost cooldowns.
#[derive(Debug, Clone)]
pub struct CaptureWatchdog {
    frame_timeout: Duration,
    stalled_for: Duration,
    failure_threshold: u32,
    consecutive_failures: u32,
    stall_events: u32,
    demotions: u32,
    device_lost_cooldown: Duration,
    device_lost_events: u32,
    cooldown_remaining: Duration,
}

impl CaptureWatchdog {
    /// Create a capture watchdog.
    ///
    /// `failure_threshold` is clamped to at least 1.
    pub fn new(
        frame_timeout: Duration,
        failure_threshold: u32,
        device_lost_cooldown: Duration,
    ) -> Self {
        Self {
            frame_timeout,
            stalled_for: Duration::ZERO,
            failure_threshold: failure_threshold.max(1),
            consecutive_failures: 0,
            stall_events: 0,
            demotions: 0,
            device_lost_cooldown,
            device_lost_events: 0,
            cooldown_remaining: Duration::ZERO,
        }
    }

    /// 2 second frame timeout, 3 consecutive failures, 5 second device cooldown.
    pub fn with_defaults() -> Self {
        Self::new(Duration::from_secs(2), 3, Duration::from_secs(5))
    }

    /// Feed one frame tick.
    ///
    /// `elapsed` advances the device-lost cooldown. Missing frames accumulate
    /// toward `frame_timeout`; crossing it counts as a capture failure.
    pub fn on_frame(&mut self, frame_arrived: bool, elapsed: Duration) -> CaptureAction {
        self.advance(elapsed);
        if frame_arrived {
            self.on_success();
            return if self.cooldown_remaining.is_zero() {
                CaptureAction::None
            } else {
                CaptureAction::DeviceLostCooldown
            };
        }
        if !self.cooldown_remaining.is_zero() {
            return CaptureAction::DeviceLostCooldown;
        }
        self.stalled_for = self.stalled_for.saturating_add(elapsed);
        if self.stalled_for >= self.frame_timeout {
            self.stalled_for = Duration::ZERO;
            self.stall_events = self.stall_events.saturating_add(1);
            return self.on_failure(false);
        }
        CaptureAction::None
    }

    /// Report a capture failure. `device_lost` starts the cooldown instead of
    /// counting toward a mode demotion.
    pub fn on_failure(&mut self, device_lost: bool) -> CaptureAction {
        if device_lost {
            self.device_lost_events = self.device_lost_events.saturating_add(1);
            self.consecutive_failures = 0;
            self.cooldown_remaining = self.device_lost_cooldown;
            return CaptureAction::DeviceLostCooldown;
        }
        if !self.cooldown_remaining.is_zero() {
            return CaptureAction::DeviceLostCooldown;
        }
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures >= self.failure_threshold {
            self.consecutive_failures = 0;
            self.demotions = self.demotions.saturating_add(1);
            CaptureAction::DemoteMode
        } else {
            CaptureAction::Retry
        }
    }

    /// Report a healthy frame: clears the failure streak and stall timer.
    pub fn on_success(&mut self) {
        self.consecutive_failures = 0;
        self.stalled_for = Duration::ZERO;
    }

    /// Advance time, reducing any active device-lost cooldown.
    pub fn advance(&mut self, elapsed: Duration) {
        self.cooldown_remaining = self.cooldown_remaining.saturating_sub(elapsed);
    }

    pub fn frame_timeout(&self) -> Duration {
        self.frame_timeout
    }

    pub fn stalled_for(&self) -> Duration {
        self.stalled_for
    }

    pub fn failure_threshold(&self) -> u32 {
        self.failure_threshold
    }

    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }

    pub fn stall_events(&self) -> u32 {
        self.stall_events
    }

    pub fn demotions(&self) -> u32 {
        self.demotions
    }

    pub fn device_lost_events(&self) -> u32 {
        self.device_lost_events
    }

    pub fn device_lost_cooldown(&self) -> Duration {
        self.device_lost_cooldown
    }

    pub fn cooldown_remaining(&self) -> Duration {
        self.cooldown_remaining
    }

    pub fn in_cooldown(&self) -> bool {
        !self.cooldown_remaining.is_zero()
    }
}

impl Default for CaptureWatchdog {
    fn default() -> Self {
        Self::with_defaults()
    }
}

/// Default deadlock threshold for launch/reopen loops: 30 minutes.
pub const DEFAULT_LAUNCH_DEADLOCK_THRESHOLD: Duration = Duration::from_secs(1800);

/// Detects a launch or reopen loop stuck for longer than its threshold.
///
/// Like [`StallDetector`], it is driven by explicit durations so tests do not
/// need to sleep.
#[derive(Debug, Clone)]
pub struct LaunchDeadlockWatchdog {
    threshold: Duration,
    elapsed: Duration,
    triggers: u32,
}

impl LaunchDeadlockWatchdog {
    pub fn new(threshold: Duration) -> Self {
        Self {
            threshold,
            elapsed: Duration::ZERO,
            triggers: 0,
        }
    }

    /// 30-minute deadlock threshold.
    pub fn with_defaults() -> Self {
        Self::new(DEFAULT_LAUNCH_DEADLOCK_THRESHOLD)
    }

    /// Feed one launch-loop tick. Returns `true` on the tick that crosses the
    /// threshold (mirroring [`StallDetector::on_tick`]).
    pub fn on_tick(&mut self, elapsed: Duration) -> bool {
        self.elapsed = self.elapsed.saturating_add(elapsed);
        if self.elapsed >= self.threshold {
            self.elapsed = Duration::ZERO;
            self.triggers = self.triggers.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Report launch/reopen progress, resetting the deadlock timer.
    pub fn on_progress(&mut self) {
        self.elapsed = Duration::ZERO;
    }

    /// Reset the timer and trigger count.
    pub fn reset(&mut self) {
        self.elapsed = Duration::ZERO;
        self.triggers = 0;
    }

    pub fn threshold(&self) -> Duration {
        self.threshold
    }

    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    pub fn trigger_count(&self) -> u32 {
        self.triggers
    }

    /// Whether the accumulated elapsed time has reached the threshold.
    pub fn is_deadlocked(&self) -> bool {
        self.elapsed >= self.threshold
    }

    /// Time left before the deadlock threshold triggers.
    pub fn remaining(&self) -> Duration {
        self.threshold.saturating_sub(self.elapsed)
    }
}

impl Default for LaunchDeadlockWatchdog {
    fn default() -> Self {
        Self::with_defaults()
    }
}

/// Stops automation after `max_consecutive_errors` errors in a row and resets
/// the streak on success.
#[derive(Debug, Clone)]
pub struct ConsecutiveErrorGuard {
    max_consecutive_errors: u32,
    consecutive_errors: u32,
    tripped: bool,
}

impl ConsecutiveErrorGuard {
    /// Create a guard. `max_consecutive_errors` is clamped to at least 1.
    pub fn new(max_consecutive_errors: u32) -> Self {
        Self {
            max_consecutive_errors: max_consecutive_errors.max(1),
            consecutive_errors: 0,
            tripped: false,
        }
    }

    /// Record one error. Returns `true` if the guard is now tripped/stopped.
    pub fn record_error(&mut self) -> bool {
        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        if self.consecutive_errors >= self.max_consecutive_errors {
            self.tripped = true;
        }
        self.tripped
    }

    /// Record one success: resets the error streak and clears the stop latch.
    pub fn record_success(&mut self) {
        self.consecutive_errors = 0;
        self.tripped = false;
    }

    /// Whether automation should stop.
    pub fn should_stop(&self) -> bool {
        self.tripped
    }

    /// Alias for [`Self::should_stop`].
    pub fn is_tripped(&self) -> bool {
        self.tripped
    }

    pub fn consecutive_errors(&self) -> u32 {
        self.consecutive_errors
    }

    pub fn max_consecutive_errors(&self) -> u32 {
        self.max_consecutive_errors
    }

    /// Errors still allowed before the next error trips the guard.
    pub fn remaining_before_stop(&self) -> u32 {
        self.max_consecutive_errors
            .saturating_sub(self.consecutive_errors)
    }

    /// Clear the streak and stop latch.
    pub fn reset(&mut self) {
        self.consecutive_errors = 0;
        self.tripped = false;
    }
}

impl Default for ConsecutiveErrorGuard {
    fn default() -> Self {
        Self::new(5)
    }
}

/// Sliding-window action rate budget (default 60-second window).
///
/// Timestamps are explicit [`Duration`] values supplied by the caller so the
/// budget is deterministic and easy to test without wall-clock sleeps.
#[derive(Debug, Clone)]
pub struct ActionRateBudget {
    max_actions_per_minute: u32,
    window: Duration,
    timestamps: VecDeque<Duration>,
}

impl ActionRateBudget {
    /// Create a budget with the standard 60-second sliding window.
    pub fn new(max_actions_per_minute: u32) -> Self {
        Self::with_window(max_actions_per_minute, Duration::from_secs(60))
    }

    /// Create a budget with a custom sliding window.
    pub fn with_window(max_actions_per_minute: u32, window: Duration) -> Self {
        Self {
            max_actions_per_minute,
            window,
            timestamps: VecDeque::new(),
        }
    }

    pub fn max_actions_per_minute(&self) -> u32 {
        self.max_actions_per_minute
    }

    pub fn window(&self) -> Duration {
        self.window
    }

    /// Drop timestamps that have aged out of the window `(now - window, now]`.
    fn prune(&mut self, now: Duration) {
        while let Some(&oldest) = self.timestamps.front() {
            let expired = now
                .checked_sub(oldest)
                .map(|age| age >= self.window)
                .unwrap_or(false);
            if expired {
                self.timestamps.pop_front();
            } else {
                break;
            }
        }
    }

    /// Try to record one action at `now`. Returns `true` if allowed and
    /// recorded, `false` when the window is full.
    pub fn record_action(&mut self, now: Duration) -> bool {
        self.try_record(now).is_some()
    }

    /// Alias for [`Self::record_action`].
    pub fn try_acquire(&mut self, now: Duration) -> bool {
        self.record_action(now)
    }

    /// Try to record one action at `now`, returning the remaining quota after
    /// recording, or `None` when the budget is exhausted.
    pub fn try_record(&mut self, now: Duration) -> Option<u32> {
        self.prune(now);
        if self.timestamps.len() < self.max_actions_per_minute as usize {
            self.timestamps.push_back(now);
            Some(self.remaining_quota(now))
        } else {
            None
        }
    }

    /// Number of actions recorded within the current window.
    pub fn used_in_window(&self, now: Duration) -> u32 {
        let count = self
            .timestamps
            .iter()
            .filter(|&&timestamp| {
                now.checked_sub(timestamp)
                    .map(|age| age < self.window)
                    .unwrap_or(true)
            })
            .count();
        count as u32
    }

    /// Remaining action quota at `now`.
    pub fn remaining_quota(&self, now: Duration) -> u32 {
        self.max_actions_per_minute
            .saturating_sub(self.used_in_window(now))
    }

    /// Clear all recorded actions.
    pub fn reset(&mut self) {
        self.timestamps.clear();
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

    #[test]
    fn capture_watchdog_detects_frame_stall_and_demotes_mode() {
        let mut watchdog = CaptureWatchdog::new(
            Duration::from_secs(2),
            3,
            Duration::from_secs(5),
        );
        // Healthy frames keep the watchdog quiet.
        assert_eq!(
            watchdog.on_frame(true, Duration::from_millis(500)),
            CaptureAction::None
        );
        assert_eq!(watchdog.stall_events(), 0);
        // One second without a frame is still within tolerance.
        assert_eq!(
            watchdog.on_frame(false, Duration::from_secs(1)),
            CaptureAction::None
        );
        assert_eq!(watchdog.stalled_for(), Duration::from_secs(1));
        // Crossing the 2 second frame timeout counts as failure #1.
        assert_eq!(
            watchdog.on_frame(false, Duration::from_secs(1)),
            CaptureAction::Retry
        );
        assert_eq!(watchdog.stall_events(), 1);
        assert_eq!(watchdog.consecutive_failures(), 1);
        assert_eq!(watchdog.stalled_for(), Duration::ZERO);

        // Two more explicit failures hit the demotion threshold (3).
        assert_eq!(watchdog.on_failure(false), CaptureAction::Retry);
        assert_eq!(watchdog.on_failure(false), CaptureAction::DemoteMode);
        assert_eq!(watchdog.demotions(), 1);
        assert_eq!(watchdog.consecutive_failures(), 0);

        // A successful frame resets a partial failure streak.
        assert_eq!(watchdog.on_failure(false), CaptureAction::Retry);
        assert_eq!(watchdog.consecutive_failures(), 1);
        watchdog.on_success();
        assert_eq!(watchdog.consecutive_failures(), 0);

        // A frame arrived after a stall clears the stall timer.
        assert_eq!(
            watchdog.on_frame(false, Duration::from_millis(700)),
            CaptureAction::None
        );
        assert_eq!(
            watchdog.on_frame(true, Duration::from_millis(100)),
            CaptureAction::None
        );
        assert_eq!(watchdog.stalled_for(), Duration::ZERO);
    }

    #[test]
    fn capture_watchdog_device_lost_sets_and_clears_cooldown() {
        let mut watchdog = CaptureWatchdog::default();
        assert_eq!(watchdog.frame_timeout(), Duration::from_secs(2));
        assert_eq!(watchdog.failure_threshold(), 3);
        assert_eq!(watchdog.device_lost_cooldown(), Duration::from_secs(5));

        assert_eq!(
            watchdog.on_failure(true),
            CaptureAction::DeviceLostCooldown
        );
        assert_eq!(watchdog.device_lost_events(), 1);
        assert!(watchdog.in_cooldown());
        assert_eq!(watchdog.cooldown_remaining(), Duration::from_secs(5));

        // Failures during cooldown report the cooldown and do not count toward demotion.
        assert_eq!(watchdog.on_failure(false), CaptureAction::DeviceLostCooldown);
        assert_eq!(watchdog.consecutive_failures(), 0);
        assert_eq!(
            watchdog.on_frame(false, Duration::from_secs(3)),
            CaptureAction::DeviceLostCooldown
        );
        assert_eq!(watchdog.cooldown_remaining(), Duration::from_secs(2));

        // Even a frame during cooldown keeps waiting until time has elapsed.
        assert_eq!(
            watchdog.on_frame(true, Duration::from_secs(1)),
            CaptureAction::DeviceLostCooldown
        );
        assert_eq!(watchdog.cooldown_remaining(), Duration::from_secs(1));

        // Cooldown expires with elapsed time; a healthy frame clears everything.
        assert_eq!(
            watchdog.on_frame(true, Duration::from_secs(1)),
            CaptureAction::None
        );
        assert!(!watchdog.in_cooldown());
        watchdog.advance(Duration::from_secs(1));
        assert!(!watchdog.in_cooldown());
    }

    #[test]
    fn launch_deadlock_watchdog_defaults_to_thirty_minutes() {
        let mut watchdog = LaunchDeadlockWatchdog::default();
        assert_eq!(watchdog.threshold(), Duration::from_secs(1800));
        assert_eq!(watchdog.threshold(), Duration::from_secs(30 * 60));
        assert_eq!(watchdog.remaining(), Duration::from_secs(1800));
        assert!(!watchdog.is_deadlocked());

        // 29 minutes of stuck loop does not trigger.
        for _ in 0..29 {
            assert!(!watchdog.on_tick(Duration::from_secs(60)));
        }
        assert_eq!(watchdog.elapsed(), Duration::from_secs(1740));
        assert_eq!(watchdog.remaining(), Duration::from_secs(60));
        assert!(!watchdog.is_deadlocked());

        // The 30th minute crosses the threshold and fires once.
        assert!(watchdog.on_tick(Duration::from_secs(60)));
        assert_eq!(watchdog.trigger_count(), 1);
        assert_eq!(watchdog.elapsed(), Duration::ZERO);
        // Timer restarted after trigger.
        assert!(!watchdog.on_tick(Duration::from_secs(60)));
        assert_eq!(watchdog.elapsed(), Duration::from_secs(60));

        // Progress resets the accumulated time.
        watchdog.on_progress();
        assert_eq!(watchdog.elapsed(), Duration::ZERO);
        assert!(!watchdog.is_deadlocked());

        // Custom short threshold and reset.
        let mut quick = LaunchDeadlockWatchdog::new(Duration::from_secs(10));
        assert!(!quick.on_tick(Duration::from_secs(4)));
        assert!(!quick.on_tick(Duration::from_secs(4)));
        assert_eq!(quick.elapsed(), Duration::from_secs(8));
        assert!(quick.on_tick(Duration::from_secs(4)));
        assert_eq!(quick.trigger_count(), 1);
        quick.reset();
        assert_eq!(quick.trigger_count(), 0);
        assert_eq!(quick.elapsed(), Duration::ZERO);
    }

    #[test]
    fn consecutive_error_guard_stops_and_resets_on_success() {
        let mut guard = ConsecutiveErrorGuard::new(3);
        assert_eq!(guard.max_consecutive_errors(), 3);
        assert!(!guard.should_stop());
        assert_eq!(guard.remaining_before_stop(), 3);

        assert!(!guard.record_error());
        assert!(!guard.record_error());
        assert_eq!(guard.consecutive_errors(), 2);
        assert_eq!(guard.remaining_before_stop(), 1);
        assert!(!guard.should_stop());

        // Third consecutive error trips the guard.
        assert!(guard.record_error());
        assert!(guard.should_stop());
        assert!(guard.is_tripped());
        // Stays tripped on further errors.
        assert!(guard.record_error());
        assert!(guard.should_stop());

        // Success resets streak and clears the stop latch.
        guard.record_success();
        assert!(!guard.should_stop());
        assert_eq!(guard.consecutive_errors(), 0);
        assert_eq!(guard.remaining_before_stop(), 3);

        // Non-consecutive errors do not trip.
        assert!(!guard.record_error());
        guard.record_success();
        assert!(!guard.record_error());
        assert!(!guard.should_stop());

        // Interleaved success breaks the streak before max.
        assert!(!guard.record_error());
        guard.record_success();
        assert!(!guard.record_error());
        assert!(!guard.record_error());
        assert!(!guard.should_stop());

        // Zero max is clamped to one and default matches safety default.
        let mut strict = ConsecutiveErrorGuard::new(0);
        assert_eq!(strict.max_consecutive_errors(), 1);
        assert!(strict.record_error());
        strict.reset();
        assert!(!strict.should_stop());
        assert_eq!(ConsecutiveErrorGuard::default().max_consecutive_errors(), 5);
    }

    #[test]
    fn action_rate_budget_enforces_sliding_minute_window() {
        let mut budget = ActionRateBudget::new(3);
        assert_eq!(budget.max_actions_per_minute(), 3);
        assert_eq!(budget.window(), Duration::from_secs(60));
        assert_eq!(budget.remaining_quota(Duration::ZERO), 3);

        assert!(budget.record_action(Duration::from_secs(0)));
        assert!(budget.record_action(Duration::from_secs(10)));
        assert_eq!(budget.remaining_quota(Duration::from_secs(10)), 1);
        assert_eq!(budget.used_in_window(Duration::from_secs(10)), 2);

        // Third action succeeds and returns the post-record quota.
        assert_eq!(budget.try_record(Duration::from_secs(20)), Some(0));
        assert_eq!(budget.remaining_quota(Duration::from_secs(20)), 0);
        // Fourth action within the window is rejected.
        assert!(!budget.record_action(Duration::from_secs(30)));
        assert_eq!(budget.try_record(Duration::from_secs(30)), None);
        assert_eq!(budget.used_in_window(Duration::from_secs(30)), 3);

        // At 60s the action from t=0 has aged out of the 60-second window.
        assert_eq!(budget.used_in_window(Duration::from_secs(60)), 2);
        assert_eq!(budget.remaining_quota(Duration::from_secs(60)), 1);
        assert_eq!(budget.try_record(Duration::from_secs(60)), Some(0));
        assert!(!budget.record_action(Duration::from_secs(60)));

        // At 71s both t=0 and t=10 are outside the window; t=20 and t=60 remain.
        assert_eq!(budget.remaining_quota(Duration::from_secs(71)), 1);
        assert!(budget.try_acquire(Duration::from_secs(71)));
        assert_eq!(budget.remaining_quota(Duration::from_secs(71)), 0);

        // Resetting clears the sliding window.
        budget.reset();
        assert_eq!(budget.remaining_quota(Duration::from_secs(71)), 3);

        // Custom window and tight cap behave deterministically.
        let mut custom = ActionRateBudget::with_window(1, Duration::from_secs(5));
        assert!(custom.record_action(Duration::from_secs(0)));
        assert!(!custom.record_action(Duration::from_secs(4)));
        assert_eq!(custom.remaining_quota(Duration::from_secs(4)), 0);
        assert!(custom.record_action(Duration::from_secs(5)));
        assert_eq!(custom.remaining_quota(Duration::from_secs(5)), 0);
    }
}
