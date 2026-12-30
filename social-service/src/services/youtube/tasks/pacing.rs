use std::{sync::Mutex, time::Duration};
use tokio::time::Instant;

#[derive(Clone, Copy)]
pub(in crate::services::youtube) struct Delay(pub Duration, pub Duration);

impl Delay {
    const fn seconds(min: u64, max: u64) -> Self {
        Self(Duration::from_secs(min), Duration::from_secs(max))
    }

    pub(super) fn sample(self) -> Duration {
        let mut bytes = [0; 8];
        if self.0 >= self.1 || getrandom::fill(&mut bytes).is_err() {
            return self.0;
        }
        self.0 + (self.1 - self.0).mul_f64(u64::from_ne_bytes(bytes) as f64 / u64::MAX as f64)
    }
}

pub(in crate::services::youtube) struct PacingConfig {
    pub request: Delay,
    pub channel: Delay,
    pub cooling: &'static [Delay],
}

// Three bounded cooldowns: 60, 180 and 300 seconds, each with ±15% jitter.
const PROD_COOLDOWNS: &[Delay] = &[
    Delay::seconds(51, 69),
    Delay::seconds(153, 207),
    Delay::seconds(255, 345),
];

impl Default for PacingConfig {
    fn default() -> Self {
        Self {
            request: Delay::seconds(3, 8),
            channel: Delay::seconds(10, 20),
            cooling: PROD_COOLDOWNS,
        }
    }
}

impl PacingConfig {
    pub(in crate::services::youtube) fn for_run() -> Self {
        #[cfg(not(test))]
        return Self::default();
        #[cfg(test)]
        {
            const ZERO: Delay = Delay::seconds(0, 0);
            const COOLDOWNS: &[Delay] = &[ZERO; 3];
            Self {
                request: ZERO,
                channel: ZERO,
                cooling: COOLDOWNS,
            }
        }
    }
}

#[derive(Default)]
struct State {
    next_request: Option<Instant>,
    restrictions: usize,
}

pub(in crate::services::youtube) struct Pacing {
    config: PacingConfig,
    // Accessed by one sequential run; never held across waits or callbacks.
    state: Mutex<State>,
}

impl Pacing {
    pub(in crate::services::youtube) fn new(config: PacingConfig) -> Self {
        Self {
            config,
            state: Mutex::default(),
        }
    }

    pub(in crate::services::youtube) fn request_deadline(&self) -> Option<Instant> {
        self.state.lock().unwrap().next_request
    }

    pub(in crate::services::youtube) fn finished(
        &self,
        remote_finished: Instant,
        successful: bool,
    ) {
        let mut state = self.state.lock().unwrap();
        state.next_request = Some(remote_finished + self.config.request.sample());
        if successful {
            state.restrictions = 0;
        }
    }

    pub(super) fn channel_deadline(&self) -> Instant {
        Instant::now() + self.config.channel.sample()
    }

    pub(super) fn next_cooling(&self) -> Option<Duration> {
        let mut state = self.state.lock().unwrap();
        let delay = self.config.cooling.get(state.restrictions)?;
        state.restrictions += 1;
        Some(delay.sample())
    }

    pub(super) fn resumed(&self) {
        self.state.lock().unwrap().restrictions = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_deadline_only_fills_remaining_time_and_does_not_delay_first_request() {
        let pacing = Pacing::new(PacingConfig {
            request: Delay::seconds(5, 5),
            ..PacingConfig::for_run()
        });
        let finished = Instant::now();
        assert_eq!(pacing.request_deadline(), None);
        pacing.finished(finished, true);
        let deadline = pacing.request_deadline().unwrap();
        assert_eq!(
            deadline.saturating_duration_since(finished + Duration::from_secs(2)),
            Duration::from_secs(3)
        );
        assert_eq!(
            deadline.saturating_duration_since(finished + Duration::from_secs(60)),
            Duration::ZERO
        );
    }

    #[test]
    fn production_jitter_and_cooldowns_stay_within_their_ranges() {
        let config = PacingConfig::default();
        let bounds = [(3, 8), (10, 20), (51, 69), (153, 207), (255, 345)];
        for (delay, (min, max)) in [config.request, config.channel]
            .iter()
            .chain(config.cooling)
            .zip(bounds)
        {
            for _ in 0..20 {
                assert!(
                    (Duration::from_secs(min)..=Duration::from_secs(max)).contains(&delay.sample())
                );
            }
        }
    }
}
