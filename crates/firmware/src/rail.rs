//! The 5 V rail that every host-powered port shares, behind one AP22653 current limiter.
//!
//! The limiter drops the shared voltage under load. Shed one port at a time so
//! the others can stay attached.

use iasis_protocol::Supply;

use crate::{power::PRESENCE_MV, request::VACANT_MS};

/// USB Type-C Table 4-3 lets a 5 V sink detach at this voltage. Overloaded Apple devices held
/// the rail above it, at 3.9 to 4.3 V. A short pulls its port below.
const COLLAPSED_MV: u16 = 3670;
/// How far below the rail a port can read without a fault of its own. After blocking reverse
/// current, its eFuse can wait until VBUS is 125 mV below the rail to reconnect (VFWDTH). The
/// rest covers reading error and the drop across the eFuse.
const SPREAD_MV: u16 = 200;
/// Give the rail the same recovery interval after each port switches off.
const SHED_MS: u64 = 20;
/// Allow the AP22653 up to 20 ms (tBLANK) to signal current limiting before
/// classifying a low reading as a port fault.
const HOST_MS: u64 = 30;
/// Initial retry delay once the rail is stable.
const RETRY_MS: u64 = 1000;
/// An overload during this window switches retries to the longer interval.
const SETTLE_MS: u64 = 30_000;

fn tolerance_us(supply: Supply) -> u64 {
    match supply {
        Supply::HostPresence => HOST_MS * 1000,
        Supply::External | Supply::Off => 20_000,
    }
}

/// How long one attachment's VBUS has been out of range, in microseconds.
#[derive(Clone, Copy, Default)]
pub struct OutOfRange {
    since: Option<u64>,
}

impl OutOfRange {
    /// Return whether the port is at fault. A reading the rail explains starts the time
    /// again.
    pub fn take(&mut self, now_us: u64, supply: Supply, in_range: bool, rail_low: bool) -> bool {
        if in_range {
            self.since = None;
            return false;
        }
        if rail_low {
            self.since = Some(now_us);
            return false;
        }
        now_us - *self.since.get_or_insert(now_us) >= tolerance_us(supply)
    }

    pub fn due(&self, supply: Supply) -> Option<u64> {
        self.since.map(|since| since + tolerance_us(supply))
    }
}

#[derive(Clone, Copy, Default)]
pub struct Load {
    /// The port's host switch is on.
    pub on: bool,
    /// The port has a device, with or without power.
    pub present: bool,
    pub vbus_mv: Option<u16>,
    /// The port's own eFuse is limiting its current or blocking reverse current, so VBUS
    /// isn't the rail's voltage.
    pub limited: bool,
    /// Shed this load last and defer retries while it is powered.
    pub protected: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    /// Switch this port off and leave it waiting for power.
    Shed { port: usize, rail_mv: u16 },
    /// Let this waiting port start again.
    Retry(usize),
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Place {
    #[default]
    Clear,
    Waiting(u64),
    Retrying(u64),
}

/// Times are hub uptime in milliseconds.
#[derive(Clone, Copy, Default)]
pub struct HostRail {
    on_since: [Option<u64>; 5],
    /// When a port last left the rail.
    left_at: Option<u64>,
    low_since: Option<u64>,
    /// When the limiter had last held the rail low for long enough to shed a port.
    overloaded_at: Option<u64>,
    absent_since: [Option<u64>; 5],
    places: [Place; 5],
    /// The rail was overloaded while a port was trying again. This lasts until the shortage
    /// ends.
    retry_failed: bool,
}

impl HostRail {
    /// Take one reading of the limiter's fault output and every port.
    pub fn take(&mut self, now: u64, limiting: bool, loads: [Load; 5]) -> Option<Change> {
        for (port, load) in loads.iter().enumerate() {
            if self.on_since[port].is_some() && !load.on {
                self.left_at = Some(now);
            }
            let on_since = self.on_since[port].unwrap_or(now);
            self.on_since[port] = load.on.then_some(on_since);
            let absent_since = self.absent_since[port].unwrap_or(now);
            self.absent_since[port] = (!load.present).then_some(absent_since);
            // Losing power can restart a device, which can let go of CC for a moment.
            if !load.present && now - absent_since >= VACANT_MS {
                self.places[port] = Place::Clear;
            }
        }
        self.shed(now, limiting, &loads)
            .or_else(|| self.retry(now, limiting, &loads))
    }

    fn shed(&mut self, now: u64, limiting: bool, loads: &[Load; 5]) -> Option<Change> {
        let on = || loads.iter().filter(|load| load.on);
        let readings = || on().filter_map(|load| load.vbus_mv);
        let rail_mv = on()
            .filter(|load| !load.limited)
            .filter_map(|load| load.vbus_mv)
            .max()
            .or_else(|| readings().max())
            // A port further below the rail than this is low by itself.
            .filter(|rail| {
                readings().any(|mv| mv < *PRESENCE_MV.start() && mv + SPREAD_MV >= *rail)
            });
        let Some(rail_mv) = rail_mv else {
            self.low_since = None;
            return None;
        };
        let low_since = *self.low_since.get_or_insert(now);
        if !limiting || now - low_since < SHED_MS {
            return None;
        }
        self.overloaded_at = Some(now);
        // The rail may be about to recover without the last port to leave. A collapsed port
        // faults by itself, which can also be enough.
        let recovering = self.left_at.is_some_and(|at| now - at < SHED_MS);
        if recovering || readings().any(|mv| mv < COLLAPSED_MV) {
            return None;
        }
        let port = (0..5)
            .filter(|&port| loads[port].on)
            .max_by_key(|&port| (!loads[port].protected, self.on_since[port]))?;
        let retrying = |place: &Place| matches!(place, Place::Retrying(_));
        self.retry_failed = self.places.iter().any(retrying) || (self.retry_failed && self.short());
        self.places[port] = Place::Waiting(now);
        Some(Change::Shed { port, rail_mv })
    }

    fn retry(&mut self, now: u64, limiting: bool, loads: &[Load; 5]) -> Option<Change> {
        for place in &mut self.places {
            if let Place::Retrying(at) = *place
                && now - at >= SETTLE_MS
            {
                *place = Place::Clear;
            }
        }
        let last = self.places.iter().filter_map(Place::at).max()?;
        let busy = limiting
            || self.low_since.is_some()
            || loads.iter().any(|load| load.on && load.protected);
        let wait = if self.retry_failed {
            SETTLE_MS
        } else {
            RETRY_MS
        };
        if busy || now - last < wait {
            return None;
        }
        let port = (0..5)
            .filter(|&port| self.waiting(port))
            .min_by_key(|&port| self.places[port].at())?;
        self.places[port] = Place::Retrying(now);
        Some(Change::Retry(port))
    }

    /// Whether an overload explains a port's low reading. The next port to give way, or the
    /// last one that did, lets it recover.
    pub fn explains(&self, now: u64, vbus_mv: Option<u16>) -> bool {
        vbus_mv.is_some_and(|mv| (COLLAPSED_MV..*PRESENCE_MV.start()).contains(&mv))
            && self.overloaded_at.is_some_and(|at| now - at < HOST_MS)
    }

    /// The rail has no room for this port yet. External power doesn't wait for it.
    pub fn waiting(&self, port: usize) -> bool {
        matches!(self.places[port], Place::Waiting(_))
    }

    /// The rail hasn't carried every device yet. This lasts through each retry.
    pub fn short(&self) -> bool {
        self.places.iter().any(|place| *place != Place::Clear)
    }

    /// Stop holding this port back.
    pub fn forget(&mut self, port: usize) {
        self.places[port] = Place::Clear;
    }

    /// The hub's supply has changed, so any port can start.
    pub fn reset(&mut self) {
        self.places = Default::default();
    }
}

impl Place {
    fn at(&self) -> Option<u64> {
        match *self {
            Self::Clear => None,
            Self::Waiting(at) | Self::Retrying(at) => Some(at),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::power::holds;
    use std::vec::Vec;

    const RAIL: u16 = 5070;

    /// Five M2 MacBook Airs overloading the 550 mA limit, about 110 ms after their ports
    /// turned on together. Times are hub uptime in milliseconds.
    struct Capture {
        /// When each port turned on.
        on: [u64; 5],
        /// When each port's fault pin cleared, if it asserted as the rail fell. Those ports
        /// fall more slowly until they meet the rail.
        pins_clear: [u64; 5],
        /// The limiter's fault output was low by this log entry.
        limiting: u64,
        /// The last steady reading of ports 1 to 5, then every low one until a port faulted.
        readings: &'static [(u64, [u16; 5])],
    }

    /// The Display Hub's own readings from 1 December 2026. Each time, it logged all five
    /// ports as VBUS out of range. The rail recovered once only port 5 was on. All five then
    /// restarted together and ran for 256, 2.9 and 2.9 s without another overload.
    const CAPTURES: [Capture; 3] = [
        Capture {
            on: [345_143, 345_145, 345_147, 345_148, 345_150],
            pins_clear: [0, 345_263, 345_263, 0, 345_256],
            limiting: 345_271,
            readings: &[
                (345_254, [5077, 5067, 5057, 5077, 5067]),
                (345_255, [4030, 4873, 4825, 4011, 4118]),
                (345_256, [4021, 4602, 4583, 4011, 4011]),
                (345_258, [4011, 4360, 4370, 4011, 4001]),
                (345_259, [4021, 4166, 4137, 4001, 4001]),
                (345_260, [3992, 3972, 3933, 4001, 3992]),
                (345_263, [4030, 4001, 4011, 4001, 4001]),
                (345_264, [4021, 4011, 4011, 4001, 3992]),
                (345_265, [4021, 4021, 4021, 4001, 3992]),
                (345_266, [3992, 4001, 4011, 4001, 4001]),
                (345_267, [4001, 4001, 3992, 4001, 3992]),
                (345_268, [3982, 4001, 3992, 4001, 4001]),
                (345_270, [4001, 4021, 4021, 4011, 4001]),
                (345_271, [4011, 4001, 4011, 3992, 3982]),
                (345_272, [4021, 4011, 4011, 4001, 4001]),
                (345_275, [4030, 4001, 4001, 4001, 4001]),
            ],
        },
        Capture {
            on: [1_993_945, 1_993_948, 1_993_949, 1_993_951, 1_993_953],
            pins_clear: [0, 1_994_063, 1_994_063, 0, 0],
            limiting: 1_994_066,
            readings: &[
                (1_994_058, [5028, 5038, 5028, 5009, 5038]),
                (1_994_059, [4030, 4767, 4718, 4011, 3992]),
                (1_994_060, [4021, 4466, 4457, 4001, 4011]),
                (1_994_061, [3992, 4244, 4214, 4011, 4001]),
                (1_994_062, [4001, 4021, 4011, 4001, 4001]),
                (1_994_063, [4011, 4011, 4030, 4001, 4001]),
                (1_994_064, [3992, 4011, 4011, 4001, 4011]),
                (1_994_066, [4011, 4011, 4021, 4001, 4001]),
                (1_994_067, [4021, 4011, 3992, 4001, 4011]),
                (1_994_070, [3972, 4001, 4021, 4011, 4001]),
                (1_994_071, [4030, 4021, 4011, 4001, 4011]),
                (1_994_072, [4011, 4001, 4001, 4001, 3992]),
                (1_994_073, [4030, 4030, 4050, 4011, 4011]),
                (1_994_074, [4011, 4011, 4011, 4001, 4001]),
                (1_994_075, [4011, 4021, 4001, 4001, 4001]),
                (1_994_076, [4011, 4011, 4011, 4001, 4001]),
                (1_994_078, [4001, 4021, 4011, 4001, 4001]),
                (1_994_079, [3982, 4011, 3992, 4001, 4001]),
            ],
        },
        Capture {
            on: [2_004_769, 2_004_771, 2_004_773, 2_004_775, 2_004_777],
            pins_clear: [0, 2_004_887, 2_004_887, 0, 0],
            limiting: 2_004_891,
            readings: &[
                (2_004_881, [5038, 5067, 5077, 5038, 5057]),
                (2_004_883, [4011, 4660, 4602, 4011, 3963]),
                (2_004_884, [4001, 4379, 4370, 4001, 4001]),
                (2_004_886, [4011, 4089, 4059, 4001, 3992]),
                (2_004_887, [3992, 4030, 4021, 4011, 4001]),
                (2_004_888, [4021, 4011, 4011, 4001, 4001]),
                (2_004_889, [4001, 4011, 4021, 4011, 4001]),
                (2_004_891, [4011, 4011, 4021, 4001, 4001]),
                (2_004_892, [3992, 4001, 4021, 4001, 4001]),
                (2_004_894, [3992, 4021, 4021, 4001, 4001]),
                (2_004_895, [3992, 4011, 4011, 4001, 3992]),
                (2_004_897, [4030, 4021, 4011, 4001, 4011]),
                (2_004_898, [4021, 4011, 3992, 4001, 4001]),
                (2_004_900, [4021, 4021, 4021, 4001, 4001]),
                (2_004_901, [3992, 4011, 4001, 4001, 4001]),
                (2_004_903, [3982, 4011, 3992, 4011, 4001]),
            ],
        },
    ];

    const NO_FAULTS: [Option<u64>; 5] = [None; 5];

    fn shed(port: usize, rail_mv: u16) -> Change {
        Change::Shed { port, rail_mv }
    }

    /// The rail and its ports, as `sample_rail` and `supervise` run them.
    #[derive(Default)]
    struct Hub {
        rail: HostRail,
        ports: [OutOfRange; 5],
        on: [bool; 5],
        absent: [bool; 5],
        limited: [bool; 5],
        protected: [bool; 5],
        vbus: [u16; 5],
        /// When each port first faulted.
        faults: [Option<u64>; 5],
    }

    impl Hub {
        /// Turn these ports on a millisecond apart, the last one at 1000.
        fn started(order: &[usize]) -> Self {
            let mut hub = Self::default();
            for (index, &port) in order.iter().enumerate() {
                hub.on[port] = true;
                let at = 1001 - (order.len() - index) as u64;
                assert_eq!(hub.read(at, false, [RAIL; 5]), None);
            }
            hub
        }

        fn read(&mut self, now: u64, limiting: bool, vbus: [u16; 5]) -> Option<Change> {
            // A port's own timer can run out between readings.
            for port in 0..5 {
                let due = self.ports[port].due(Supply::HostPresence);
                if let Some(due) = due.filter(|due| *due < now * 1000) {
                    self.judge(port, due);
                }
            }
            let before = core::mem::replace(&mut self.vbus, vbus);
            let loads = core::array::from_fn(|port| Load {
                on: self.on[port],
                present: !self.absent[port],
                vbus_mv: Some(vbus[port]),
                limited: self.limited[port],
                protected: self.protected[port],
            });
            let change = self.rail.take(now, limiting, loads);
            if let Some(Change::Shed { port, .. }) = change {
                assert!(self.on[port]);
                self.on[port] = false;
                self.ports[port] = OutOfRange::default();
            }
            // A reading wakes a port only when it moves in or out of range.
            let in_range = |mv| holds(Supply::HostPresence, 5000, Some(mv));
            for port in 0..5 {
                let due = self.ports[port].due(Supply::HostPresence) == Some(now * 1000);
                if due || in_range(before[port]) != in_range(vbus[port]) {
                    self.judge(port, now * 1000);
                }
            }
            change
        }

        fn judge(&mut self, port: usize, now_us: u64) {
            let mv = Some(self.vbus[port]);
            if self.on[port] {
                let now = now_us / 1000;
                let supply = Supply::HostPresence;
                let in_range = holds(supply, 5000, mv);
                let rail_low = self.rail.explains(now, mv);
                if self.ports[port].take(now_us, supply, in_range, rail_low) {
                    self.faults[port].get_or_insert(now);
                }
            }
        }

        /// Read every port at this voltage each millisecond. Return each change and when it
        /// happened.
        fn hold(&mut self, from: u64, to: u64, limiting: bool, vbus: u16) -> Vec<(u64, Change)> {
            (from..to)
                .filter_map(|now| Some((now, self.read(now, limiting, [vbus; 5])?)))
                .collect()
        }

        fn loaded(&self) -> usize {
            self.on.iter().filter(|on| **on).count()
        }
    }

    #[test]
    fn five_macs_on_an_overloaded_rail_shed_the_newest_and_fault_none() {
        for capture in CAPTURES {
            let mut hub = Hub::default();
            for (port, at) in capture.on.into_iter().enumerate() {
                hub.on[port] = true;
                assert_eq!(hub.read(at, false, [RAIL; 5]), None);
            }
            let low_from = capture.readings[1].0;
            let mut changes = Vec::new();
            for &(now, vbus) in capture.readings {
                hub.limited = capture
                    .pins_clear
                    .map(|clear| (low_from..clear).contains(&now));
                changes.extend(hub.read(now, now >= capture.limiting, vbus));
            }
            let (end, last) = capture.readings[capture.readings.len() - 1];
            for now in end + 1..end + 200 {
                let low = hub.loaded() > 1;
                let vbus = if low { 4020 } else { RAIL };
                changes.extend(hub.read(now, low, [vbus; 5]));
                assert!(!low || now < end + 85);
            }
            let rail_mv = last.into_iter().max().unwrap();
            assert_eq!(
                changes,
                [
                    shed(4, rail_mv),
                    shed(3, 4020),
                    shed(2, 4020),
                    shed(1, 4020)
                ]
            );
            assert_eq!(
                [0, 1, 2, 3, 4].map(|port| hub.rail.waiting(port)),
                [false, true, true, true, true]
            );
            assert!(hub.rail.short());

            for now in end + 200..end + 5000 {
                if let Some(change) = hub.read(now, false, [RAIL; 5]) {
                    let Change::Retry(port) = change else {
                        panic!("{change:?}");
                    };
                    hub.on[port] = true;
                }
            }
            assert_eq!(hub.on, [true; 5]);
            assert_eq!(hub.faults, NO_FAULTS);
        }
    }

    #[test]
    fn a_limiter_flag_at_its_slowest_still_comes_before_a_port_fault() {
        // tBLANK is 2 to 20 ms, and readings have been up to 4 ms apart. This flag just misses
        // the reading at 20 ms.
        let mut hub = Hub::started(&[0, 1, 2]);
        for now in (1100..1200).step_by(4) {
            let low = hub.loaded() > 2;
            hub.read(now, low && now > 1120, [if low { 4020 } else { RAIL }; 5]);
        }
        assert_eq!(hub.faults, NO_FAULTS);
        assert_eq!(hub.on, [true, true, false, false, false]);
    }

    #[test]
    fn an_idle_device_holding_its_own_port_up_does_not_hide_the_rail() {
        // A PD sink can have 100 µF (cSnkBulkPd). The port's own 0.3 mA of leakage drains that
        // by 3 mV a millisecond.
        let mut hub = Hub::started(&[2, 0, 1]);
        let mut changes = Vec::new();
        for now in 1100..1200 {
            let low = hub.on[1];
            let idle = if low {
                RAIL - 3 * (now - 1100) as u16
            } else {
                RAIL
            };
            hub.limited[0] = low;
            let rail = if low { 4020 } else { RAIL };
            changes.extend(hub.read(now, low && now >= 1106, [idle, rail, rail, 0, 0]));
        }
        assert_eq!(changes, [shed(1, 4020)]);
        assert_eq!(hub.faults, NO_FAULTS);
    }

    #[test]
    fn a_port_blocking_reverse_current_is_not_at_fault() {
        // Its VBUS falls until its eFuse reconnects, up to 125 mV below the rail. Reading
        // error can add to that. The other ports stay in range.
        let mut hub = Hub::started(&[2, 1, 0]);
        hub.limited[1] = true;
        for now in 1100..1140 {
            let blocked = 4360 - (now - 1100) as u16;
            hub.read(now, hub.on[0], [4470, blocked, 4465, 0, 0]);
        }
        assert_eq!(hub.faults, NO_FAULTS);
        assert_eq!(hub.on, [false, true, true, false, false]);
    }

    #[test]
    fn ports_reading_either_side_of_the_range_share_one_low_rail() {
        // The limiter settles at 4.4 V, and each port reads it slightly differently.
        let mut hub = Hub::started(&[0, 2, 1]);
        for now in 1100..1120 {
            let hover = if now % 2 == 0 { 4390 } else { 4410 };
            assert_eq!(hub.read(now, true, [4385, hover, 4425, 0, 0]), None);
        }
        let change = hub.read(1120, true, [4385, 4410, 4425, 0, 0]);
        assert_eq!(change, Some(shed(1, 4425)));
        assert!(hub.hold(1121, 1200, false, RAIL).is_empty());
        assert_eq!(hub.faults, NO_FAULTS);

        // This one is too far below the others for the rail to be the cause.
        let mut hub = Hub::started(&[0, 1]);
        for now in 1100..1140 {
            assert_eq!(hub.read(now, true, [4200, 4450, 0, 0, 0]), None);
        }
        assert_eq!(hub.faults, [Some(1130), None, None, None, None]);
    }

    #[test]
    fn a_voltage_dip_has_a_deadline_even_without_another_sample() {
        for (supply, tolerance) in [(Supply::External, 20_000), (Supply::HostPresence, 30_000)] {
            let mut voltage = OutOfRange::default();
            assert!(!voltage.take(0, supply, false, false));
            assert_eq!(voltage.due(supply), Some(tolerance));
            assert!(!voltage.take(tolerance - 1, supply, true, false));
            assert_eq!(voltage.due(supply), None);

            assert!(!voltage.take(tolerance, supply, false, false));
            let due = voltage.due(supply).unwrap();
            assert_eq!(due, tolerance * 2);
            assert!(!voltage.take(due - 1, supply, false, false));
            assert!(voltage.take(due, supply, false, false));
        }
    }

    #[test]
    fn a_brief_sag_changes_nothing() {
        // At 08:46:08 the same Macs recovered by themselves within 20 ms.
        let mut hub = Hub::started(&[0, 1, 2, 3, 4]);
        assert!(hub.hold(1100, 1120, true, 4020).is_empty());
        assert!(hub.hold(1120, 1200, true, RAIL).is_empty());
        assert_eq!(hub.faults, NO_FAULTS);
        assert!(!hub.rail.short());
    }

    #[test]
    fn a_port_low_by_itself_still_faults() {
        // An iPad 9 pulled its port to 4.07 V with its fault pin asserted and the shared
        // limiter's count at zero.
        for (limiting, limited) in [(false, true), (false, false), (true, true), (true, false)] {
            let mut hub = Hub::started(&[1, 0]);
            hub.limited[0] = limited;
            for now in 1100..1160 {
                assert_eq!(hub.read(now, limiting, [4069, RAIL, 0, 0, 0]), None);
            }
            assert_eq!(hub.faults, [Some(1130), None, None, None, None]);
            assert!(!hub.rail.short());
        }

        // Alone, only the flag says whether its own limit or the rail's is holding it down.
        for limited in [false, true] {
            let mut alone = Hub::started(&[0]);
            alone.limited[0] = limited;
            assert!(alone.hold(1100, 1140, false, 4069).is_empty());
            assert_eq!(alone.faults[0], Some(1130));
            assert!(!alone.rail.short());
        }
    }

    #[test]
    fn one_device_the_limit_cannot_carry_waits_and_tries_again() {
        // On the 550 mA limit, its own eFuse can be close to limiting too.
        for limited in [false, true] {
            let mut hub = Hub::started(&[2]);
            hub.limited[2] = limited;
            assert_eq!(hub.hold(1100, 1140, true, 4020), [(1120, shed(2, 4020))]);
            assert_eq!(hub.faults, NO_FAULTS);
            assert!(hub.rail.waiting(2));
            hub.limited[2] = false;
            assert_eq!(hub.hold(1140, 2200, false, 0), [(2120, Change::Retry(2))]);
            // Its inrush asserts the flag, but the rail hasn't been low for long.
            hub.on[2] = true;
            for (now, vbus) in (2400..).zip([0, 1200, 2400, 3700, 4100, 4300]) {
                assert_eq!(hub.read(now, true, [vbus; 5]), None);
            }
            assert!(hub.hold(2406, 2450, true, RAIL).is_empty());
        }
    }

    #[test]
    fn a_port_leaving_a_low_rail_does_not_leave_the_others_to_fault() {
        for left in 1101..1120 {
            let mut hub = Hub::started(&[3, 0, 1, 2, 4]);
            let mut changes = hub.hold(1100, left, true, 4250);
            hub.on[4] = false;
            changes.extend(hub.hold(left, 1160, true, 4250));
            // The rail gets 20 ms to recover before another port goes.
            assert_eq!(changes[0], (left + 20, shed(2, 4250)));
            assert_eq!(hub.faults, NO_FAULTS);
        }
    }

    #[test]
    fn a_shorted_port_faults_before_a_healthy_one_is_shed() {
        let mut hub = Hub::started(&[2, 0, 1]);
        for now in 1100..1136 {
            assert_eq!(hub.read(now, true, [4200, 4200, 300, 0, 0]), None);
        }
        assert_eq!(hub.faults, [None, None, Some(1130), None, None]);
        // The rail took 1 to 4 ms to recover in the capture, and the flag takes up to 20 ms.
        hub.on[2] = false;
        assert!(hub.hold(1136, 1140, true, 4200).is_empty());
        assert!(hub.hold(1140, 1160, true, RAIL).is_empty());

        // A short that takes the rail down leaves nothing to tell the ports apart.
        let mut hub = Hub::started(&[0, 1]);
        assert!(hub.hold(1100, 1140, true, 300).is_empty());
        assert_eq!(hub.faults[..2], [Some(1130); 2]);
    }

    #[test]
    fn a_port_still_low_once_the_rail_recovers_faults() {
        let mut hub = Hub::started(&[0, 2, 1]);
        assert_eq!(hub.hold(1100, 1121, true, 4020), [(1120, shed(1, 4020))]);
        for now in 1121..1200 {
            assert_eq!(hub.read(now, false, [RAIL, 0, 4100, 0, 0]), None);
        }
        // Its timer ran out at 1130 and started again, because the overload explained it.
        assert_eq!(hub.faults, [None, None, Some(1160), None, None]);
    }

    #[test]
    fn only_a_low_reading_on_host_power_is_excused() {
        let mut hub = Hub::started(&[0, 1]);
        assert!(hub.hold(1100, 1120, true, 4020).is_empty());
        assert!(!hub.rail.explains(1119, Some(4020)));
        assert_eq!(hub.hold(1120, 1121, true, 4020).len(), 1);
        for (mv, excused) in [
            (Some(3669), false),
            (Some(3670), true),
            (Some(4399), true),
            (Some(5400), false),
            (None, false),
        ] {
            assert_eq!(hub.rail.explains(1149, mv), excused, "{mv:?}");
        }
        assert!(!hub.rail.explains(1150, Some(4020)));
    }

    #[test]
    fn a_protected_load_is_shed_last() {
        let mut hub = Hub::started(&[0, 1, 2]);
        hub.protected = [false, true, true, false, false];
        let changes = hub.hold(1100, 1170, true, 4020);
        let ports: Vec<_> = changes.iter().map(|(_, change)| *change).collect();
        assert_eq!(ports, [0, 2, 1].map(|port| shed(port, 4020)));
    }

    #[test]
    fn waiting_ports_return_one_at_a_time() {
        let mut hub = Hub::started(&[0, 1, 2, 3]);
        assert_eq!(
            hub.hold(1100, 1150, true, 4020),
            [(1120, shed(3, 4020)), (1141, shed(2, 4020))]
        );
        assert_eq!(
            hub.hold(1150, 2200, false, RAIL),
            [(2141, Change::Retry(3))]
        );
        assert!(!hub.rail.waiting(3) && hub.rail.waiting(2));

        // The rail still can't carry port 4, so port 3 goes next, after a longer wait.
        hub.on[3] = true;
        assert!(hub.hold(2200, 2300, false, RAIL).is_empty());
        assert_eq!(hub.hold(2300, 2325, true, 4020), [(2320, shed(3, 4020))]);
        assert_eq!(
            hub.hold(2325, 32_400, false, RAIL),
            [(32_320, Change::Retry(2))]
        );
        hub.on[2] = true;

        // Port 3 holds. Port 4 gets another go, then the shortage is over.
        assert_eq!(
            hub.hold(32_400, 62_400, false, RAIL),
            [(62_320, Change::Retry(3))]
        );
        hub.on[3] = true;
        assert!(hub.hold(62_400, 92_320, false, RAIL).is_empty());
        assert!(hub.rail.short());
        assert!(hub.hold(92_320, 92_400, false, RAIL).is_empty());
        assert!(!hub.rail.short());

        // The next shortage starts with the short wait again.
        assert_eq!(
            hub.hold(92_400, 92_425, true, 4020),
            [(92_420, shed(3, 4020))]
        );
        assert_eq!(
            hub.hold(92_425, 93_500, false, RAIL),
            [(93_420, Change::Retry(3))]
        );
        assert_eq!(hub.faults, NO_FAULTS);
    }

    #[test]
    fn an_overload_soon_after_a_retry_makes_the_next_one_wait_longer() {
        // The Macs that overloaded the rail at 276 s did it again 2.7 s after they restarted.
        let mut hub = Hub::started(&[0, 1, 2, 3]);
        hub.hold(1100, 1125, true, 4020);
        assert_eq!(
            hub.hold(1125, 2200, false, RAIL),
            [(2120, Change::Retry(3))]
        );
        hub.on[3] = true;
        assert!(hub.hold(2200, 5000, false, RAIL).is_empty());
        // Port 3 wasn't trying again, but has to go too.
        assert_eq!(
            hub.hold(5000, 5045, true, 4020),
            [(5020, shed(3, 4020)), (5041, shed(2, 4020))]
        );
        assert_eq!(
            hub.hold(5045, 36_000, false, RAIL),
            [(35_041, Change::Retry(3))]
        );
        assert_eq!(hub.faults, NO_FAULTS);
    }

    #[test]
    fn a_waiting_port_stays_off_while_the_rail_is_busy() {
        let mut hub = Hub::started(&[0, 1]);
        hub.hold(1100, 1125, true, 4020);
        assert!(hub.rail.waiting(1));
        hub.protected[0] = true;
        assert!(hub.hold(1125, 40_000, false, RAIL).is_empty());
        hub.protected[0] = false;
        assert!(hub.hold(40_000, 40_100, true, 4500).is_empty());
        assert!(hub.hold(40_100, 40_110, false, 4300).is_empty());
        // Port 1 is in range despite its fault pin. Protection on an unpowered port
        // cannot block a retry.
        hub.limited[0] = true;
        hub.protected[1] = true;
        assert_eq!(
            hub.hold(40_110, 40_111, false, RAIL),
            [(40_110, Change::Retry(1))]
        );
    }

    #[test]
    fn a_new_device_or_supply_starts_without_waiting() {
        let mut hub = Hub::started(&[0, 1, 2, 3]);
        hub.hold(1100, 1170, true, 4020);
        assert!([1, 2, 3].iter().all(|&port| hub.rail.waiting(port)));
        hub.protected[0] = true;
        hub.rail.forget(1);
        assert!(!hub.rail.waiting(1));

        // Losing power can restart a device, which can take a second or so to come back.
        hub.absent[2] = true;
        hub.hold(1170, 4100, false, RAIL);
        hub.absent[2] = false;
        hub.hold(4100, 4200, false, RAIL);
        assert!(hub.rail.waiting(2));
        hub.absent[2] = true;
        hub.hold(4200, 7200, false, RAIL);
        assert!(hub.rail.waiting(2));
        hub.hold(7200, 7201, false, RAIL);
        assert!(!hub.rail.waiting(2) && hub.rail.short());

        hub.rail.reset();
        assert!(!hub.rail.waiting(3) && !hub.rail.short());
    }

    #[test]
    fn the_shortage_ends_when_a_device_trying_again_leaves() {
        let mut hub = Hub::started(&[0, 1]);
        hub.hold(1100, 1125, true, 4020);
        assert_eq!(
            hub.hold(1125, 2200, false, RAIL),
            [(2120, Change::Retry(1))]
        );
        hub.absent[1] = true;
        hub.hold(2200, 5200, false, RAIL);
        assert!(hub.rail.short());
        hub.hold(5200, 5201, false, RAIL);
        assert!(!hub.rail.short());
    }
}
