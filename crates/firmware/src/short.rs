//! A charging port whose output can't stay up.
//!
//! The output switch's driver takes its supply from the converter. A short pulls that below
//! the voltage where the driver can reset. The driver opens the switch, the converter
//! recovers and the driver closes the switch into the short again, thousands of times a
//! second, heating the MOSFETs on every closure. The converter never holds its output low
//! for long enough to report a short. Open the switch from the ADC readings instead.

/// The LM74502 can reset at 3.1 V. Nothing charges below this.
pub const FLOOR_MV: u16 = 3500;
/// Low readings a millisecond apart that open a running port. A reading at or above the
/// floor takes one back, so ripple over the floor can't hide a switch that keeps closing.
const READINGS: u8 = 3;
/// The readings also have to span this long, in case two come close together.
const RUN_US: u64 = 1500;
/// The driver's charge pump took up to 2 ms to close the switch on 1.0.0.
const START_US: u64 = 10_000;
/// A capacitor charging through the converter's current limit keeps its allowance while
/// each interval gains this much. With 6 such gains under the floor, a start lasts 70 ms at
/// most.
const GAIN_MV: u16 = 500;

/// Why the switch opened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Trip {
    /// How long the output had read low.
    pub low_us: u64,
    /// The output never passed [`FLOOR_MV`] after the switch closed.
    pub starting: bool,
}

/// One closure of a port's charging switch.
#[derive(Clone, Copy, Debug)]
pub struct Watch {
    /// The starting allowance, until this time.
    start: Option<Start>,
    /// Low readings, less the readings at or above the floor since.
    low: u8,
    low_since: u64,
    risen: bool,
}

#[derive(Clone, Copy, Debug)]
struct Start {
    until: u64,
    best_mv: u16,
}

impl Default for Watch {
    fn default() -> Self {
        Self::IDLE
    }
}

impl Watch {
    /// A switch that is open, or closed with no starting allowance.
    pub const IDLE: Self = Self {
        start: None,
        low: 0,
        low_since: 0,
        risen: false,
    };

    /// Call as the switch closes.
    pub fn closing(now_us: u64) -> Self {
        Self {
            start: Some(Start {
                until: now_us + START_US,
                best_mv: 0,
            }),
            ..Self::IDLE
        }
    }

    /// Take a reading with the switch closed. A failed conversion counts as low, since it
    /// can't show the output is up. A switch that closed without [`Self::closing`] has no
    /// starting allowance.
    pub fn take(&mut self, now_us: u64, mv: Option<u16>) -> Option<Trip> {
        if self.start.is_some_and(|start| now_us >= start.until) {
            self.start = None;
        }
        if mv.is_some_and(|mv| mv >= FLOOR_MV) {
            self.low = self.low.saturating_sub(1);
            self.risen = true;
            return None;
        }
        if self.low == 0 {
            self.low_since = now_us;
        }
        self.low = (self.low + 1).min(READINGS);
        if let Some(start) = &mut self.start {
            if let Some(mv) = mv
                && mv >= start.best_mv.saturating_add(GAIN_MV)
            {
                start.best_mv = mv;
                start.until = now_us + START_US;
            }
            return None;
        }
        let low_us = now_us - self.low_since;
        (self.low == READINGS && low_us >= RUN_US).then_some(Trip {
            low_us,
            starting: !self.risen,
        })
    }

    /// The output last read low outside its starting allowance, so a fault now mustn't be
    /// retried.
    pub fn suspect(&self) -> bool {
        self.start.is_none() && self.low > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: Option<u16> = Some(5000);
    const SHORT: Option<u16> = Some(90);

    /// Read a closed port every `step` µs and return when it tripped.
    fn trip_at(
        watch: &mut Watch,
        from: u64,
        step: u64,
        reading: impl Fn(u64) -> Option<u16>,
    ) -> Option<(u64, Trip)> {
        (from..from + 400_000)
            .step_by(step as usize)
            .find_map(|now| watch.take(now, reading(now)).map(|trip| (now, trip)))
    }

    fn running() -> Watch {
        let mut watch = Watch::closing(0);
        assert_eq!(trip_at(&mut watch, 1000, 1000, |_| UP), None);
        watch
    }

    #[test]
    fn a_running_port_opens_on_its_third_low_reading() {
        let mut watch = running();
        let shorted = 500_000;
        let (at, trip) = trip_at(&mut watch, shorted, 1000, |_| SHORT).unwrap();
        assert_eq!(at - shorted, 2000);
        assert_eq!(
            trip,
            Trip {
                low_us: 2000,
                starting: false
            }
        );
    }

    #[test]
    fn readings_that_come_late_still_need_three() {
        // The sampling loop was held up for 5 ms between readings.
        let mut watch = running();
        let (at, trip) = trip_at(&mut watch, 500_000, 6000, |_| SHORT).unwrap();
        assert_eq!(at, 512_000);
        assert_eq!(trip.low_us, 12_000);
    }

    #[test]
    fn readings_closer_than_a_millisecond_wait_out_the_time() {
        let mut watch = running();
        let (at, _) = trip_at(&mut watch, 500_000, 400, |_| SHORT).unwrap();
        assert_eq!(at, 501_600);
    }

    #[test]
    fn a_failed_conversion_counts_as_low() {
        let mut watch = running();
        let (at, trip) = trip_at(&mut watch, 500_000, 1000, |_| None).unwrap();
        assert_eq!((at, trip.starting), (502_000, false));
        // One or two failures between good readings change nothing.
        let mut watch = running();
        let glitches = |now: u64| if (now / 1000) % 4 < 2 { None } else { UP };
        assert_eq!(trip_at(&mut watch, 500_000, 1000, glitches), None);
    }

    #[test]
    fn a_dip_shorter_than_three_readings_changes_nothing() {
        let mut watch = running();
        for now in [500_000, 501_000] {
            assert_eq!(watch.take(now, SHORT), None);
        }
        assert_eq!(trip_at(&mut watch, 502_000, 1000, |_| UP), None);
    }

    #[test]
    fn ripple_over_the_floor_only_delays_a_switch_that_keeps_closing() {
        // Every third reading lands on a peak, so no 3 low readings are consecutive.
        let mut watch = running();
        let ripple = |now: u64| Some(if (now / 1000) % 3 == 0 { 4200 } else { 2400 });
        let (at, _) = trip_at(&mut watch, 499_000, 1000, ripple).unwrap();
        assert_eq!(at, 503_000);
    }

    #[test]
    fn a_low_reading_is_suspect_only_outside_the_allowance() {
        let mut watch = running();
        assert!(!watch.suspect());
        watch.take(500_000, SHORT);
        assert!(watch.suspect());
        watch.take(501_000, UP);
        assert!(!watch.suspect());

        let mut watch = Watch::closing(0);
        watch.take(1000, SHORT);
        assert!(!watch.suspect());
    }

    #[test]
    fn a_start_into_a_short_opens_when_its_allowance_ends() {
        let mut watch = Watch::closing(0);
        let (at, trip) = trip_at(&mut watch, 300, 1000, |_| SHORT).unwrap();
        assert_eq!(at, 10_300);
        assert!(trip.starting);
        assert_eq!(trip.low_us, 10_000);
    }

    #[test]
    fn a_start_with_no_readings_opens_too() {
        let mut watch = Watch::closing(0);
        let (at, trip) = trip_at(&mut watch, 300, 1000, |_| None).unwrap();
        assert_eq!((at, trip.starting), (10_300, true));
    }

    #[test]
    fn the_driver_has_its_allowance_to_close_the_switch() {
        // Host power held 5 V until the switch changed over, then the output dipped while
        // the driver started.
        let mut watch = Watch::closing(0);
        let dip = |now: u64| {
            Some(if (500..4000).contains(&now) {
                3420
            } else {
                5100
            })
        };
        assert_eq!(trip_at(&mut watch, 100, 200, dip), None);
        // A cold start reads zero until the switch closes.
        let mut watch = Watch::closing(0);
        let cold = |now: u64| Some(if now < 6000 { 60 } else { 5100 });
        assert_eq!(trip_at(&mut watch, 100, 1000, cold), None);
    }

    #[test]
    fn a_short_just_after_the_start_waits_for_the_allowance() {
        let mut watch = Watch::closing(0);
        let reading = |now: u64| if now < 3000 { UP } else { SHORT };
        let (at, trip) = trip_at(&mut watch, 0, 1000, reading).unwrap();
        assert_eq!(at, 10_000);
        assert!(!trip.starting);
    }

    #[test]
    fn a_charging_capacitor_keeps_its_allowance_while_it_gains() {
        // 100 mA into 1000 µF gains 100 mV a millisecond and passes the floor after 35 ms.
        let mut watch = Watch::closing(0);
        let charging = |now: u64| Some((now / 10).min(5000) as u16);
        assert_eq!(trip_at(&mut watch, 0, 1000, charging), None);
        // It stalls at 2 V, on a load that takes all the current.
        let mut watch = Watch::closing(0);
        let stalled = |now: u64| Some((now / 10).min(2000) as u16);
        let (at, trip) = trip_at(&mut watch, 0, 1000, stalled).unwrap();
        assert_eq!(at, 30_000);
        assert!(trip.starting);
    }

    #[test]
    fn no_start_outlasts_its_gains() {
        // 10 mV a millisecond would take 350 ms.
        let mut watch = Watch::closing(0);
        let slow = |now: u64| Some((now / 100) as u16);
        let (at, _) = trip_at(&mut watch, 0, 1000, slow).unwrap();
        assert_eq!(at, START_US);
        // Each gain comes as late as it can.
        let mut watch = Watch::closing(0);
        let late = |now: u64| Some((now / 9000 * 500).min(3000) as u16);
        let (at, _) = trip_at(&mut watch, 0, 1000, late).unwrap();
        assert_eq!(at, 64_000);
    }

    #[test]
    fn a_switch_that_closed_unannounced_has_no_allowance() {
        let mut watch = Watch::default();
        let (at, trip) = trip_at(&mut watch, 0, 1000, |_| SHORT).unwrap();
        assert_eq!(at, 2000);
        assert!(trip.starting);
    }
}
