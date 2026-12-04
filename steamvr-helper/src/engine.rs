use crate::detector::{Detector, Sample};
use crate::protocol::{Desired, Failure, Report};
use std::time::Duration;

pub trait Backend {
    fn controllers(&self) -> Option<Vec<crate::wake::Controller>> {
        None
    }
    fn sample(&self) -> Option<Sample> {
        None
    }
    fn quit_requested(&self) -> Result<bool, Failure>;
    fn prepare(&mut self) -> Result<(), Failure>;
    fn resize(&self) -> Result<(), Failure>;
    fn apply(&self, percent: u8) -> Result<(), Failure>;
    fn clear_overlay(&mut self);
}

pub struct Engine<B> {
    session: Option<B>,
    detector: Detector,
    wake: crate::wake::WakeDetector,
    detection: crate::protocol::DetectionReport,
    next_report: Duration,
    fade: Option<(u8, u32, Duration, u8)>,
    blocked: bool,
    retry: u64,
    enabled: bool,
    next_connect: Duration,
    last_geometry: Duration,
    last_applied: Option<u8>,
    last_error: Option<Failure>,
}

impl<B: Backend> Default for Engine<B> {
    fn default() -> Self {
        Self {
            session: None,
            detector: Detector::default(),
            wake: Default::default(),
            detection: Default::default(),
            next_report: Duration::ZERO,
            fade: None,
            blocked: false,
            retry: 0,
            enabled: false,
            next_connect: Duration::ZERO,
            last_geometry: Duration::ZERO,
            last_applied: Some(100),
            last_error: None,
        }
    }
}

impl<B: Backend> Engine<B> {
    pub fn step(
        &mut self,
        desired: &Desired,
        now: Duration,
        connect: impl FnOnce() -> Result<B, Failure>,
        current: impl Fn() -> bool,
    ) -> Report {
        let mut report = Report {
            revision: desired.revision,
            ..Report::default()
        };
        let monitoring =
            desired.detector.enabled || desired.detector.calibrating || desired.wake.enabled;
        // Restoring a snapshot with control OFF still needs to fade the current
        // overlay to 100 before releasing it. Manual restore/disable uses 0ms.
        let fading_out = !desired.enabled
            && desired.fade_ms > 0
            && self.session.is_some()
            && !self.blocked
            && self.last_applied.is_some_and(|p| p < 100);
        let brightness_enabled = desired.enabled || fading_out;
        let target_percent = if desired.enabled {
            desired.percent
        } else {
            100
        };
        if (!brightness_enabled && !monitoring) || desired.quit {
            self.detector.reset();
            self.wake.reset();
            self.fade = None;
            // Drop performs Hide -> Destroy -> Shutdown before acknowledging.
            self.session = None;
            self.blocked = false;
            self.enabled = false;
            self.last_applied = Some(100);
            self.last_error = None;
            self.next_connect = Duration::ZERO;
            return report;
        }
        if !self.enabled || self.retry != desired.retry {
            self.blocked = false;
            self.next_connect = Duration::ZERO;
        }
        self.enabled = true;
        self.retry = desired.retry;
        if let Some(session) = self.session.as_ref() {
            match session.quit_requested() {
                Ok(false) => {}
                result => {
                    self.session = None;
                    self.detector.reset();
                    self.wake.reset();
                    self.fade = None;
                    self.blocked = false;
                    self.last_applied = None;
                    self.next_connect = now + Duration::from_secs(2);
                    self.last_error = Some(match result {
                        Err(e) => e,
                        _ => Failure::new(
                            "runtime_unavailable",
                            "SteamVR session ended; waiting to reconnect",
                        ),
                    });
                }
            }
        }
        // A lost runtime has already removed its overlay. Never reconnect just
        // to finish an OFF restoration, which could otherwise darken a new session.
        if self.session.is_none() && !desired.enabled && !monitoring {
            self.fade = None;
            self.last_applied = Some(100);
            self.enabled = false;
            return report;
        }
        if self.session.is_none() && !self.blocked && now >= self.next_connect {
            match connect() {
                Ok(session) => {
                    self.session = Some(session);
                    self.last_applied = None;
                    self.last_error = None;
                }
                Err(error) => {
                    self.blocked = error.code != "runtime_unavailable";
                    self.last_error = Some(error);
                    self.next_connect = now + Duration::from_secs(2);
                }
            }
        }
        report.wake = self.wake.sample(
            &desired.wake,
            now,
            if desired.wake.enabled {
                self.session.as_ref().and_then(|s| s.controllers())
            } else {
                None
            },
        );
        let detection = self.detector.sample(
            &desired.detector,
            now,
            self.session.as_ref().and_then(|s| s.sample()),
        );
        if now >= self.next_report
            || detection.generation != self.detection.generation
            || detection.valid != self.detection.valid
        {
            self.detection = detection;
            self.next_report = now + Duration::from_secs(1);
        }
        report.detection = self.detection.clone();
        if !brightness_enabled {
            if let Some(s) = self.session.as_mut() {
                s.clear_overlay();
            }
            self.last_applied = Some(100);
            self.fade = None;
        }
        if let Some(session) = self
            .session
            .as_mut()
            .filter(|_| !self.blocked && brightness_enabled)
        {
            // Initializing OpenVR can be slow. Never show a stale request once
            // the input thread has received disable/restore or a newer value.
            if !current() {
                report.applied_percent = self.last_applied;
                return report;
            }
            if self
                .fade
                .is_none_or(|f| f.0 != target_percent || f.1 != desired.fade_ms)
            {
                self.fade = Some((
                    target_percent,
                    desired.fade_ms,
                    now,
                    self.last_applied.unwrap_or(100),
                ));
            }
            let (_, _, start, from) = self.fade.unwrap();
            let progress = if desired.fade_ms == 0 {
                1.0
            } else {
                (now.saturating_sub(start).as_secs_f64() * 1000.0 / f64::from(desired.fade_ms))
                    .min(1.0)
            };
            let percent = (f64::from(from)
                + (f64::from(target_percent) - f64::from(from)) * progress)
                .round() as u8;
            let result = (|| {
                if percent < 100 {
                    session.prepare()?;
                }
                if now >= self.last_geometry + Duration::from_secs(1) {
                    session.resize()?;
                    self.last_geometry = now;
                }
                if !current() {
                    return Ok(());
                }
                session.apply(percent)?;
                self.last_applied = Some(percent);
                Ok::<(), Failure>(())
            })();
            if let Err(error) = result {
                // Keep only the runtime connection to observe its quit event.
                // No failed overlay remains and no creation repeats until Retry
                // or a genuinely new SteamVR session.
                session.clear_overlay();
                self.blocked = true;
                self.last_applied = None;
                self.last_error = Some(error);
            }
        }
        if !desired.enabled && self.last_applied == Some(100) {
            if let Some(session) = self.session.as_mut() {
                session.clear_overlay();
            }
            self.fade = None;
            if !monitoring {
                self.session = None;
                self.enabled = false;
            }
        }
        report.phase = if self.blocked {
            "error"
        } else if !desired.enabled && self.last_applied == Some(100) {
            "disabled"
        } else if self.session.is_some() {
            "active"
        } else {
            "waiting"
        }
        .into();
        report.applied_percent = self.last_applied;
        report.error = self.last_error.clone();
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};
    struct Fake {
        alive: Rc<Cell<usize>>,
        quit: Rc<Cell<bool>>,
        fail: bool,
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            self.alive.set(self.alive.get() - 1);
        }
    }
    impl Backend for Fake {
        fn quit_requested(&self) -> Result<bool, Failure> {
            Ok(self.quit.get())
        }
        fn prepare(&mut self) -> Result<(), Failure> {
            if self.fail {
                Err(Failure::new("overlay_conflict", "17"))
            } else {
                Ok(())
            }
        }
        fn resize(&self) -> Result<(), Failure> {
            Ok(())
        }
        fn apply(&self, _: u8) -> Result<(), Failure> {
            Ok(())
        }
        fn clear_overlay(&mut self) {}
    }
    #[test]
    fn sleep_exit_fades_before_disabling_or_restores_enabled_snapshot() {
        for monitoring in [false, true] {
            for restore_enabled in [false, true] {
                let mut engine = Engine::<Fake>::default();
                let alive = Rc::new(Cell::new(0));
                let quit = Rc::new(Cell::new(false));
                let mut d = Desired {
                    enabled: true,
                    percent: 5,
                    ..Default::default()
                };
                d.detector.enabled = monitoring;
                engine.step(
                    &d,
                    Duration::ZERO,
                    || {
                        alive.set(1);
                        Ok(Fake {
                            alive: alive.clone(),
                            quit: quit.clone(),
                            fail: false,
                        })
                    },
                    || true,
                );
                assert_eq!(engine.last_applied, Some(5));
                d.enabled = restore_enabled;
                d.percent = 35;
                d.fade_ms = 1000;
                d.revision += 1;
                let start = engine.step(
                    &d,
                    Duration::from_millis(100),
                    || panic!("extra session"),
                    || true,
                );
                assert_eq!(start.applied_percent, Some(5));
                let middle = engine.step(&d, Duration::from_millis(600), || panic!(), || true);
                assert_eq!(
                    middle.applied_percent,
                    Some(if restore_enabled { 20 } else { 53 })
                );
                assert_eq!(alive.get(), 1);
                let end = engine.step(&d, Duration::from_millis(1100), || panic!(), || true);
                assert_eq!(
                    end.applied_percent,
                    Some(if restore_enabled { 35 } else { 100 })
                );
                assert_eq!(alive.get(), usize::from(monitoring || restore_enabled));
                let later = engine.step(
                    &d,
                    Duration::from_millis(2100),
                    || panic!("must not recreate"),
                    || true,
                );
                assert_eq!(later.applied_percent, end.applied_percent);
            }
        }
    }
    #[test]
    fn explicit_restore_quit_and_runtime_loss_cancel_exit_fade() {
        for action in [0, 1, 2, 3] {
            let mut engine = Engine::<Fake>::default();
            let alive = Rc::new(Cell::new(0));
            let quit = Rc::new(Cell::new(false));
            let mut d = Desired {
                enabled: true,
                percent: 0,
                ..Default::default()
            };
            engine.step(
                &d,
                Duration::ZERO,
                || {
                    alive.set(1);
                    Ok(Fake {
                        alive: alive.clone(),
                        quit: quit.clone(),
                        fail: false,
                    })
                },
                || true,
            );
            d.enabled = false;
            d.fade_ms = 3000;
            engine.step(&d, Duration::from_millis(50), || panic!(), || true);
            assert_eq!(
                engine
                    .step(&d, Duration::from_millis(1550), || panic!(), || true)
                    .applied_percent,
                Some(50)
            );
            match action {
                0 => d.fade_ms = 0,
                1 => d.quit = true,
                2 => quit.set(true),
                _ => {
                    d.enabled = true;
                    d.percent = 20;
                    d.fade_ms = 0;
                }
            }
            let r = engine.step(
                &d,
                Duration::from_millis(1600),
                || panic!("must not reconnect"),
                || true,
            );
            assert_eq!(r.applied_percent, Some(if action == 3 { 20 } else { 100 }));
            assert_eq!(alive.get(), usize::from(action == 3));
        }
    }
    #[test]
    fn wake_only_needs_no_hmd_pose_or_overlay_and_restarts_cleanly() {
        struct InputOnly {
            buttons: Rc<Cell<u64>>,
            quit: Rc<Cell<bool>>,
        }
        impl Backend for InputOnly {
            fn controllers(&self) -> Option<Vec<crate::wake::Controller>> {
                Some(vec![crate::wake::Controller {
                    id: 1,
                    buttons: self.buttons.get(),
                    axes: [(0.0, 1.0, 0.0); 5],
                }])
            }
            fn quit_requested(&self) -> Result<bool, Failure> {
                Ok(self.quit.get())
            }
            fn prepare(&mut self) -> Result<(), Failure> {
                panic!("wake detection must not create overlay")
            }
            fn resize(&self) -> Result<(), Failure> {
                panic!("no overlay")
            }
            fn apply(&self, _: u8) -> Result<(), Failure> {
                panic!("no brightness change")
            }
            fn clear_overlay(&mut self) {}
        }
        let buttons = Rc::new(Cell::new(0));
        let quit = Rc::new(Cell::new(false));
        let mut e = Engine::<InputOnly>::default();
        let mut d = Desired::default();
        d.wake.enabled = true;
        d.wake.count = 2;
        let mut run = |d: &Desired, ms| {
            e.step(
                d,
                Duration::from_millis(ms),
                || {
                    Ok(InputOnly {
                        buttons: buttons.clone(),
                        quit: quit.clone(),
                    })
                },
                || true,
            )
        };
        assert!(run(&d, 0).wake.available);
        buttons.set(1);
        assert_eq!(run(&d, 50).wake.count, 1);
        buttons.set(0);
        run(&d, 200);
        buttons.set(1);
        assert!(run(&d, 300).wake.triggered);
        quit.set(true);
        assert!(!run(&d, 350).wake.available);
        quit.set(false);
        assert_eq!(run(&d, 2350).wake.count, 0);
        d.wake.enabled = false;
        assert!(!run(&d, 2400).wake.available);
    }
    #[test]
    fn disabled_never_initializes_and_failure_never_recreates_without_retry() {
        let mut engine = Engine::<Fake>::default();
        let mut d = Desired::default();
        let result = engine.step(
            &d,
            Duration::ZERO,
            || panic!("must not initialize"),
            || true,
        );
        assert_eq!(result.applied_percent, Some(100));
        d.enabled = true;
        d.percent = 0;
        let alive = Rc::new(Cell::new(0));
        let quit = Rc::new(Cell::new(false));
        alive.set(1);
        let result = engine.step(
            &d,
            Duration::ZERO,
            || {
                Ok(Fake {
                    alive: alive.clone(),
                    quit: quit.clone(),
                    fail: true,
                })
            },
            || true,
        );
        assert_eq!(result.phase, "error");
        assert_eq!(alive.get(), 1);
        engine.step(
            &d,
            Duration::from_secs(20),
            || panic!("must not loop"),
            || true,
        );
        quit.set(true);
        assert_eq!(
            engine
                .step(&d, Duration::from_secs(21), || panic!(), || true)
                .phase,
            "waiting"
        );
        assert_eq!(alive.get(), 0);
        quit.set(false);
        let recovered = engine.step(
            &d,
            Duration::from_secs(23),
            || {
                alive.set(1);
                Ok(Fake {
                    alive: alive.clone(),
                    quit: quit.clone(),
                    fail: false,
                })
            },
            || true,
        );
        assert_eq!(recovered.applied_percent, Some(0));
        d.enabled = false;
        assert_eq!(
            engine
                .step(&d, Duration::from_secs(24), || panic!(), || true)
                .applied_percent,
            Some(100)
        );
    }
    #[test]
    fn restart_reconnects_once_and_restore_drops_session() {
        let mut engine = Engine::<Fake>::default();
        let mut d = Desired {
            enabled: true,
            percent: 10,
            ..Desired::default()
        };
        let alive = Rc::new(Cell::new(0));
        let quit = Rc::new(Cell::new(false));
        let make = || {
            alive.set(alive.get() + 1);
            Ok(Fake {
                alive: alive.clone(),
                quit: quit.clone(),
                fail: false,
            })
        };
        assert_eq!(
            engine
                .step(&d, Duration::ZERO, make, || true)
                .applied_percent,
            Some(10)
        );
        for i in 1..10 {
            engine.step(
                &d,
                Duration::from_millis(i * 20),
                || panic!("duplicate session"),
                || true,
            );
        }
        assert_eq!(alive.get(), 1);
        quit.set(true);
        assert_eq!(
            engine
                .step(&d, Duration::from_secs(1), || panic!(), || true)
                .phase,
            "waiting"
        );
        assert_eq!(alive.get(), 0);
        quit.set(false);
        assert_eq!(
            engine
                .step(&d, Duration::from_secs(3), make, || true)
                .applied_percent,
            Some(10)
        );
        d.enabled = false;
        d.percent = 100;
        d.revision += 1;
        assert_eq!(
            engine
                .step(&d, Duration::from_secs(4), || panic!(), || true)
                .applied_percent,
            Some(100)
        );
        assert_eq!(alive.get(), 0);
    }
    #[test]
    fn stale_initialization_is_never_applied() {
        let mut engine = Engine::<Fake>::default();
        let d = Desired {
            enabled: true,
            percent: 0,
            ..Desired::default()
        };
        let alive = Rc::new(Cell::new(1));
        let r = engine.step(
            &d,
            Duration::ZERO,
            || {
                Ok(Fake {
                    alive,
                    quit: Rc::new(Cell::new(false)),
                    fail: true,
                })
            },
            || false,
        );
        assert_ne!(r.applied_percent, Some(0));
        assert!(r.error.is_none());
    }
    #[test]
    fn monitoring_keeps_one_session_without_creating_overlay_and_restore_cancels_fade() {
        use std::cell::RefCell;
        struct Monitor {
            applied: Rc<RefCell<Vec<u8>>>,
            created: Rc<Cell<u32>>,
            prepared: bool,
        }
        impl Backend for Monitor {
            fn quit_requested(&self) -> Result<bool, Failure> {
                Ok(false)
            }
            fn sample(&self) -> Option<Sample> {
                Some(Sample {
                    position: [0.; 3],
                    quaternion: [1., 0., 0., 0.],
                    valid: true,
                    activity: false,
                    controllers_available: true,
                    presence_available: true,
                })
            }
            fn prepare(&mut self) -> Result<(), Failure> {
                if !self.prepared {
                    self.created.set(self.created.get() + 1);
                    self.prepared = true;
                }
                Ok(())
            }
            fn resize(&self) -> Result<(), Failure> {
                Ok(())
            }
            fn apply(&self, p: u8) -> Result<(), Failure> {
                self.applied.borrow_mut().push(p);
                Ok(())
            }
            fn clear_overlay(&mut self) {
                self.prepared = false;
            }
        }
        let applied = Rc::new(RefCell::new(Vec::new()));
        let created = Rc::new(Cell::new(0));
        let mut e = Engine::default();
        let mut d = Desired::default();
        d.detector.enabled = true;
        d.detector.generation = 1;
        let r = e.step(
            &d,
            Duration::ZERO,
            || {
                Ok(Monitor {
                    applied: applied.clone(),
                    created: created.clone(),
                    prepared: false,
                })
            },
            || true,
        );
        assert!(r.detection.valid);
        assert_eq!(created.get(), 0);
        assert!(applied.borrow().is_empty());
        d.enabled = true;
        d.percent = 0;
        d.fade_ms = 3000;
        d.revision = 1;
        e.step(
            &d,
            Duration::from_secs(1),
            || panic!("second session"),
            || true,
        );
        e.step(&d, Duration::from_secs(2), || panic!(), || true);
        assert!(applied.borrow().last().unwrap() > &0);
        assert_eq!(created.get(), 1);
        d.enabled = false;
        d.percent = 100;
        d.fade_ms = 0;
        d.revision = 2;
        let r = e.step(&d, Duration::from_millis(2050), || panic!(), || true);
        assert_eq!(r.applied_percent, Some(100));
        assert!(r.detection.valid);
        let count = applied.borrow().len();
        e.step(&d, Duration::from_secs(5), || panic!(), || true);
        assert_eq!(count, applied.borrow().len());
        assert_eq!(created.get(), 1);
    }
}
