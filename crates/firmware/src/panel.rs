//! Front-panel LEDs in chain order, from the status LED through ports 5 to 1.

use crate::{button::Button, egg};
use iasis_protocol::{
    BRIGHTNESS_MAX, BRIGHTNESS_MIN, CommandResult, Gesture, Link, PORT_COUNT, Port, PortAction,
    PortState, PortStatus, Status,
};

const OFF: [u8; 3] = [0; 3];
const RED: [u8; 3] = [32, 0, 0];
const GREEN: [u8; 3] = [0, 12, 0];
const WHITE: [u8; 3] = [8, 8, 8];
const CYAN: [u8; 3] = [0, 14, 14];
const BLUE: [u8; 3] = [0, 8, 24];
const AMBER: [u8; 3] = [24, 10, 0];
const PURPLE: [u8; 3] = [24, 0, 24];
const PULSE_MS: u64 = 1200;
/// Spread the brighter frames across each group of four. Use the same threshold
/// for all channels so dim white and purple keep their hue.
const DITHER: [u8; 4] = [0, 2, 1, 3];

/// A self-powered USB device can have a link without a CC attachment. It
/// belongs on the panel even though it has no power allocation or actions.
pub(crate) fn present(port: &PortStatus) -> bool {
    port.occupied()
        || (port.enabled
            && port.state != PortState::Disabled
            && matches!(port.link, Some(Link::Usb2 | Link::Usb3)))
}

pub(crate) fn mask(status: &Status) -> u8 {
    let mut mask = 0;
    for (i, port) in status.ports.iter().enumerate() {
        mask |= u8::from(present(port)) << i;
    }
    mask
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Light {
    Steady([u8; 3]),
    Pulse([u8; 3]),
}

use Light::{Pulse, Steady};

fn light(port: &PortStatus, now: u64) -> Light {
    if port.error.is_some() || port.state == PortState::Fault {
        return Steady(RED);
    }
    if port.state == PortState::Supplying {
        return Steady(CYAN);
    }
    if !port.occupied() {
        return Steady(if present(port) { WHITE } else { OFF });
    }
    if port.operating() && !port.live_operation() {
        return Steady(PURPLE);
    }
    if port.state == PortState::WaitingPower {
        return Steady(AMBER.map(|value| value.div_ceil(2)));
    }
    if matches!(port.state, PortState::Ready | PortState::Contract)
        && !port.operating()
        && let Some(request) = port.mode_request()
    {
        if request.pending(now) {
            return Pulse(WHITE);
        }
        if request.action == PortAction::Dfu {
            return Steady(WHITE);
        }
    }
    match port.operation.map(|job| job.phase) {
        Some(phase) if phase.needs_attention() => Pulse(AMBER),
        Some(phase) if phase.active() => Pulse(PURPLE),
        Some(phase) if phase.succeeded() => Steady(GREEN),
        _ => Steady(WHITE),
    }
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
            if let Steady(color @ (RED | CYAN)) = light(&status.ports[index.index()], now) {
                pixels[5 - index.index()] = color;
            }
        }
        return pixels.map(scale);
    }
    let mut pixels = [OFF; 6];
    pixels[0] = if status.i2c_root_fault || status.input_fault {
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
            Gesture::Restart => AMBER,
            Gesture::Restore => PURPLE,
        }
    } else if status.host.is_some() {
        [0, 10, 2]
    } else {
        WHITE
    };
    pixels[0] = scale(pixels[0]);
    let marked = control.marked(status);
    let targeting = control.showing_targets();
    for index in Port::ALL {
        let selected = marked & (1 << index.index()) != 0;
        let level = |color: [u8; 3]| {
            if selected || matches!(color, RED | CYAN) {
                scale(color)
            } else {
                scale(color.map(|value| value.div_ceil(4)))
            }
        };
        pixels[5 - index.index()] = match light(&status.ports[index.index()], now) {
            // A target can still carry the result of its previous job.
            Steady(GREEN) | Pulse(AMBER) if targeting && selected => scale(WHITE),
            Steady(color) => level(color),
            Pulse(color) => pulse(level(color), now, threshold),
        };
    }
    pixels
}

/// Each on or off step of a failed command.
const FLICKER_MS: u64 = 200;
const FLICKERS: u64 = 3;

#[derive(Default)]
struct Failure {
    command_id: u32,
    started: Option<u64>,
}

#[derive(Default)]
pub struct Lights {
    step: usize,
    failures: [Failure; PORT_COUNT],
}

impl Lights {
    pub fn show(&mut self, status: &Status, button: &Button, now: u64) -> [[u8; 3]; 6] {
        let mut pixels = indicators(status, button, now, DITHER[self.step]);
        self.step = (self.step + 1) % DITHER.len();
        for (i, (last, port)) in self.failures.iter_mut().zip(&status.ports).enumerate() {
            if !matches!(port.attachment_result(), CommandResult::Failed(_)) {
                *last = Failure::default();
                continue;
            }
            if last.command_id != port.command_id {
                last.command_id = port.command_id;
                last.started = Some(now);
            }
            let Some(start) = last.started else { continue };
            let step = now.saturating_sub(start) / FLICKER_MS;
            if step >= 2 * FLICKERS || !port.powered_attachment() || port.operating() {
                last.started = None;
                continue;
            }
            pixels[5 - i] = if step.is_multiple_of(2) {
                dim(RED, status.settings.brightness)
            } else {
                OFF
            };
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{
        AppleMode, BRIGHTNESS_DEFAULT, DebugActions, HostSession, JobKind, Observed,
        OperationPhase, OperationStatus, Orientation, PortError, REQUEST_MS, Request,
        RestoreAccess, RestoreSelection, StepKind, Usb,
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

    fn job(phase: OperationPhase) -> Option<OperationStatus> {
        Some(OperationStatus {
            kind: JobKind::Restore,
            ecid: 1,
            phase,
            progress: 42,
        })
    }

    /// Lit, but below the full color in every lit channel.
    fn dimmed(pixel: [u8; 3], color: [u8; 3]) -> bool {
        pixel
            .iter()
            .zip(color)
            .all(|(&value, peak)| (peak == 0 && value == 0) || (value > 0 && value < peak))
    }

    #[test]
    fn each_port_light_means_what_the_board_readme_says() {
        use OperationPhase::*;
        // DFU over USB, DFU and restart, as a Mac's DFU port lists them.
        let ready = PortStatus {
            state: PortState::Contract,
            debug_actions: DebugActions::Listed([
                0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ]),
            ..PortStatus::default()
        };
        let empty = |state| PortStatus {
            state,
            ..PortStatus::default()
        };
        let ready_in = |state| PortStatus { state, ..ready };
        let listing = |debug_actions| PortStatus {
            debug_actions,
            ..ready
        };
        let seeing = |usb| PortStatus {
            observed: Some(Observed { usb, ecid: Some(1) }),
            ..ready
        };
        let asked = |action, port| PortStatus {
            request: Some(Request { action, at_ms: 0 }),
            ..port
        };
        let job = |phase, port| PortStatus {
            operation: Some(OperationStatus {
                kind: JobKind::Restore,
                ecid: 1,
                phase,
                progress: 42,
            }),
            ..port
        };
        let faulted = |port| PortStatus {
            error: Some(PortError::Voltage),
            ..port
        };
        let (dfu, booted) = (Usb::Apple(AppleMode::Dfu), Usb::Apple(AppleMode::Booted));
        // A Lightning iPad that answers no Apple debug but can enter recovery through its
        // host.
        let paired = PortStatus {
            debug_actions: DebugActions::Silent,
            restore_access: RestoreAccess::EnterRecovery,
            ecid: Some(1),
            ..seeing(booted)
        };
        // Details left over from the last device.
        let stale = PortStatus {
            state: PortState::Unattached,
            ..asked(PortAction::Dfu, job(Complete, seeing(dfu)))
        };
        let link = PortStatus {
            enabled: true,
            link: Some(Link::Usb2),
            ..stale
        };
        let waiting = PortStatus {
            orientation: Some(Orientation::Cc1),
            ..empty(PortState::WaitingPower)
        };
        let amber = Steady([12, 5, 0]);
        for (index, (port, shown)) in [
            (stale, Steady(OFF)),
            (link, Steady(WHITE)),
            (
                PortStatus {
                    enabled: false,
                    ..link
                },
                Steady(OFF),
            ),
            (
                PortStatus {
                    link: Some(Link::Down),
                    ..link
                },
                Steady(OFF),
            ),
            (empty(PortState::Disabled), Steady(OFF)),
            (empty(PortState::Supplying), Steady(CYAN)),
            (empty(PortState::Discharging), Steady(OFF)),
            (empty(PortState::WaitingPower), Steady(OFF)),
            (waiting, amber),
            (faulted(empty(PortState::Unattached)), Steady(RED)),
            (empty(PortState::Fault), Steady(RED)),
            (faulted(job(Running, seeing(Usb::Absent))), Steady(RED)),
            (listing(DebugActions::Pending), Steady(WHITE)),
            (ready_in(PortState::Ready), Steady(WHITE)),
            (ready, Steady(WHITE)),
            (paired, Steady(WHITE)),
            (job(Complete, paired), Steady(GREEN)),
            (job(ShuttingDown, ready), Steady(GREEN)),
            // Only DFU enumeration confirms a DFU request.
            (asked(PortAction::Dfu, ready), Pulse(WHITE)),
            (asked(PortAction::Dfu, seeing(booted)), Pulse(WHITE)),
            (
                asked(PortAction::Dfu, seeing(Usb::Apple(AppleMode::PortDfu))),
                Pulse(WHITE),
            ),
            (
                asked(PortAction::Dfu, seeing(Usb::Apple(AppleMode::Kis))),
                Pulse(WHITE),
            ),
            (
                asked(PortAction::Dfu, seeing(Usb::Apple(AppleMode::KisDfu))),
                Steady(WHITE),
            ),
            (asked(PortAction::Restart, seeing(dfu)), Pulse(WHITE)),
            (job(Preparing, seeing(dfu)), Pulse(PURPLE)),
            (job(Running, seeing(Usb::Absent)), Pulse(PURPLE)),
            // The host's report is missing. The job still owns the port.
            (job(Running, ready), Steady(PURPLE)),
            (job(Complete, seeing(Usb::Absent)), Steady(GREEN)),
            (
                job(Failed(StepKind::Restore), seeing(Usb::Absent)),
                Pulse(AMBER),
            ),
            (job(Trust, seeing(booted)), Pulse(AMBER)),
            (job(Unlock, seeing(booted)), Pulse(AMBER)),
            (job(Unlock, ready), Steady(PURPLE)),
            (
                job(OnDevice(StepKind::Activate), seeing(booted)),
                Pulse(AMBER),
            ),
            (job(Unconfirmed(StepKind::Restore), ready), Pulse(AMBER)),
            (
                job(Failed(StepKind::RequestEnrollment), ready),
                Pulse(AMBER),
            ),
            (asked(PortAction::Dfu, job(NotStarted, ready)), Pulse(WHITE)),
            (faulted(job(Unlock, seeing(booted))), Steady(RED)),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(light(&port, 0), shown, "case {index}");
        }
        assert!(job(Running, ready).operating());
        assert_eq!(
            light(&asked(PortAction::Dfu, ready), REQUEST_MS),
            Steady(WHITE)
        );
    }

    #[test]
    fn unselected_ports_dim_and_faults_and_supplies_stay_bright() {
        let mut status = ready();
        status.ports[2].state = PortState::Supplying;
        status.ports[3].state = PortState::Fault;
        status.ports[4].state = PortState::Unattached;
        let mut button = Button::default();
        let all = steady(&status);
        assert_eq!(all[1..], [OFF, RED, CYAN, WHITE, WHITE]);
        for now in (0..3600).step_by(30) {
            assert_eq!(indicators(&status, &button, now), all);
        }
        button.selected = Some(Port::ALL[1]);
        let pixels = indicators(&status, &button, 0);
        assert_eq!(pixels[0], all[0]);
        assert_eq!(pixels[1..3], [OFF, RED]);
        assert_eq!(pixels[4], WHITE);
        assert_eq!(pixels[3], CYAN);
        assert!(dimmed(pixels[5], WHITE));

        status.settings.brightness = BRIGHTNESS_MIN;
        let pixels = indicators(&status, &button, 0);
        assert!(dimmed(pixels[5], pixels[4]));
    }

    #[test]
    fn the_status_light_shows_the_host_action_confirmation_and_hub_faults() {
        let mut status = ready();
        assert_eq!(steady(&status)[0], WHITE);
        status.host = host(false);
        let connected = steady(&status)[0];
        assert_ne!(connected, WHITE);
        status.host = host(true);
        status.ports[0].restore_access = RestoreAccess::EnterDfu;
        status.ports[0].operation = job(OperationPhase::Complete);
        status.ports[2].operation = job(OperationPhase::Failed(StepKind::Restore));
        let mut button = Button::default();
        let mut now = 0;
        let mut sample = |button: &mut Button, status: &Status, selection, down, elapsed| {
            now += elapsed;
            button.sample(status, selection, down, false, now);
            now
        };
        sample(&mut button, &status, None, false, 1);
        sample(&mut button, &status, None, true, 10);
        let pressed = sample(&mut button, &status, None, true, 40);
        assert_eq!(indicators(&status, &button, pressed)[0], connected);
        assert_eq!(indicators(&status, &button, pressed)[5], GREEN);
        let opened = sample(&mut button, &status, None, true, 500);
        let targets = indicators(&status, &button, opened);
        assert_eq!(targets[0], BLUE);
        assert_eq!(targets[5], WHITE);
        assert_eq!(targets[3], WHITE);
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

        status.ports[0].restore_access = RestoreAccess::InDfu;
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
        assert_eq!(pixels[5], WHITE);
        assert!(dimmed(pixels[4], WHITE));
        assert!(dimmed(indicators(&status, &button, 8400)[0], PURPLE));
        // Cancelling the prompt restores the results without consuming them.
        for down in [true, false] {
            sample(&mut button, &status, None, down, 10);
            sample(&mut button, &status, None, down, 40);
        }
        let cancelled = indicators(&status, &button, PULSE_MS / 2);
        assert_eq!(cancelled[0], connected);
        assert_eq!(cancelled[5], GREEN);
        assert_eq!(cancelled[3], AMBER);
        status.input_fault = true;
        assert_eq!(indicators(&status, &button, 8000)[0], RED);
    }

    #[test]
    fn a_pulsing_light_rises_to_its_color_and_a_held_one_stays_there() {
        let mut status = ready();
        status.ports[0].request = Some(Request {
            action: PortAction::Dfu,
            at_ms: 0,
        });
        status.ports[1].operation = job(OperationPhase::Running);
        status.ports[1].observed = seen(AppleMode::Restore);
        // A missing host report holds the light.
        status.ports[2].operation = job(OperationPhase::Running);
        let frames = [0, 300, 600, 900].map(|now| indicators(&status, &Button::default(), now));
        for (light, color) in [(5, WHITE), (4, PURPLE)] {
            assert!(dimmed(frames[0][light], color));
            assert_eq!(frames[2][light], color);
        }
        for frame in frames {
            assert_eq!(frame[3], PURPLE);
        }
    }

    #[test]
    fn an_outcome_cannot_cover_a_fault_or_follow_a_device_to_its_replacement() {
        let mut status = ready();
        for port in &mut status.ports {
            port.operation = job(OperationPhase::Running);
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
        assert_eq!(pixels[4], WHITE);
        assert_eq!(pixels[3], OFF);
        assert_eq!(pixels[2], PURPLE);
        assert_eq!(pixels[1], GREEN);
        // An active cable can stay attached when a different target arrives.
        status.ports[4].operation = None;
        status.ports[4].debug_actions = DebugActions::Silent;
        let next = lights.show(&status, &Button::default(), 500);
        assert_eq!(next[3], OFF);
        assert_eq!(next[1], WHITE);
    }

    #[test]
    fn success_and_attention_last_until_the_job_or_attachment_changes() {
        let mut status = ready();
        let button = Button::default();
        let mut lights = Lights::default();
        let mut frame = |status: &Status, now| lights.show(status, &button, now)[5];
        let done = 2 * FLICKERS * FLICKER_MS;
        for (start, outcome) in [
            (1000, OperationPhase::Complete),
            (5000, OperationPhase::Failed(StepKind::Activate)),
            (9600, OperationPhase::Unconfirmed(StepKind::Restore)),
        ] {
            status.ports[0].operation = job(OperationPhase::Running);
            assert_eq!(frame(&status, start - 200), PURPLE);
            // Setup continues the same job.
            status.ports[0].operation = job(OperationPhase::Setup(StepKind::Activate));
            assert_eq!(frame(&status, start - 100), PURPLE);
            status.ports[0].operation = job(outcome);
            if outcome == OperationPhase::Complete {
                assert_eq!(frame(&status, start), GREEN);
                assert_eq!(frame(&status, start + FLICKER_MS), GREEN);
                assert_eq!(frame(&status, start + done), GREEN);
            } else {
                assert!(dimmed(frame(&status, start), AMBER));
                let next = start.next_multiple_of(PULSE_MS);
                assert_eq!(frame(&status, next + PULSE_MS / 2), AMBER);
                assert!(dimmed(frame(&status, next + 2 * PULSE_MS), AMBER));
            }
        }

        // A pulled device leaves an empty port.
        let attached = status.ports[0];
        status.ports[0].operation = job(OperationPhase::Running);
        frame(&status, 13_000);
        status.ports[0] = PortStatus {
            generation: attached.generation + 1,
            ..PortStatus::default()
        };
        assert_eq!(frame(&status, 13_100), OFF);

        // The first report can arrive after the job ended.
        let mut lights = Lights::default();
        status.ports[0] = PortStatus {
            operation: job(OperationPhase::Failed(StepKind::Restore)),
            ..attached
        };
        assert_eq!(lights.show(&status, &button, 120_600)[5], AMBER);
        status.ports[0].operation = job(OperationPhase::Complete);
        assert_eq!(lights.show(&status, &button, 120_650)[5], GREEN);
        status.ports[0].operation = None;
        assert_eq!(lights.show(&status, &button, 120_700)[5], WHITE);
    }

    #[test]
    fn a_failed_command_flickers_red_once_and_leaves_the_attachment_light() {
        let mut status = ready();
        let button = Button::default();
        let mut lights = Lights::default();
        let mut frame = |status: &Status, now| lights.show(status, &button, now)[5];
        status.ports[0].command_id = 1;
        status.ports[0].command_result = CommandResult::Pending;
        assert_eq!(frame(&status, 0), WHITE);
        status.ports[0].command_result =
            CommandResult::Failed(iasis_protocol::CommandError::Transmission);
        assert_eq!(frame(&status, 100), RED);
        assert_eq!(frame(&status, 300), OFF);
        assert_eq!(frame(&status, 1300), WHITE);
        assert_eq!(frame(&status, 1500), WHITE);
        status.ports[0].command_id = 2;
        assert_eq!(frame(&status, 2000), RED);
    }

    #[test]
    fn a_fault_stays_red_through_the_easter_egg() {
        let mut status = ready();
        status.ports[3].state = PortState::Fault;
        let mut button = Button::default();
        for (down, now) in [(false, 1), (true, 10), (true, 40), (true, 10_010)] {
            button.sample(&status, None, down, false, now);
        }
        assert!(button.egg(10_010).is_some());
        for now in (10_010..12_410).step_by(100) {
            assert_eq!(indicators(&status, &button, now)[2], RED);
        }
    }

    #[test]
    fn brightness_scales_from_the_default_within_the_pixel_limit() {
        let frame = [RED, GREEN, WHITE, BLUE, AMBER, PURPLE];
        let scaled = |brightness| frame.map(|pixel| dim(pixel, brightness));
        assert_eq!(scaled(BRIGHTNESS_DEFAULT), frame);
        assert_eq!(scaled(0), scaled(BRIGHTNESS_MIN));
        assert_eq!(scaled(255), scaled(BRIGHTNESS_MAX));
        for ((low, high), color) in scaled(BRIGHTNESS_MIN)
            .iter()
            .zip(scaled(BRIGHTNESS_MAX))
            .zip(frame)
        {
            assert!(dimmed(*low, color));
            assert!(
                high.iter()
                    .zip(color)
                    .all(|(&value, peak)| value > peak || peak == 0)
            );
        }
        // The dimmest pulse step stays lit.
        assert_eq!(dim([1, 0, 0], BRIGHTNESS_MIN), [1, 0, 0]);
        for brightness in 0..=255 {
            for color in [[32, 32, 32], [0, 32, 0], PURPLE, RED, WHITE, OFF] {
                let pixel = dim(color, brightness);
                assert!(pixel.into_iter().map(u16::from).sum::<u16>() <= PIXEL_LIMIT);
            }
        }
    }

    #[test]
    fn pulses_keep_their_hue_and_stay_lit_at_every_brightness() {
        for brightness in BRIGHTNESS_MIN..=BRIGHTNESS_MAX {
            for color in [WHITE, PURPLE] {
                let peak = dim(color, brightness);
                for threshold in DITHER {
                    for time in 0..PULSE_MS {
                        let level = pulse(peak, time, threshold);
                        assert!((1..=peak[0]).contains(&level[0]));
                        assert_eq!(level[2], level[0]);
                        assert_eq!(level[1], if color == WHITE { level[0] } else { 0 });
                    }
                    assert_eq!(pulse(peak, PULSE_MS / 2, threshold), peak);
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
            OperationPhase::Unconfirmed(StepKind::Restore),
            OperationPhase::Failed(StepKind::Restore),
        ] {
            status.ports[4].operation = job(phase);
            for now in [0, 300, 600] {
                for pixel in lights.show(&status, &Button::default(), now) {
                    assert!(pixel.into_iter().map(u16::from).sum::<u16>() <= PIXEL_LIMIT);
                }
            }
        }
    }
}
