//! Estimate each worker from live transfer progress and competing USB uploads.

use std::time::Instant;

use chrono::TimeDelta;
use iasis_api::Operation;
use restorekit::restore::FILESYSTEM_STREAM_STEP;

use super::Active;
use crate::topology::Snapshot;

const IMAGE_STEP: u32 = restorekit_sys::RESTORE_STEP_UPLOAD_IMG as u32;
const MODIFY_BOOT_ARGS: u32 = 25;
const RATE_DECAY_SECS: f64 = 30.0;
// SystemOS can take only 12 seconds over SuperSpeed. Even on shared
// USB 2, the intervening AppOS transfer usually takes under 10 seconds.
const LARGE_IMAGE_SECS: f64 = 10.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transfer {
    Mobile,
    Usb2Mac,
    SuperSpeedMac,
}

#[derive(Clone)]
pub(crate) struct Timing {
    pub(super) operation: Operation,
    transfer: Transfer,
    root: Option<(String, u8)>,
}

impl Timing {
    pub(crate) fn new(
        operation: Operation,
        mac: bool,
        chip: u32,
        snapshot: Option<&Snapshot>,
    ) -> Self {
        // DFU and the running system can use different paths from the restore OS.
        let transfer = if !mac {
            Transfer::Mobile
        } else if matches!(chip, 0x8103 | 0x6000..=0x6002)
            || snapshot
                .and_then(|s| s.upstream_mbps)
                .is_some_and(|speed| speed <= 480)
        {
            Transfer::Usb2Mac
        } else {
            Transfer::SuperSpeedMac
        };
        let root = snapshot.and_then(|s| {
            s.hub
                .port_chain
                .first()
                .filter(|&&port| port != 0 && !s.hub.bus.is_empty())
                .map(|&port| (s.hub.bus.clone(), port))
        });
        Self {
            operation,
            transfer,
            root,
        }
    }

    fn usb2_uploads<'a>(&self, transfers: impl Iterator<Item = &'a Self>) -> (i64, i64) {
        let (mut mobile, mut macs) = (0, 0);
        for t in transfers {
            if self.root.is_none() || self.root != t.root {
                continue;
            }
            match t.transfer {
                Transfer::Mobile => mobile += 1,
                Transfer::Usb2Mac if t.operation == Operation::Restore => macs += 1,
                _ => {}
            }
        }
        (mobile, macs)
    }

    pub(super) fn initial<'a>(&self, peers: impl Iterator<Item = &'a Self>) -> TimeDelta {
        let (mobile, macs) = self.usb2_uploads(peers);
        TimeDelta::minutes(match self.transfer {
            Transfer::Mobile => 7 + 4 * (mobile + macs),
            _ if self.operation == Operation::Revive => 2,
            Transfer::Usb2Mac => 13 + 4 * mobile + 8 * macs,
            Transfer::SuperSpeedMac => 5,
        })
    }
}

#[derive(Default)]
struct Rate {
    previous: Option<(Instant, f64)>,
    elapsed: f64,
    fraction_per_second: f64,
}

impl Rate {
    // Duration of a whole image at the recent rate. Each image has its own scale.
    fn observe(&mut self, fraction: f64, now: Instant) -> Option<f64> {
        let Some((at, previous)) = self.previous else {
            self.previous = Some((now, fraction));
            return None;
        };
        if fraction <= previous || now <= at {
            return None;
        }
        self.previous = Some((now, fraction));
        let seconds = (now - at).as_secs_f64();
        self.elapsed += seconds;
        let measured = (fraction - previous) / seconds;
        // Normalize the exponential average over the time actually observed so far.
        let weight = |s: f64| -(-s / RATE_DECAY_SECS).exp_m1();
        self.fraction_per_second +=
            weight(seconds) / weight(self.elapsed) * (measured - self.fraction_per_second);
        Some(1.0 / self.fraction_per_second)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Filesystem,
    System,
    Rosetta,
    BaseSystem,
    AwaitBootArgs,
    FinalBaseSystem,
    Finishing,
}

pub(super) struct Estimate {
    pub start: Instant,
    timing: Timing,
    active: Active,
    stage: Stage,
    rate: Rate,
    base_seconds: Option<f64>,
}

impl Estimate {
    pub fn new(timing: Timing, active: Active) -> Self {
        Self {
            start: Instant::now(),
            timing,
            active,
            stage: Stage::Filesystem,
            rate: Rate::default(),
            base_seconds: None,
        }
    }

    pub fn transferring(&self) -> bool {
        self.stage != Stage::Finishing
    }

    pub fn step(&mut self, step: u32, fraction: f32, now: Instant) -> Option<f64> {
        use Stage::*;
        let fraction = f64::from(fraction);
        if !(0.0..=1.0).contains(&fraction) {
            return None;
        }
        let mobile = self.timing.transfer == Transfer::Mobile;
        if self.stage == Filesystem {
            // Small firmware images can overlap the filesystem transfer.
            if step != FILESYSTEM_STREAM_STEP {
                return None;
            }
            let full = self.rate.observe(fraction, now);
            if fraction == 1.0 {
                self.stage = System;
                self.rate = Rate::default();
            } else if self.rate.elapsed < RATE_DECAY_SECS {
                return None;
            }
            let full = full?;
            let later = if mobile {
                0.3 * full + 50.0
            } else {
                self.mac_images(full) + 80.0
            };
            return Some((1.0 - fraction) * full + later);
        }
        if step != IMAGE_STEP || matches!(self.stage, AwaitBootArgs | Finishing) {
            return None;
        }

        // RestoreKit emits the same fractional stream for every image. Ignore short
        // firmware transfers between the large images and reset at each boundary.
        let full = self.rate.observe(fraction, now);
        let elapsed = self.rate.elapsed;
        if fraction == 1.0 {
            self.rate = Rate::default();
        }
        if elapsed < LARGE_IMAGE_SECS {
            return None;
        }
        let full = full?;
        // Approximate the following payloads in units of this image, plus time
        // for device work. A typical Mac sends 2.5 GB of SystemOS, 6.5 GB of
        // RosettaOS and two 1.3 GB BaseSystems, one after the boot-args step.
        let (next, images, seconds) = match self.stage {
            System if mobile => (AwaitBootArgs, 0.0, 30.0),
            System => (Rosetta, 3.7, 60.0),
            Rosetta => (BaseSystem, 0.4, 50.0),
            BaseSystem => {
                self.base_seconds = Some(full);
                (AwaitBootArgs, 1.0, 30.0)
            }
            FinalBaseSystem => (Finishing, 0.0, 20.0),
            Filesystem | AwaitBootArgs | Finishing => unreachable!(),
        };
        if fraction == 1.0 {
            self.stage = next;
        }
        Some((1.0 - fraction + images) * full + seconds)
    }

    fn mac_images(&self, full: f64) -> f64 {
        // A mobile restore sends about one Mac filesystem in total. For
        // the next filesystem's worth of Mac images, allow for the Macs
        // still sharing the link, including this one.
        if self.timing.transfer != Transfer::Usb2Mac {
            return full;
        }
        let active = self.active.lock().unwrap();
        let (mobile, macs) = self.timing.usb2_uploads(active.values().flatten());
        if macs == 0 {
            return full;
        }
        full * macs as f64 / (macs + mobile) as f64
    }

    pub fn device_operation(&mut self, code: u32) -> Option<f64> {
        if code != MODIFY_BOOT_ARGS
            || matches!(self.stage, Stage::FinalBaseSystem | Stage::Finishing)
        {
            return None;
        }
        self.rate = Rate::default();
        self.stage = Stage::Finishing;
        if self.timing.transfer == Transfer::Mobile {
            return Some(20.0);
        }
        if self.timing.operation == Operation::Restore {
            self.stage = Stage::FinalBaseSystem;
            if let Some(full) = self.base_seconds {
                return Some(full + 25.0);
            }
            if self.timing.transfer == Transfer::Usb2Mac {
                return Some(80.0);
            }
        }
        Some(40.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Operation::{Restore, Revive};
    use std::time::Duration;

    #[test]
    fn only_competing_workers_on_the_same_usb2_root_affect_the_start() {
        let mut usb = crate::dfu::tests::snapshot();
        usb.upstream_mbps = Some(10000);
        let m1 = Timing::new(Restore, true, 0x8103, Some(&usb));
        let ipad = Timing::new(Restore, false, 0x8103, Some(&usb));
        let neo = Timing::new(Restore, true, 0x8140, Some(&usb));
        let revive = Timing::new(Revive, true, 0x8103, Some(&usb));
        let mobile = Timing::new(Revive, false, 0x8120, Some(&usb));
        usb.hub.port_chain.push(2);
        let chained = Timing::new(Restore, false, 0x8101, Some(&usb));
        usb.hub.port_chain[0] = 3;
        let separate = Timing::new(Restore, false, 0x8101, Some(&usb));
        usb.hub.bus = "another".into();
        usb.hub.port_chain[0] = 1;
        let another = Timing::new(Restore, true, 0x8103, Some(&usb));
        let peers = [&neo, &revive, &chained, &separate, &another];
        assert_eq!(
            m1.initial(peers.into_iter().chain([&ipad])).num_minutes(),
            21
        );
        assert_eq!(
            ipad.initial(peers.into_iter().chain([&m1])).num_minutes(),
            15
        );
        assert_eq!(mobile.initial([&m1].into_iter()).num_minutes(), 11);
        assert_eq!(revive.initial(peers.into_iter()).num_minutes(), 2);
        assert_eq!(neo.initial(peers.into_iter()).num_minutes(), 5);
        usb.upstream_mbps = Some(480);
        let slow = Timing::new(Restore, true, 0x8142, Some(&usb));
        assert_eq!(slow.initial([&another].into_iter()).num_minutes(), 21);
        let unknown = Timing::new(Restore, false, 0x8110, None);
        assert_eq!(unknown.initial([&unknown].into_iter()).num_minutes(), 7);
    }

    #[test]
    fn mobile_images_measure_their_own_rate_after_a_filesystem_slowdown() {
        let mut e = Estimate::new(Timing::new(Restore, false, 0x8030, None), Active::default());
        let start = e.start;
        let at = |s| start + Duration::from_secs(s);
        let fs = FILESYSTEM_STREAM_STEP;
        assert_eq!(e.step(fs, 0.0, at(50)), None);
        assert_eq!(e.step(fs, 0.05, at(62)), None);
        assert_eq!(e.step(IMAGE_STEP, 1.0, at(80)), None);
        let steady = e.step(fs, 0.875, at(260)).unwrap();
        assert!((steady - 152.0).abs() < 1.0);
        assert_eq!(e.step(fs, 0.875, at(270)), None);
        assert_eq!(e.step(fs, 0.85, at(275)), None);
        let tail = e.step(fs, 1.0, at(370)).unwrap();
        assert!((290.0..320.0).contains(&tail), "{tail}");
        assert_eq!(e.step(fs, 1.0, at(375)), None);
        assert_eq!(e.step(IMAGE_STEP, 0.01, at(390)), None);
        let faster = e.step(IMAGE_STEP, 0.51, at(440)).unwrap();
        assert!((faster - 79.0).abs() < 1.0);
        assert_eq!(e.device_operation(25), Some(20.0));
        assert_eq!(e.device_operation(25), None);
        assert!(!e.transferring());
        assert_eq!(e.step(IMAGE_STEP, 1.0, at(490)), None);
    }

    #[test]
    fn live_mac_throughput_can_correct_the_assumed_link_in_either_direction() {
        for (chip, seconds) in [(0x8103, 50), (0x8142, 300)] {
            let mut e = Estimate::new(Timing::new(Restore, true, chip, None), Active::default());
            let start = e.start;
            e.step(FILESYSTEM_STREAM_STEP, 0.0, start);
            let remaining = e
                .step(
                    FILESYSTEM_STREAM_STEP,
                    1.0,
                    start + Duration::from_secs(seconds),
                )
                .unwrap();
            if seconds == 50 {
                assert!(remaining < 180.0);
            } else {
                assert!(remaining > 360.0);
            }
        }
    }

    #[test]
    fn mobile_peers_share_the_mac_filesystem_but_send_less_after_it() {
        let usb = crate::dfu::tests::snapshot();
        let mac = Timing::new(Restore, true, 0x8103, Some(&usb));
        let ipad = Timing::new(Restore, false, 0x8101, Some(&usb));
        let active = Active::default();
        active.lock().unwrap().extend([
            (1, Some(mac.clone())),
            (2, Some(ipad.clone())),
            (3, Some(ipad)),
        ]);
        let mut e = Estimate::new(mac.clone(), active.clone());
        let start = e.start;
        e.step(FILESYSTEM_STREAM_STEP, 0.0, start);
        let left = e
            .step(
                FILESYSTEM_STREAM_STEP,
                0.5,
                start + Duration::from_secs(390),
            )
            .unwrap();
        // 390 s of shared filesystem, 260 s of images and 80 s of device work.
        assert!((left - 730.0).abs() < 1.0);
        active.lock().unwrap().insert(2, Some(mac));
        assert_eq!(e.mac_images(780.0), 520.0);
        active.lock().unwrap().insert(3, None);
        assert_eq!(e.mac_images(780.0), 780.0);
    }

    #[test]
    fn fast_system_image_keeps_the_rosetta_estimate_in_sequence() {
        let mut e = Estimate::new(Timing::new(Restore, true, 0x8140, None), Active::default());
        let start = e.start;
        let at = |s| start + Duration::from_secs(s);
        e.step(FILESYSTEM_STREAM_STEP, 0.0, at(0));
        e.step(FILESYSTEM_STREAM_STEP, 1.0, at(49));
        e.step(IMAGE_STEP, 0.01, at(65));
        e.step(IMAGE_STEP, 1.0, at(77));
        e.step(IMAGE_STEP, 0.01, at(78));
        e.step(IMAGE_STEP, 1.0, at(79)); // AppOS
        e.step(IMAGE_STEP, 0.01, at(80));
        let remaining = e.step(IMAGE_STEP, 1.0, at(114)).unwrap();
        assert!((60.0..70.0).contains(&remaining), "{remaining}");
    }

    #[test]
    fn a_late_mac_reacts_to_freed_bandwidth_and_both_base_images() {
        let mut e = Estimate::new(Timing::new(Restore, true, 0x8103, None), Active::default());
        let start = e.start;
        let at = |s| start + Duration::from_secs(s);
        e.step(FILESYSTEM_STREAM_STEP, 0.0, start);
        let shared = e.step(FILESYSTEM_STREAM_STEP, 1.0, at(1200)).unwrap();
        assert!(shared > 1200.0);
        let mut image = |s, f| e.step(IMAGE_STEP, f, at(s));
        image(1230, 0.01);
        assert!(image(1620, 1.0).unwrap() > 1400.0);
        image(1621, 0.01);
        assert_eq!(image(1629, 1.0), None); // AppOS
        image(1630, 0.01);
        let busy = image(2130, 0.51).unwrap();
        let freed = image(2250, 0.91).unwrap();
        assert!((busy - 940.0).abs() < 1.0);
        assert!((freed - 200.0).abs() < 2.0);
        image(2277, 1.0);
        image(2278, 0.01);
        assert_eq!(image(2280, 1.0), None);
        image(2285, 0.01);
        let first = image(2337, 1.0).unwrap();
        assert!((75.0..90.0).contains(&first));
        assert!((70.0..85.0).contains(&e.device_operation(25).unwrap()));
        assert!(e.transferring());
        e.step(IMAGE_STEP, 0.01, at(2347));
        assert!(e.step(IMAGE_STEP, 0.51, at(2373)).unwrap() < 50.0);
        assert_eq!(e.device_operation(25), None);
        assert_eq!(e.step(IMAGE_STEP, 1.0, at(2399)), Some(20.0));
        assert!(!e.transferring());
        assert_eq!(e.device_operation(25), None);
    }
}
