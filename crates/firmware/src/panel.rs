//! Front-panel LEDs in chain order, from the status LED through ports 5 to 1.

use crate::{button::Button, egg};
use iasis_protocol::{BRIGHTNESS_MAX, BRIGHTNESS_MIN, Gesture, Hue, Port, Status};

const OFF: [u8; 3] = [0; 3];
const RED: [u8; 3] = [32, 0, 0];
const GREEN: [u8; 3] = [0, 12, 0];
const WHITE: [u8; 3] = [8, 8, 8];
const BLUE: [u8; 3] = [0, 8, 24];
const AMBER: [u8; 3] = [24, 10, 0];
const PURPLE: [u8; 3] = [24, 0, 24];
const PULSE_MS: u64 = 1200;

fn port(status: &Status, index: Port, now: u64) -> ([u8; 3], bool) {
    let light = status.ports[index.index()].light(now, status.restore_session().is_some());
    let color = match light.hue {
        Hue::Off => OFF,
        Hue::Red => RED,
        Hue::Green => GREEN,
        Hue::White => WHITE,
        Hue::Blue => BLUE,
        Hue::Amber => AMBER,
        Hue::Purple => PURPLE,
    };
    let color = if light.dim {
        color.map(|value| value.div_ceil(2))
    } else {
        color
    };
    (color, !light.pulse)
}

fn pulse(color: [u8; 3], now: u64) -> [u8; 3] {
    let phase = now % PULSE_MS;
    let rise = phase.min(PULSE_MS - phase);
    let scale = 64 + rise * 192 / (PULSE_MS / 2);
    color.map(|value| (u64::from(value) * scale).div_ceil(256) as u8)
}

/// Limit the sum of RGB values for each LED.
const PIXEL_LIMIT: u16 = 85;

/// Scale relative to the default brightness, preserving dimly lit channels.
pub fn dim(frame: [[u8; 3]; 6], brightness: u8) -> [[u8; 3]; 6] {
    let percent = u16::from(brightness.clamp(BRIGHTNESS_MIN, BRIGHTNESS_MAX));
    frame.map(|pixel| {
        let scaled = pixel.map(|value| (u16::from(value) * percent).div_ceil(50));
        let sum: u16 = scaled.iter().sum();
        scaled.map(|value| {
            if sum > PIXEL_LIMIT {
                (value * PIXEL_LIMIT / sum) as u8
            } else {
                value as u8
            }
        })
    })
}

pub fn indicators(status: &Status, control: &Button, now: u64) -> [[u8; 3]; 6] {
    if let Some(played) = control.egg(now) {
        let mut pixels = egg::lights(played / egg::FRAME_MS);
        for index in Port::ALL {
            let (color, _) = port(status, index, now);
            if color == RED {
                pixels[5 - index.index()] = color;
            }
        }
        return pixels;
    }
    let mut pixels = [OFF; 6];
    pixels[0] = if status.i2c_root_fault || status.brick_input_fault {
        RED
    } else if control.confirmation().is_some() {
        if now % 800 < 400 {
            PURPLE
        } else {
            PURPLE.map(|value| value / 4)
        }
    } else if let Some(action) = control.action() {
        match action {
            Gesture::Dfu => BLUE,
            Gesture::Reboot => AMBER,
            Gesture::Restore => PURPLE,
        }
    } else if status.host.is_some() {
        [0, 10, 2]
    } else {
        WHITE
    };
    let marked = control.marked(status);
    for index in Port::ALL {
        let (color, steady) = port(status, index, now);
        let pixel = &mut pixels[5 - index.index()];
        *pixel = if steady { color } else { pulse(color, now) };
        if color == OFF || color == RED {
            continue;
        }
        if marked & (1 << index.index()) == 0 {
            *pixel = pixel.map(|value| value.div_ceil(4));
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{
        AppleMode, BRIGHTNESS_DEFAULT, DebugActions, HostSession, Link, Observed, PortAction,
        PortError, PortState, PortStatus, REQUEST_MS, Request, RestoreAccess, RestorePhase,
        RestoreSelection, RestoreStatus, Usb,
    };

    fn ready() -> Status {
        let mut status = Status::default();
        for port in &mut status.ports {
            port.state = PortState::Contract;
            port.debug_actions =
                DebugActions::Listed([0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
        status
    }

    fn steady(status: &Status) -> [[u8; 3]; 6] {
        indicators(status, &Button::default(), 0)
    }

    fn seen(mode: AppleMode) -> Option<Observed> {
        Some(Observed {
            usb: Usb::Apple(mode),
            ecid: Some(1),
        })
    }

    fn host(restore_ready: bool) -> Option<HostSession> {
        Some(HostSession {
            id: 1,
            restore_ready,
            internet_sharing: false,
            restore_remaining_secs: None,
        })
    }

    #[test]
    fn empty_ports_stay_dark_whatever_is_selected() {
        let mut status = Status::default();
        for (port, state) in status.ports.iter_mut().zip([
            PortState::Unattached,
            PortState::WaitingPower,
            PortState::Disabled,
            PortState::Discharging,
            PortState::Unattached,
        ]) {
            port.state = state;
        }
        status.ports[4].restore = Some(RestoreStatus {
            ecid: 1,
            phase: RestorePhase::Reported,
            progress: 100,
        });
        status.ports[0].request = Some(Request {
            action: PortAction::Dfu,
            at_ms: 0,
        });
        status.ports[2].observed = seen(AppleMode::Dfu);
        let mut button = Button::default();
        for selected in [None].into_iter().chain(Port::ALL.map(Some)) {
            button.selected = selected;
            for now in [0, 150, 250, 500] {
                assert_eq!(indicators(&status, &button, now)[1..], [OFF; 5]);
            }
        }
        status.ports[0].error = Some(PortError::DischargeTimeout);
        status.ports[1].orientation = Some(iasis_protocol::Orientation::Cc1);
        assert_eq!(steady(&status)[5], RED);
        assert_eq!(steady(&status)[4], [12, 5, 0]);
    }

    #[test]
    fn ports_outside_the_selection_dim_and_faults_stay_bright() {
        let mut status = ready();
        status.ports[3].state = PortState::Fault;
        status.ports[4].state = PortState::Unattached;
        let mut button = Button::default();
        let all = steady(&status);
        for now in (0..3600).step_by(30) {
            assert_eq!(indicators(&status, &button, now), all);
        }
        button.selected = Some(Port::ALL[1]);
        let pixels = indicators(&status, &button, 0);
        assert_eq!(pixels[0], all[0]);
        assert_eq!(pixels[5], [0, 3, 0]);
        assert_eq!(pixels[4], GREEN);
        assert_eq!(pixels[3], [0, 3, 0]);
        assert_eq!(pixels[2], RED);
        assert_eq!(pixels[1], OFF);
    }

    #[test]
    fn the_status_light_shows_the_host_action_confirmation_and_hub_faults() {
        let mut status = ready();
        assert_eq!(steady(&status)[0], WHITE);
        status.host = host(false);
        let connected = steady(&status)[0];
        assert_eq!(connected, [0, 10, 2]);
        status.host = host(true);
        status.ports[0].restore_access = iasis_protocol::RestoreAccess::EnterDfu;
        let mut button = Button::default();
        let mut now = 0;
        let mut sample = |button: &mut Button, status: &Status, selection, down, elapsed| {
            now += elapsed;
            button.sample(status, selection, down, now);
            now
        };
        sample(&mut button, &status, None, false, 1);
        sample(&mut button, &status, None, true, 10);
        let pressed = sample(&mut button, &status, None, true, 40);
        assert_eq!(indicators(&status, &button, pressed)[0], connected);
        let opened = sample(&mut button, &status, None, true, 500);
        assert_eq!(indicators(&status, &button, opened)[0], BLUE);
        sample(&mut button, &status, None, false, 10);
        let released = sample(&mut button, &status, None, false, 40);
        assert_eq!(indicators(&status, &button, released)[0], BLUE);
        for color in [AMBER, PURPLE] {
            sample(&mut button, &status, None, true, 10);
            sample(&mut button, &status, None, true, 40);
            sample(&mut button, &status, None, false, 10);
            let now = sample(&mut button, &status, None, false, 40);
            assert_eq!(indicators(&status, &button, now)[0], color);
        }

        status.ports[0].restore_access = iasis_protocol::RestoreAccess::InDfu;
        status.ports[0].observed = seen(AppleMode::Dfu);
        status.ports[0].ecid = Some(1);
        sample(&mut button, &status, None, true, 10);
        sample(&mut button, &status, None, true, 40);
        sample(&mut button, &status, None, true, 500);
        sample(&mut button, &status, None, false, 10);
        sample(&mut button, &status, None, false, 40);
        let selected = RestoreSelection {
            session: 1,
            request: 1,
            ecids: [1, 0, 0, 0, 0],
        };
        sample(&mut button, &status, Some(selected), false, 10);
        let pixels = indicators(&status, &button, 8000);
        assert_eq!(pixels[0], PURPLE);
        assert_eq!(pixels[5], GREEN);
        assert_eq!(pixels[4], [0, 3, 0]);
        assert_eq!(indicators(&status, &button, 8400)[0], [6, 0, 6]);
        status.brick_input_fault = true;
        assert_eq!(indicators(&status, &button, 8000)[0], RED);
    }

    #[test]
    fn a_light_shows_what_iasis_can_do_once_it_knows() {
        let mut status = ready();
        let mut button = Button::default();
        status.ports[2].debug_actions = DebugActions::Pending;
        assert_eq!(indicators(&status, &button, 0)[3], WHITE);
        status.ports[2].state = PortState::Ready;
        assert_eq!(indicators(&status, &button, 0)[3], WHITE);
        status.ports[2].debug_actions = DebugActions::Silent;
        assert_eq!(indicators(&status, &button, 0)[3], WHITE);
        status.ports[2].state = PortState::Contract;
        assert_eq!(indicators(&status, &button, 0)[3], WHITE);
        status.ports[1].pd_transition = true;
        assert_eq!(steady(&status)[4], GREEN);
        status.ports[1].pd_transition = false;
        for (down, now) in [(false, 1), (true, 10), (true, 40), (true, 600)] {
            button.sample(&status, None, down, now);
        }
        let held = indicators(&status, &button, 600);
        assert_eq!(held[0], BLUE);
        assert_eq!(held[3], [2, 2, 2]);
        assert_eq!(held[4], GREEN);
    }

    #[test]
    fn green_requires_a_supported_action_on_this_attachment() {
        let mut status = ready();
        status.ports[0].debug_actions = DebugActions::Silent;
        status.host = Some(HostSession {
            id: 1,
            restore_ready: true,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        assert_eq!(indicators(&status, &Button::default(), 2000)[5], WHITE);
        status.ports[0].observed = seen(AppleMode::Booted);
        status.ports[0].ecid = Some(1);
        assert_eq!(steady(&status)[5], WHITE);
        // A paired Lightning iPad can enter recovery through its host.
        status.ports[0].restore_access = RestoreAccess::EnterRecovery;
        assert_eq!(indicators(&status, &Button::default(), 2000)[5], GREEN);
        status.host = host(false);
        assert_eq!(steady(&status)[5], WHITE);
        status.ports[0].restore_access = RestoreAccess::Unavailable;
        status.ports[0].link = Some(Link::Usb3);
        status.ports[0].observed = Some(Observed {
            usb: Usb::Other,
            ecid: None,
        });
        assert_eq!(indicators(&status, &Button::default(), 2000)[5], WHITE);
    }

    #[test]
    fn dfu_and_reboot_pulse_white_during_the_transition() {
        let mut status = ready();
        status.ports[0].request = Some(Request {
            action: PortAction::Dfu,
            at_ms: 0,
        });
        let button = Button::default();
        let frames: [[u8; 3]; 4] =
            [0, 300, 600, 900].map(|now| indicators(&status, &button, now)[5]);
        assert_eq!(frames[0], [2, 2, 2]);
        assert_eq!(frames[2], WHITE);
        assert_eq!(frames[1], frames[3]);
        assert!(frames[0] != frames[1] && frames[1] != frames[2]);
        for mode in [AppleMode::Dfu, AppleMode::KisDfu] {
            status.ports[0].observed = seen(mode);
            for now in [0, 300, 600] {
                assert_eq!(indicators(&status, &button, now)[5], GREEN);
            }
        }
        for mode in [AppleMode::Booted, AppleMode::PortDfu, AppleMode::Kis] {
            status.ports[0].observed = seen(mode);
            assert_eq!(indicators(&status, &button, 0)[5], [2, 2, 2]);
            status.ports[0].request = None;
            assert_eq!(indicators(&status, &button, 0)[5], GREEN);
            status.ports[0].request = Some(Request {
                action: PortAction::Dfu,
                at_ms: 0,
            });
        }
        status.ports[0].observed = seen(AppleMode::Recovery);
        assert_eq!(indicators(&status, &button, REQUEST_MS)[5], GREEN);
        status.ports[0].observed = seen(AppleMode::Dfu);
        status.ports[0].request = Some(Request {
            action: PortAction::Reboot,
            at_ms: 0,
        });
        assert_eq!(indicators(&status, &button, 600)[5], WHITE);
        assert_eq!(indicators(&status, &button, 0)[5], [2, 2, 2]);
    }

    #[test]
    fn a_restore_pulses_purple_and_completion_returns_to_the_attachment_light() {
        let mut status = ready();
        let mut job = RestoreStatus {
            ecid: 1,
            phase: RestorePhase::Preparing,
            progress: 0,
        };
        let button = Button::default();
        let mut look = |job: RestoreStatus, now| {
            status.ports[0].restore = Some(job);
            indicators(&status, &button, now)[5]
        };
        for phase in [RestorePhase::Preparing, RestorePhase::Running] {
            job.phase = phase;
            for progress in [0, 100] {
                job.progress = progress;
                assert_eq!(look(job, 600), PURPLE);
                assert_eq!(look(job, 0), [6, 0, 6]);
            }
        }
        job.phase = RestorePhase::Unconfirmed;
        assert_eq!(look(job, 0), GREEN);
        job.phase = RestorePhase::Failed;
        assert_eq!(look(job, 0), RED);
        status.ports[2].observed = seen(AppleMode::Dfu);
        status.ports[2].fetch = Some(40);
        assert_eq!(steady(&status)[3], [6, 0, 6]);
        status.ports[2].fetch = None;
        assert_eq!(steady(&status)[3], GREEN);
        // Restore started outside Iasis.
        status.ports[1].observed = seen(AppleMode::Restore);
        assert_eq!(steady(&status)[4], [6, 0, 6]);
        assert_eq!(indicators(&status, &Button::default(), 600)[4], PURPLE);

        job.phase = RestorePhase::Reported;
        status.ports[0].restore = Some(job);
        assert_eq!(steady(&status)[5], GREEN);
        status.ports[0].debug_actions = DebugActions::Pending;
        assert_eq!(steady(&status)[5], WHITE);
    }

    #[test]
    fn the_easter_egg_runs_a_rainbow_along_the_lights_and_a_fault_stays_red() {
        let mut status = ready();
        status.ports[1].state = PortState::Unattached;
        status.ports[3].state = PortState::Fault;
        let mut button = Button::default();
        for (down, now) in [(false, 1), (true, 10), (true, 40), (true, 10_010)] {
            button.sample(&status, None, down, now);
        }
        for now in (10_010..12_410).step_by(100) {
            let pixels = indicators(&status, &button, now);
            assert_eq!(pixels[2], RED);
            for light in [0, 1, 3, 4, 5] {
                assert_eq!(pixels[light].into_iter().map(u16::from).sum::<u16>(), 32);
            }
            assert!(pixels[0] != pixels[1] && pixels[4] != pixels[5]);
            let later = indicators(&status, &button, now + 400);
            for light in [1, 4, 5] {
                assert_eq!(later[light], pixels[light - 1]);
            }
        }
        for (down, now) in [
            (false, 13_000),
            (false, 13_040),
            (true, 13_100),
            (true, 13_140),
        ] {
            button.sample(&status, None, down, now);
        }
        let pixels = indicators(&status, &button, 13_140);
        assert_eq!(
            (pixels[0], pixels[2], pixels[4], pixels[5]),
            (WHITE, RED, OFF, GREEN)
        );
    }

    #[test]
    fn brightness_scales_every_light_within_its_limit() {
        let frame = [RED, GREEN, WHITE, BLUE, [1, 0, 0], OFF];
        assert_eq!(dim(frame, BRIGHTNESS_DEFAULT), frame);
        assert_eq!(dim(frame, 0), dim(frame, BRIGHTNESS_MIN));
        assert_eq!(dim(frame, 255), dim(frame, BRIGHTNESS_MAX));
        assert_eq!(
            dim(frame, BRIGHTNESS_MIN),
            [[7, 0, 0], [0, 3, 0], [2, 2, 2], [0, 2, 5], [1, 0, 0], OFF]
        );
        assert_eq!(
            dim(frame, BRIGHTNESS_MAX)[..4],
            [[64, 0, 0], [0, 24, 0], [16, 16, 16], [0, 16, 48]]
        );
        assert_eq!(dim([[24, 0, 24]; 6], BRIGHTNESS_MAX), [[42, 0, 42]; 6]);
        for brightness in 0..=255 {
            for pixel in dim(
                [[32, 32, 32], [0, 32, 0], PURPLE, RED, WHITE, OFF],
                brightness,
            ) {
                assert!(pixel.into_iter().map(u16::from).sum::<u16>() <= PIXEL_LIMIT);
            }
        }
    }

    #[test]
    fn hub_order_and_brightness_reservation_are_preserved() {
        let mut status = ready();
        for port in &mut status.ports[1..4] {
            *port = PortStatus::default();
        }
        assert_eq!(steady(&status)[5], GREEN);
        for phase in [
            RestorePhase::Preparing,
            RestorePhase::Running,
            RestorePhase::Reported,
            RestorePhase::Unconfirmed,
            RestorePhase::Failed,
        ] {
            for progress in 0..=255 {
                status.ports[4].restore = Some(RestoreStatus {
                    ecid: 1,
                    phase,
                    progress,
                });
                for now in [0, 300, 600] {
                    for pixel in indicators(&status, &Button::default(), now) {
                        assert!(pixel.into_iter().map(u16::from).sum::<u16>() <= 85);
                    }
                }
            }
        }
    }
}
