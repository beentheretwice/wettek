//! Silence watchdog for auto-stop: energy-based voice activity on the
//! already-computed track peaks. Voice = any track peak above threshold;
//! the app layer adds the warning countdown before stopping (research:
//! energy VAD + hangover, warn-then-stop is the industry pattern).

use std::time::{Duration, Instant};

pub const DEFAULT_THRESHOLD: f32 = 0.01;

#[derive(Debug)]
pub struct SilenceMonitor {
    pub threshold: f32,
    last_voice: Option<Instant>,
}

impl SilenceMonitor {
    pub fn new(threshold: f32) -> Self {
        Self { threshold, last_voice: None }
    }

    pub fn reset(&mut self, now: Instant) {
        self.last_voice = Some(now);
    }

    /// Feed the loudest track peak for this frame.
    pub fn update(&mut self, peak: f32, now: Instant) {
        if peak >= self.threshold {
            self.last_voice = Some(now);
        } else if self.last_voice.is_none() {
            self.last_voice = Some(now);
        }
    }

    pub fn silent_for(&self, now: Instant) -> Duration {
        self.last_voice.map(|t| now.saturating_duration_since(t)).unwrap_or_default()
    }
}

/// Countdown state: once silence exceeds the timeout the warning runs for
/// `warn_secs`; voice at any point cancels it; expiry means stop now.
#[derive(Debug, Default)]
pub struct AutoStop {
    pub warned_at: Option<Instant>,
}

pub enum AutoStopState {
    Active,
    Warning { remaining: Duration },
    Expired,
}

impl AutoStop {
    pub fn update(
        &mut self,
        monitor: &SilenceMonitor,
        now: Instant,
        timeout: Duration,
        warn_secs: u64,
    ) -> AutoStopState {
        if monitor.silent_for(now) < timeout {
            self.warned_at = None;
            return AutoStopState::Active;
        }
        let warned = *self.warned_at.get_or_insert(now);
        let warn_for = Duration::from_secs(warn_secs);
        let elapsed = now.saturating_duration_since(warned);
        if elapsed >= warn_for {
            AutoStopState::Expired
        } else {
            AutoStopState::Warning { remaining: warn_for - elapsed }
        }
    }

    pub fn keep_recording(&mut self, monitor: &mut SilenceMonitor, now: Instant) {
        self.warned_at = None;
        monitor.reset(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_resets_silence() {
        let t0 = Instant::now();
        let mut m = SilenceMonitor::new(0.01);
        m.reset(t0);
        m.update(0.0, t0 + Duration::from_secs(10));
        assert_eq!(m.silent_for(t0 + Duration::from_secs(10)), Duration::from_secs(10));
        m.update(0.5, t0 + Duration::from_secs(11));
        assert_eq!(m.silent_for(t0 + Duration::from_secs(12)), Duration::from_secs(1));
    }

    #[test]
    fn warning_then_expiry() {
        let t0 = Instant::now();
        let mut m = SilenceMonitor::new(0.01);
        let mut a = AutoStop::default();
        m.reset(t0);
        let timeout = Duration::from_secs(300);
        assert!(matches!(
            a.update(&m, t0 + Duration::from_secs(100), timeout, 60),
            AutoStopState::Active
        ));
        assert!(matches!(
            a.update(&m, t0 + Duration::from_secs(301), timeout, 60),
            AutoStopState::Warning { .. }
        ));
        assert!(matches!(
            a.update(&m, t0 + Duration::from_secs(361), timeout, 60),
            AutoStopState::Expired
        ));
    }

    #[test]
    fn voice_during_warning_cancels() {
        let t0 = Instant::now();
        let mut m = SilenceMonitor::new(0.01);
        let mut a = AutoStop::default();
        m.reset(t0);
        let timeout = Duration::from_secs(300);
        assert!(matches!(
            a.update(&m, t0 + Duration::from_secs(310), timeout, 60),
            AutoStopState::Warning { .. }
        ));
        m.update(0.4, t0 + Duration::from_secs(320));
        assert!(matches!(
            a.update(&m, t0 + Duration::from_secs(321), timeout, 60),
            AutoStopState::Active
        ));
        assert!(a.warned_at.is_none());
    }

    #[test]
    fn keep_recording_resets_everything() {
        let t0 = Instant::now();
        let mut m = SilenceMonitor::new(0.01);
        let mut a = AutoStop::default();
        m.reset(t0);
        let timeout = Duration::from_secs(300);
        a.update(&m, t0 + Duration::from_secs(310), timeout, 60);
        a.keep_recording(&mut m, t0 + Duration::from_secs(320));
        assert!(matches!(
            a.update(&m, t0 + Duration::from_secs(321), timeout, 60),
            AutoStopState::Active
        ));
    }

    #[test]
    fn threshold_boundary() {
        let t0 = Instant::now();
        let mut m = SilenceMonitor::new(0.01);
        m.reset(t0);
        m.update(0.009, t0 + Duration::from_secs(5));
        assert_eq!(m.silent_for(t0 + Duration::from_secs(5)), Duration::from_secs(5));
        m.update(0.01, t0 + Duration::from_secs(6));
        assert_eq!(m.silent_for(t0 + Duration::from_secs(6)), Duration::ZERO);
    }
}
