use crate::protocol::{WakeConfig, WakeReport};
use std::{collections::VecDeque, time::Duration};

#[derive(Clone, Debug)]
pub struct Controller {
    pub id: u32,
    pub buttons: u64,
    /// Known joystick magnitude or trigger value, with press/release thresholds.
    pub axes: [(f32, f32, f32); 5],
}
#[derive(Default)]
pub struct WakeDetector {
    config: Option<WakeConfig>,
    previous: Vec<(u32, u64, [bool; 5])>,
    last_sample: Option<Duration>,
    events: VecDeque<Duration>,
    last_event: Option<Duration>,
    triggered: bool,
}
impl WakeDetector {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn sample(
        &mut self,
        config: &WakeConfig,
        now: Duration,
        input: Option<Vec<Controller>>,
    ) -> WakeReport {
        let mut report = WakeReport {
            generation: config.generation,
            epoch: config.epoch,
            ..Default::default()
        };
        if self.config.as_ref() != Some(config) {
            self.reset();
            self.config = Some(config.clone());
        }
        if !config.enabled {
            self.reset();
            return report;
        }
        let Some(input) = input.filter(|v| !v.is_empty()) else {
            self.reset();
            return report;
        };
        let changed = self
            .previous
            .iter()
            .map(|p| p.0)
            .ne(input.iter().map(|p| p.id));
        let baseline = changed
            || self
                .last_sample
                .is_none_or(|t| now < t || now - t > Duration::from_millis(250));
        if baseline {
            self.events.clear();
            self.last_event = None;
            self.triggered = false;
        }
        let mut pressed = false;
        let mut next = Vec::with_capacity(input.len());
        for c in input {
            let previous = if baseline {
                None
            } else {
                self.previous.iter().find(|p| p.0 == c.id)
            };
            let mut axes = [false; 5];
            for (i, &(value, high, low)) in c.axes.iter().enumerate() {
                // In the hysteresis band at baseline, require a release first.
                let old = previous.map(|p| p.2[i]).unwrap_or(value > low);
                axes[i] = if old { value > low } else { value > high };
                pressed |= !baseline && !old && axes[i];
            }
            if let Some(old) = previous {
                pressed |= c.buttons & !old.1 != 0;
            }
            next.push((c.id, c.buttons, axes));
        }
        self.previous = next;
        self.last_sample = Some(now);
        let window = Duration::from_secs(u64::from(config.seconds));
        while self
            .events
            .front()
            .is_some_and(|t| now.saturating_sub(*t) > window)
        {
            self.events.pop_front();
        }
        if pressed
            && self
                .last_event
                .is_none_or(|t| now.saturating_sub(t) >= Duration::from_millis(200))
        {
            self.events.push_back(now);
            self.last_event = Some(now);
            while self.events.len() > 10 {
                self.events.pop_front();
            }
        }
        self.triggered |= self.events.len() >= usize::from(config.count);
        report.available = true;
        report.count = self.events.len() as u8;
        report.triggered = self.triggered;
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> WakeConfig {
        WakeConfig {
            enabled: true,
            ..Default::default()
        }
    }
    fn hand(buttons: u64, value: f32) -> Controller {
        Controller {
            id: 1,
            buttons,
            axes: [(value, 0.65, 0.35); 5],
        }
    }
    fn step(d: &mut WakeDetector, c: &WakeConfig, ms: u64, buttons: u64, value: f32) -> WakeReport {
        d.sample(
            c,
            Duration::from_millis(ms),
            Some(vec![hand(buttons, value)]),
        )
    }
    #[test]
    fn trigger_hysteresis_config_changes_disconnect_and_disabled_reset() {
        let mut d = WakeDetector::default();
        let c = config();
        let sample = |value| {
            Some(vec![Controller {
                id: 1,
                buttons: 0,
                axes: [(value, 0.75, 0.25); 5],
            }])
        };
        d.sample(&c, Duration::ZERO, sample(0.0));
        assert_eq!(
            d.sample(&c, Duration::from_millis(50), sample(0.74)).count,
            0
        );
        assert_eq!(
            d.sample(&c, Duration::from_millis(100), sample(0.76)).count,
            1
        );
        assert_eq!(
            d.sample(&c, Duration::from_millis(150), sample(0.3)).count,
            1
        );
        assert_eq!(
            d.sample(&c, Duration::from_millis(200), sample(0.8)).count,
            1
        );
        d.sample(&c, Duration::from_millis(250), sample(0.2));
        assert_eq!(
            d.sample(&c, Duration::from_millis(300), sample(0.8)).count,
            2
        );
        let updated = WakeConfig {
            count: 2,
            generation: 1,
            ..c.clone()
        };
        assert!(
            !d.sample(&updated, Duration::from_millis(350), sample(0.8))
                .triggered
        );
        assert!(
            !d.sample(&updated, Duration::from_millis(400), Some(vec![]))
                .available
        );
        assert_eq!(
            d.sample(&updated, Duration::from_millis(450), sample(0.8))
                .count,
            0
        );
        assert!(
            !d.sample(
                &WakeConfig::default(),
                Duration::from_millis(500),
                sample(0.0)
            )
            .available
        );
        assert_eq!(
            d.sample(&c, Duration::from_millis(550), sample(0.8)).count,
            0
        );
    }
    #[test]
    fn counts_edges_not_hold_and_merges_buttons_and_axes() {
        let mut d = WakeDetector::default();
        let c = config();
        step(&mut d, &c, 0, 0, 0.0);
        assert_eq!(step(&mut d, &c, 50, 3, 1.0).count, 1);
        for t in (100..=500).step_by(50) {
            assert_eq!(step(&mut d, &c, t, 3, 1.0).count, 1);
        }
        step(&mut d, &c, 550, 0, 0.0);
        assert_eq!(step(&mut d, &c, 600, 1, 0.0).count, 2);
        step(&mut d, &c, 650, 0, 0.0);
        assert_eq!(step(&mut d, &c, 700, 2, 0.0).count, 2);
        step(&mut d, &c, 750, 0, 0.0);
        assert!(step(&mut d, &c, 850, 1, 0.0).triggered);
    }
    #[test]
    fn baseline_drift_hysteresis_and_reconnect_never_trigger() {
        let mut d = WakeDetector::default();
        let c = config();
        assert_eq!(step(&mut d, &c, 0, 1, 1.0).count, 0);
        step(&mut d, &c, 50, 0, 0.3);
        assert_eq!(step(&mut d, &c, 100, 0, 0.64).count, 0);
        assert_eq!(step(&mut d, &c, 150, 0, 0.7).count, 1);
        assert_eq!(step(&mut d, &c, 200, 0, 0.5).count, 1);
        assert_eq!(step(&mut d, &c, 500, 1, 1.0).count, 0);
        assert!(!d.sample(&c, Duration::from_millis(550), None).available);
        assert_eq!(step(&mut d, &c, 600, 1, 1.0).count, 0);
        let c = WakeConfig { epoch: 2, ..c };
        assert_eq!(step(&mut d, &c, 650, 1, 1.0).count, 0);
    }
    #[test]
    fn window_expires_and_both_hands_count_once() {
        let mut d = WakeDetector::default();
        let c = WakeConfig {
            seconds: 2,
            ..config()
        };
        let mut right = hand(0, 0.0);
        right.id = 2;
        d.sample(&c, Duration::ZERO, Some(vec![hand(0, 0.0), right.clone()]));
        right.buttons = 1;
        assert_eq!(
            d.sample(
                &c,
                Duration::from_millis(50),
                Some(vec![hand(1, 0.0), right.clone()])
            )
            .count,
            1
        );
        right.buttons = 0;
        for t in (100..=2050).step_by(50) {
            d.sample(
                &c,
                Duration::from_millis(t),
                Some(vec![hand(0, 0.0), right.clone()]),
            );
        }
        assert_eq!(
            d.sample(
                &c,
                Duration::from_millis(2050),
                Some(vec![hand(0, 0.0), right.clone()])
            )
            .count,
            1
        );
        assert_eq!(
            d.sample(
                &c,
                Duration::from_millis(2100),
                Some(vec![hand(0, 0.0), right])
            )
            .count,
            0
        );
    }
}
