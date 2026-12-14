//! Front-panel LEDs in chain order, from the status LED through ports 5 to 1.

use crate::{button::Button, egg};
use iasis_protocol::{
    BRIGHTNESS_MAX, BRIGHTNESS_MIN, CommandResult, Gesture, Hue, OperationPhase, OperationStatus,
    PORT_COUNT, Port, PortState, Status,
};

const OFF: [u8; 3] = [0; 3];
const RED: [u8; 3] = [32, 0, 0];
const GREEN: [u8; 3] = [0, 12, 0];
const WHITE: [u8; 3] = [8, 8, 8];
const BLUE: [u8; 3] = [0, 8, 24];
const AMBER: [u8; 3] = [24, 10, 0];
const PURPLE: [u8; 3] = [24, 0, 24];
const PULSE_MS: u64 = 1200;
/// Spread the brighter frames across each group of four. Use the same threshold
/// for all channels so dim white and purple keep their hue.
const DITHER: [u8; 4] = [0, 2, 1, 3];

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

fn pulse(color: [u8; 3], now: u64, threshold: u8) -> [u8; 3] {
    let phase = now % PULSE_MS;
    let rise = phase.min(PULSE_MS - phase);
    let half = PULSE_MS / 2;
    // At minimum brightness white has only two nonzero levels. Interpolate
    // from 25% to 100% in quarter steps, keeping lit channels above zero.
    color.map(|peak| {
        if peak == 0 {
            return 0;
        }
        let quarters = (u64::from(peak) * (half + 3 * rise) + half / 2) / half;
        let level = quarters / 4 + u64::from(quarters % 4 > u64::from(threshold));
        level.max(1) as u8
    })
}

/// Limit the sum of RGB values for each LED.
const PIXEL_LIMIT: u16 = 85;

/// Scale relative to the default brightness, preserving dimly lit channels.
fn dim(pixel: [u8; 3], brightness: u8) -> [u8; 3] {
    let percent = u16::from(brightness.clamp(BRIGHTNESS_MIN, BRIGHTNESS_MAX));
    let scaled = pixel.map(|value| (u16::from(value) * percent).div_ceil(50));
    let sum: u16 = scaled.iter().sum();
    scaled.map(|value| {
        if sum > PIXEL_LIMIT {
            (value * PIXEL_LIMIT / sum) as u8
        } else {
            value as u8
        }
    })
}

fn indicators(status: &Status, control: &Button, now: u64, threshold: u8) -> [[u8; 3]; 6] {
    let scale = |pixel| dim(pixel, status.settings.brightness);
    if let Some(played) = control.egg(now) {
        let mut pixels = egg::lights(played / egg::FRAME_MS);
        for index in Port::ALL {
            let (color, _) = port(status, index, now);
            if color == RED {
                pixels[5 - index.index()] = color;
            }
        }
        return pixels.map(scale);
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
    pixels[0] = scale(pixels[0]);
    let marked = control.marked(status);
    for index in Port::ALL {
        let (mut color, steady) = port(status, index, now);
        if color != RED && marked & (1 << index.index()) == 0 {
            color = color.map(|value| value.div_ceil(4));
        }
        let peak = scale(color);
        pixels[5 - index.index()] = if steady {
            peak
        } else {
            pulse(peak, now, threshold)
        };
    }
    pixels
}

/// Each on or off step of an outcome flicker.
const FLICKER_MS: u64 = 200;
const FLICKERS: u64 = 3;

#[derive(Default)]
struct Outcome {
    generation: u32,
    active: Option<u64>,
    failed_command: u32,
    /// Start time and restore result. A failed command has no restore result.
    flicker: Option<(u64, Option<OperationStatus>)>,
}

#[derive(Default)]
pub struct Lights {
    step: usize,
    outcomes: [Outcome; PORT_COUNT],
}

impl Lights {
    pub fn show(&mut self, status: &Status, button: &Button, now: u64) -> [[u8; 3]; 6] {
        let mut pixels = indicators(status, button, now, DITHER[self.step]);
        self.step = (self.step + 1) % DITHER.len();
        // Show a result once, on the attachment that produced it.
        for (i, (last, port)) in self.outcomes.iter_mut().zip(&status.ports).enumerate() {
            if last.generation != port.generation {
                *last = Outcome {
                    generation: port.generation,
                    ..Default::default()
                };
            }
            let failed = matches!(port.attachment_result(), CommandResult::Failed(_))
                && last.failed_command != port.command_id;
            if failed {
                last.failed_command = port.command_id;
            }
            let active = port
                .operation
                .filter(|_| port.operating())
                .map(|job| job.ecid);
            let previous = core::mem::replace(&mut last.active, active);
            if port.error.is_some()
                || !matches!(port.state, PortState::Ready | PortState::Contract)
                || active.is_some()
            {
                last.flicker = None;
                continue;
            }
            let result = port.operation.filter(|job| previous == Some(job.ecid));
            if result.is_some() || failed {
                last.flicker = Some((now, result));
            }
            if let Some((start, result)) = last.flicker {
                let step = now.saturating_sub(start) / FLICKER_MS;
                if step >= 2 * FLICKERS || (result.is_some() && result != port.operation) {
                    last.flicker = None;
                    continue;
                }
                let color = if !step.is_multiple_of(2) {
                    OFF
                } else if result.is_some_and(|job| job.phase == OperationPhase::Complete) {
                    GREEN
                } else {
                    RED
                };
                pixels[5 - i] = dim(color, status.settings.brightness);
            }
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{
        AppleMode, BRIGHTNESS_DEFAULT, DebugActions, HostSession, Link, Observed, OperationPhase,
        OperationStatus, PortAction, PortError, PortState, PortStatus, REQUEST_MS, Request,
        RestoreAccess, RestoreSelection, Usb,
    };

    fn indicators(status: &Status, button: &Button, now: u64) -> [[u8; 3]; 6] {
        Lights::default().show(status, button, now)
    }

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
        status.ports[4].operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Complete,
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
        status.ports[0].observed = seen(AppleMode::Restore);
        let mut job = OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Preparing,
            progress: 0,
        };
        let button = Button::default();
        let mut look = |job: OperationStatus, now| {
            status.ports[0].operation = Some(job);
            indicators(&status, &button, now)[5]
        };
        for phase in [OperationPhase::Preparing, OperationPhase::Running] {
            job.phase = phase;
            for progress in [0, 100] {
                job.progress = progress;
                assert_eq!(look(job, 600), PURPLE);
                assert_eq!(look(job, 0), [6, 0, 6]);
            }
        }
        job.phase = OperationPhase::Unconfirmed(iasis_protocol::StepKind::Restore);
        assert_eq!(look(job, 0), GREEN);
        job.phase = OperationPhase::Failed(iasis_protocol::StepKind::Restore);
        assert_eq!(look(job, 0), GREEN);
        status.ports[2].observed = seen(AppleMode::Dfu);
        status.ports[2].fetch = Some(40);
        assert_eq!(steady(&status)[3], GREEN);
        status.ports[2].operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            phase: OperationPhase::Preparing,
            ..job
        });
        assert_eq!(steady(&status)[3], [6, 0, 6]);
        // An interrupted restore can leave the device in its restore OS.
        status.ports[1].observed = seen(AppleMode::Restore);
        assert_eq!(steady(&status)[4], GREEN);

        job.phase = OperationPhase::Complete;
        status.ports[0].operation = Some(job);
        assert_eq!(steady(&status)[5], GREEN);
        status.ports[0].debug_actions = DebugActions::Pending;
        assert_eq!(steady(&status)[5], WHITE);
    }

    #[test]
    fn a_missing_report_holds_purple_but_a_usb_restart_keeps_pulsing() {
        let mut status = ready();
        let mut lights = Lights::default();
        for phase in [OperationPhase::Preparing, OperationPhase::Running] {
            status.ports[0].operation = Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 1,
                phase,
                progress: 42,
            });
            for observed in [
                seen(AppleMode::Recovery),
                None,
                Some(Observed {
                    usb: Usb::Absent,
                    ecid: None,
                }),
            ] {
                status.ports[0].observed = observed;
                let pixels = lights.show(&status, &Button::default(), 0);
                assert_eq!(
                    pixels[5],
                    if observed.is_some() {
                        [6, 0, 6]
                    } else {
                        PURPLE
                    }
                );
                assert!(status.ports[0].operating());
            }
        }
    }

    #[test]
    fn an_outcome_cannot_cover_a_fault_or_follow_a_device_to_its_replacement() {
        let mut status = ready();
        for port in &mut status.ports {
            port.operation = Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 1,
                phase: OperationPhase::Running,
                progress: 42,
            });
        }
        let mut lights = Lights::default();
        lights.show(&status, &Button::default(), 0);
        for port in &mut status.ports {
            port.operation.as_mut().unwrap().phase = OperationPhase::Complete;
        }
        lights.show(&status, &Button::default(), 100);
        status.ports[0].state = PortState::Fault;
        status.ports[1].generation += 1;
        status.ports[1].operation = None;
        status.ports[2] = PortStatus::default();
        status.ports[3].operation.as_mut().unwrap().phase = OperationPhase::Preparing;
        let pixels = lights.show(&status, &Button::default(), 300);
        assert_eq!(pixels[5], RED);
        assert_eq!(pixels[4], GREEN);
        assert_eq!(pixels[3], OFF);
        assert_eq!(pixels[2], PURPLE);
        assert_eq!(pixels[1], OFF);
        // An active cable can stay attached when a different target arrives.
        status.ports[4].operation = None;
        status.ports[4].debug_actions = DebugActions::Silent;
        let next = lights.show(&status, &Button::default(), 500);
        assert_eq!(next[3], OFF);
        assert_eq!(next[1], WHITE);
    }

    #[test]
    fn a_restore_flickers_its_outcome_three_times_as_it_ends() {
        let mut status = ready();
        let button = Button::default();
        let mut lights = Lights::default();
        let mut frame = |status: &Status, now| lights.show(status, &button, now)[5];
        let job = |phase| {
            Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 1,
                phase,
                progress: 100,
            })
        };

        status.ports[0].operation = job(OperationPhase::Running);
        assert_eq!(frame(&status, 600), PURPLE);
        status.ports[0].operation = job(OperationPhase::Setup(iasis_protocol::StepKind::Activate));
        assert_eq!(frame(&status, 600), PURPLE);
        status.ports[0].operation = job(OperationPhase::Complete);
        let seen: [_; 7] = core::array::from_fn(|step| frame(&status, 1000 + step as u64 * 200));
        assert_eq!(seen, [GREEN, OFF, GREEN, OFF, GREEN, OFF, GREEN]);

        status.ports[0].operation = job(OperationPhase::Running);
        frame(&status, 3000);
        status.ports[0].operation = job(OperationPhase::Failed(iasis_protocol::StepKind::Restore));
        assert_eq!(frame(&status, 3000), RED);
        assert_eq!(frame(&status, 3200), OFF);
        assert_eq!(frame(&status, 4200), GREEN);

        status.ports[0].operation = job(OperationPhase::Running);
        frame(&status, 5000);
        status.ports[0].operation = job(OperationPhase::Unconfirmed(
            iasis_protocol::StepKind::Restore,
        ));
        assert_eq!(frame(&status, 5000), RED);

        // A pulled device leaves an empty port.
        let attached = status.ports[0];
        status.ports[0].operation = job(OperationPhase::Running);
        frame(&status, 7000);
        status.ports[0] = PortStatus {
            generation: attached.generation + 1,
            ..PortStatus::default()
        };
        assert_eq!(frame(&status, 7100), OFF);

        // A restore that had already ended before the panel saw it doesn't flicker.
        let mut lights = Lights::default();
        status.ports[0] = PortStatus {
            operation: job(OperationPhase::Failed(iasis_protocol::StepKind::Restore)),
            ..attached
        };
        assert_eq!(lights.show(&status, &Button::default(), 0)[5], GREEN);
    }

    #[test]
    fn a_failed_command_flickers_red_once_and_leaves_the_attachment_light() {
        let mut status = ready();
        let button = Button::default();
        let mut lights = Lights::default();
        let mut frame = |status: &Status, now| lights.show(status, &button, now)[5];
        status.ports[0].command_id = 1;
        status.ports[0].command_result = CommandResult::Pending;
        assert_eq!(frame(&status, 0), GREEN);
        status.ports[0].command_result =
            CommandResult::Failed(iasis_protocol::CommandError::Transmission);
        assert_eq!(frame(&status, 100), RED);
        assert_eq!(frame(&status, 300), OFF);
        assert_eq!(frame(&status, 1300), GREEN);
        assert_eq!(frame(&status, 1500), GREEN);
        status.ports[0].command_id = 2;
        assert_eq!(frame(&status, 2000), RED);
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
        let scaled = |brightness| frame.map(|pixel| dim(pixel, brightness));
        assert_eq!(scaled(BRIGHTNESS_DEFAULT), frame);
        assert_eq!(scaled(0), scaled(BRIGHTNESS_MIN));
        assert_eq!(scaled(255), scaled(BRIGHTNESS_MAX));
        assert_eq!(
            scaled(BRIGHTNESS_MIN),
            [[7, 0, 0], [0, 3, 0], [2, 2, 2], [0, 2, 5], [1, 0, 0], OFF]
        );
        assert_eq!(
            scaled(BRIGHTNESS_MAX)[..4],
            [[64, 0, 0], [0, 24, 0], [16, 16, 16], [0, 16, 48]]
        );
        assert_eq!(dim(PURPLE, BRIGHTNESS_MAX), [42, 0, 42]);
        for brightness in 0..=255 {
            for color in [[32, 32, 32], [0, 32, 0], PURPLE, RED, WHITE, OFF] {
                let pixel = dim(color, brightness);
                assert!(pixel.into_iter().map(u16::from).sum::<u16>() <= PIXEL_LIMIT);
            }
        }
    }

    #[test]
    fn dim_white_fades_between_its_two_levels_without_tinting_or_blinking() {
        let mut status = ready();
        status.settings.brightness = BRIGHTNESS_MIN;
        status.ports[0].request = Some(Request {
            action: PortAction::Dfu,
            at_ms: 0,
        });
        let mut lights = Lights::default();
        for (now, levels) in [
            (0, [1, 1, 1, 1]),
            (300, [2, 1, 1, 1]),
            (400, [2, 1, 2, 1]),
            (500, [2, 2, 2, 1]),
            (600, [2, 2, 2, 2]),
        ] {
            for level in levels {
                let pixels = lights.show(&status, &Button::default(), now);
                assert_eq!(pixels[5], [level; 3]);
                assert_eq!(pixels[4], [0, 3, 0]);
            }
        }
    }

    #[test]
    fn pulses_keep_their_hue_and_stay_within_their_brightness_limit() {
        for brightness in BRIGHTNESS_MIN..=BRIGHTNESS_MAX {
            for color in [WHITE, PURPLE] {
                let peak = dim(color, brightness);
                for threshold in DITHER {
                    let mut last = pulse(peak, 0, threshold);
                    assert!((1..=peak[0].div_ceil(4)).contains(&last[0]));
                    for time in 1..=PULSE_MS / 2 {
                        let next = pulse(peak, time, threshold);
                        assert_eq!(next, pulse(peak, PULSE_MS - time, threshold));
                        assert_eq!(next[0], next[2]);
                        assert_eq!(next[1], if color == WHITE { next[0] } else { 0 });
                        assert!((last[0]..=last[0] + 1).contains(&next[0]));
                        last = next;
                    }
                    assert_eq!(last, peak);
                }
            }
        }
    }

    #[test]
    fn the_lights_the_hub_shows_stay_within_the_pixel_limit() {
        let mut status = ready();
        status.settings.brightness = BRIGHTNESS_MAX;
        status.ports[4].observed = seen(AppleMode::Restore);
        let mut lights = Lights::default();
        for port in &mut status.ports[1..4] {
            *port = PortStatus::default();
        }
        for phase in [
            OperationPhase::Preparing,
            OperationPhase::Running,
            OperationPhase::Complete,
            OperationPhase::Unconfirmed(iasis_protocol::StepKind::Restore),
            OperationPhase::Failed(iasis_protocol::StepKind::Restore),
        ] {
            status.ports[4].operation = Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 1,
                phase,
                progress: 50,
            });
            for now in [0, 300, 600] {
                for pixel in lights.show(&status, &Button::default(), now) {
                    assert!(pixel.into_iter().map(u16::from).sum::<u16>() <= PIXEL_LIMIT);
                }
            }
        }
    }
}
