//! Status and button feedback on the 128×64 screen.

use core::fmt::Write;

use embedded_graphics::{
    mono_font::{
        MonoTextStyle,
        ascii::{FONT_5X8, FONT_6X10},
    },
    pixelcolor::BinaryColor,
    prelude::*,
    primitives::{Line, PrimitiveStyle, Rectangle},
    text::{Baseline, Text},
};
use heapless::{String, Vec};
use iasis_protocol::{
    AppleMode, CommandResult, Gesture, JobKind, Label, Link, OperationPhase, Port, PortAction,
    PortState, PortStatus, PowerAgreement, Status, StepKind, Supply, Usb,
};

use crate::{
    button::{Button, IDLE_MS},
    egg, panel,
};

pub const SIZE: Size = Size::new(128, 64);
pub const FRAME_MS: u64 = 200;
const ON: BinaryColor = BinaryColor::On;
const OFF: BinaryColor = BinaryColor::Off;

// Leave a lit pixel above and below each icon in the title bar.
const NETWORK: &[&str] = &[
    "...###...",
    "...#.#...",
    "...###...",
    "....#....",
    ".#######.",
    ".#.....#.",
    "###...###",
    "#.#...#.#",
    "###...###",
];
const USB: &[&str] = &[
    "....#....",
    "...###...",
    "....#..##",
    "##..#..##",
    "##..#.#..",
    "..#.##...",
    "...##....",
    "....#....",
    "...###...",
];
const PLUG: &[&str] = &[
    ".#.#.", ".#.#.", "#####", "#...#", "#...#", "#...#", ".###.", "..#..", "..#..",
];

const TAG: &[&str] = &[
    "######...",
    "#.....#..",
    "#.#....#.",
    "#.......#",
    "#......#.",
    "#.....#..",
    "######...",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Face {
    Idle,
    Blink,
    Busy(u8),
    Fault,
}

#[derive(Debug, PartialEq, Eq)]
enum Details {
    All {
        voltages: [String<4>; 5],
        summary: String<32>,
    },
    Port {
        label: Label,
        voltage: String<4>,
        line: String<32>,
    },
    Actions {
        choices: Vec<Gesture, 3>,
        selected: Gesture,
        other_dfu_port: bool,
    },
    Message([String<32>; 2]),
}

pub struct View {
    pub due: u64,
    pub egg: Option<u64>,
    pub ports: u8,
    filled: bool,
    pub connected: bool,
    internet_sharing: bool,
    name: Label,
    external: bool,
    face: Face,
    /// USB link speed in bars (1 for USB 2, 2 for USB 3).
    bars: [u8; 5],
    /// Status label and progress bar width in pixels.
    columns: [(&'static str, u32); 5],
    details: Details,
}

/// A change here wakes the screen. Host sessions and device reports are left out because they
/// come and go as the host sleeps and wakes. Its CC connection and jobs outlast them.
#[derive(Clone, Copy, PartialEq, Eq)]
struct WakeState {
    ports: u8,
    phases: [Option<OperationPhase>; 5],
    host: bool,
    external: bool,
    fault: bool,
}

/// Static OLED pixels age unevenly, so the screen sleeps when nothing needs it. The port
/// lights keep showing state.
#[derive(Default)]
pub struct Sleep {
    state: Option<WakeState>,
    changed: u64,
}

impl Sleep {
    /// Stay lit during a live operation or identification, and for `IDLE_MS` after a press
    /// or a change to the wake state.
    pub fn lit(&mut self, status: &Status, button: &Button, now: u64) -> bool {
        let state = WakeState {
            ports: panel::mask(status),
            phases: status
                .ports
                .each_ref()
                .map(|port| port.operation.map(|job| job.phase)),
            host: status.upstream_orientation.is_some(),
            external: status.supply == Supply::External,
            fault: faulted(status),
        };
        if self.state != Some(state) {
            self.state = Some(state);
            self.changed = now;
        }
        status.ports.iter().any(PortStatus::live_operation)
            || button.identifying()
            || now.saturating_sub(self.changed.max(button.touched())) < IDLE_MS
    }
}

impl View {
    /// SSD1306 pages span 8 rows. The title bar and highlights share page 1. Details start
    /// on page 5.
    pub fn changed_pages(&self, previous: Option<&Self>) -> u8 {
        let Some(old) = previous else { return 0xff };
        if self.egg != old.egg {
            return 0xff;
        }
        let mut pages = 0;
        if (
            self.name,
            self.external,
            self.connected,
            self.internet_sharing,
            self.face,
        ) != (
            old.name,
            old.external,
            old.connected,
            old.internet_sharing,
            old.face,
        ) {
            pages |= 0b0000_0011;
        }
        if (self.ports, self.filled, self.bars) != (old.ports, old.filled, old.bars) {
            pages |= 0b0000_0110;
        }
        if self.columns != old.columns {
            pages |= 0b0001_1000;
        }
        if self.details != old.details {
            pages |= 0b1110_0000;
        }
        pages
    }
}

pub fn view(status: &Status, button: &Button, now: u64) -> View {
    let columns = status
        .ports
        .each_ref()
        .map(|port| (label(port, now), progress_width(port)));
    let restoring = status.ports.iter().any(PortStatus::live_operation);
    let face = if faulted(status) {
        Face::Fault
    } else if restoring {
        Face::Busy((now / FRAME_MS % 3) as u8)
    } else if now % 6000 >= 5800 {
        Face::Blink
    } else {
        Face::Idle
    };
    let egg = button.egg(now);
    View {
        due: now + egg.map_or(FRAME_MS, |played| egg::FRAME_MS - played % egg::FRAME_MS),
        name: status.settings.name,
        egg: egg.map(|played| played / egg::FRAME_MS),
        ports: button.marked(status),
        filled: button.selected.is_some() || button.showing_targets(),
        connected: status.host.is_some(),
        internet_sharing: status.host.is_some_and(|host| host.internet_sharing),
        external: status.supply == Supply::External,
        face,
        bars: status.ports.each_ref().map(|port| match port.link {
            Some(Link::Usb2) => 1,
            Some(Link::Usb3) => 2,
            _ => 0,
        }),
        columns,
        details: details(status, button, now, restoring),
    }
}

fn details(status: &Status, button: &Button, now: u64, restoring: bool) -> Details {
    let selected = button.selected.map(|port| &status.ports[port.index()]);
    if status.i2c_root_fault {
        message("I2C fault", "Targets off")
    } else if status.input_fault {
        message("Power fault", "Targets off")
    } else if let Some(selection) = button.confirmation() {
        let count = selection.ecids.iter().filter(|&&id| id != 0).count();
        let noun = if count == 1 { "device" } else { "devices" };
        let mut question = String::<32>::new();
        write!(question, "Erase {count} {noun}?").unwrap();
        message(&question, "Hold 3s / tap cancel")
    } else if button.identifying() {
        message("Identifying devices", "Tap to cancel")
    } else if let Some(action) = button.action() {
        Details::Actions {
            choices: button.actions().collect(),
            selected: action,
            other_dfu_port: action == Gesture::Restart
                && selected.is_some_and(PortStatus::dfu_on_another_port),
        }
    } else if let Some(fault) = selected.and_then(fault) {
        message(fault, "")
    } else if let Some(notice) = button.notice(now) {
        let (first, second) = notice.split_once('\n').unwrap_or((notice, ""));
        message(first, second)
    } else if let Some(index) = button.selected {
        port_details(status, index)
    } else {
        Details::All {
            voltages: status.ports.each_ref().map(voltage),
            summary: overview(status, restoring),
        }
    }
}

fn message(first: &str, second: &str) -> Details {
    Details::Message([first.try_into().unwrap(), second.try_into().unwrap()])
}

fn voltage(port: &PortStatus) -> String<4> {
    let mut cell = String::new();
    if let Some(mv) = port.vbus_mv.map(u32::from)
        && port.occupied()
        && port.supply == Supply::External
    {
        if mv >= 9950 {
            write!(cell, "{}V", (mv + 500) / 1000).unwrap();
        } else {
            tenths(&mut cell, mv);
        }
    }
    cell
}

fn faulted(status: &Status) -> bool {
    status.i2c_root_fault || status.input_fault || status.ports.iter().any(attention)
}

fn attention(port: &PortStatus) -> bool {
    port.error.is_some()
        || port.state == PortState::Fault
        || port
            .operation
            .is_some_and(|job| job.phase.needs_attention())
}

fn fetching(port: &PortStatus) -> Option<u8> {
    port.fetch.filter(|_| {
        port.operation
            .is_some_and(|job| job.phase == OperationPhase::Preparing)
    })
}

fn progress_width(port: &PortStatus) -> u32 {
    if !port.live_operation() || attention(port) {
        return 0;
    }
    let (percent, limit) = match (fetching(port), port.operation) {
        (Some(percent), _) => (percent, 23),
        (_, Some(job)) if job.phase == OperationPhase::Running => (job.progress, 22),
        _ => return 0,
    };
    (u32::from(percent) * 23).div_ceil(100).min(limit)
}

fn label(port: &PortStatus, now: u64) -> &'static str {
    if port.error.is_some() || port.state == PortState::Fault {
        return "FAIL";
    }
    if !port.occupied() {
        return if panel::present(port) {
            "CONN"
        } else if port.state == PortState::Disabled {
            "OFF"
        } else {
            "--"
        };
    }
    if port.state == PortState::WaitingPower {
        return "WAIT";
    }
    if !port.operating()
        && let Some(request) = port.mode_request()
    {
        if request.pending(now) {
            return "BUSY";
        }
        if request.action == PortAction::Dfu {
            return "UNKN";
        }
    }
    if let Some(job) = port.operation {
        use OperationPhase::*;
        return match job.phase {
            phase if phase.active() && !port.live_operation() => "SYNC",
            Preflight | Preparing | Running | Restarting => "REST",
            Setup(_) => "SET",
            Trust | Unlock | OnDevice(_) => "ACT!",
            Complete | ShuttingDown => "DONE",
            Unconfirmed(_) => "UNKN",
            EraseFailed | NotStarted | Failed(_) => "FAIL",
        };
    }
    if matches!(port.state, PortState::Ready | PortState::Contract) {
        let usb = port.observed.map(|seen| seen.usb);
        match usb {
            Some(Usb::Apple(AppleMode::Dfu | AppleMode::KisDfu)) => return "DFU",
            Some(Usb::Apple(AppleMode::Recovery)) => return "REC",
            _ => {}
        }
        if port.attachment_result() == CommandResult::Pending {
            return "BUSY";
        }
    }
    match port.state {
        PortState::Disabled => "OFF",
        PortState::WaitingPower => "WAIT",
        PortState::Supplying => "PSU",
        PortState::Unattached => "--",
        PortState::Contract if port.supply == Supply::External => "PD",
        PortState::Ready
        | PortState::Contract
        | PortState::Debouncing
        | PortState::Starting
        | PortState::Discharging => "CONN",
        PortState::Fault => "FAIL",
    }
}

fn fault(port: &PortStatus) -> Option<&'static str> {
    port.error
        .map(|error| error.text())
        .or((port.state == PortState::Fault).then_some("Port fault"))
}

fn watts(milliwatts: u32) -> u32 {
    (milliwatts + 500) / 1000
}

fn port_details(status: &Status, index: Port) -> Details {
    use OperationPhase::*;
    let port = &status.ports[index.index()];
    let show = |line| Details::Port {
        label: status.settings.port_labels[index.index()],
        voltage: voltage(port),
        line,
    };
    let Some(job) = port
        .operation
        .filter(|_| port.occupied() && port.state != PortState::WaitingPower)
    else {
        return show(power_line(status, port));
    };
    let mut line = String::new();
    if port.live_operation()
        && let Some(percent) = fetching(port)
    {
        write!(line, "Fetching image {percent}%").unwrap();
        return show(line);
    }
    let revive = job.kind == JobKind::Revive;
    let text = match job.phase {
        phase if phase.active() && !port.live_operation() => "Awaiting host report",
        Preflight | Preparing if revive => "Preparing revive",
        Preflight | Preparing => "Preparing restore",
        Running if revive => "Reviving",
        Running => "Restoring",
        Restarting => "Restarting",
        ShuttingDown => "Shutting down",
        Trust => "Tap Trust on device",
        Unlock => "Unlock device",
        Setup(_) => "Advancing setup",
        // DONE stays in the port column while the power details become available again.
        Complete => return show(power_line(status, port)),
        EraseFailed => "Erase failed",
        NotStarted if revive => "Revive did not start",
        NotStarted => "Restore did not start",
        Failed(StepKind::Restore) => "Restore failed",
        Failed(StepKind::Revive) => "Revive failed",
        Failed(_) => "Setup failed",
        Unconfirmed(StepKind::Restore) => "Restore unconfirmed",
        Unconfirmed(StepKind::Revive) => "Revive unconfirmed",
        Unconfirmed(_) => "Setup unconfirmed",
        OnDevice(_) => "Check device",
    };
    if job.kind == JobKind::Restore
        && let Failed(step) | Unconfirmed(step) | OnDevice(step) = job.phase
        && !matches!(step, StepKind::Restore | StepKind::Revive)
    {
        return message("Restored", text);
    }
    line.push_str(text).unwrap();
    if job.phase == Running && port.live_operation() && job.progress > 0 {
        write!(line, " {}%", job.progress.min(99)).unwrap();
    }
    show(line)
}

fn power_line(status: &Status, port: &PortStatus) -> String<32> {
    let mut line = String::new();
    if !port.occupied() && panel::present(port) {
        line.push_str(if port.link == Some(Link::Usb3) {
            "USB 3"
        } else {
            "USB 2"
        })
        .unwrap();
    } else if port.state == PortState::WaitingPower && status.supply != Supply::External {
        line.push_str("Connect external power").unwrap();
    } else if let Some(power) = port.power() {
        let (mv, ma) = (power.millivolts, power.milliamps);
        match power.agreement {
            PowerAgreement::Pd => line.push_str("PD ").unwrap(),
            PowerAgreement::TypeC => line.push_str("USB-C ").unwrap(),
            PowerAgreement::Supply => line.push_str("SUPPLY ").unwrap(),
        }
        iasis_pd::write_voltage(&mut line, mv).unwrap();
        line.push(' ').unwrap();
        iasis_pd::write_current(&mut line, ma).unwrap();
        if power.agreement == PowerAgreement::Pd {
            line.push_str(" (").unwrap();
            iasis_pd::write_power(&mut line, power.milliwatts()).unwrap();
            line.push(')').unwrap();
        }
    } else if port.supply == Supply::HostPresence {
        host(&mut line, status, port.vbus_mv);
    }
    line
}

/// A measured voltage, to tell it from an agreed one.
fn tenths<const N: usize>(out: &mut String<N>, mv: u32) {
    let tenths = (mv + 50) / 100;
    write!(out, "{}.{}V", tenths / 10, tenths % 10).unwrap();
}

/// What the ports on host power share, named as the connector is. HOST only takes 5 V and
/// the board doesn't sample it, so the voltage is what reaches a port.
fn host(line: &mut String<32>, status: &Status, vbus_mv: Option<u16>) {
    line.push_str("HOST ").unwrap();
    if let Some(mv) = vbus_mv {
        tenths(line, mv.into());
        line.push(' ').unwrap();
    }
    iasis_pd::write_current(line, status.host_limit_ma).unwrap();
}

fn overview(status: &Status, restoring: bool) -> String<32> {
    let mut line = String::new();
    if status.supply != Supply::External
        && let Some(error) = status.upstream_error
    {
        line.push_str(error.text()).unwrap();
    } else if status.supply == Supply::Off {
        line.push_str("Target power off").unwrap();
    } else if restoring
        && let Some(seconds) = status.host.and_then(|host| host.restore_remaining_secs)
    {
        if status.supply == Supply::External {
            budget(&mut line, status);
            line.push_str("   ").unwrap();
        }
        if seconds < 60 {
            line.push_str("<1 min left").unwrap();
        } else {
            let minutes = seconds.saturating_add(30) / 60;
            write!(line, "{minutes} min left").unwrap();
        }
    } else if status.supply == Supply::HostPresence && status.host_power_short {
        line.push_str("Connect external power").unwrap();
    } else if status.supply == Supply::HostPresence {
        // The limiter and each port's switch drop a little, so the highest reading is nearest
        // the shared rail.
        let rail = status
            .ports
            .iter()
            .filter(|port| port.supply == Supply::HostPresence);
        host(
            &mut line,
            status,
            rail.filter_map(|port| port.vbus_mv).max(),
        );
    } else if status.supply == Supply::External {
        if let Some(mv) = status.bus_mv {
            write!(line, "{}.{}V  ", mv / 1000, mv % 1000 / 100).unwrap();
        }
        budget(&mut line, status);
    }
    line
}

fn budget(line: &mut String<32>, status: &Status) {
    write!(
        line,
        "{}/{}W",
        watts(status.reserved_mw()),
        watts(status.power_budget_mw)
    )
    .unwrap();
}

fn name(action: Gesture) -> &'static str {
    match action {
        Gesture::Dfu => "DFU",
        Gesture::Restart => "Restart",
        Gesture::Restore => "Restore",
    }
}

pub fn draw<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    view: &View,
) -> Result<(), D::Error> {
    if let Some(frame) = view.egg {
        return egg::draw(target, frame);
    }
    target.clear(OFF)?;
    fill(target, 0, 0, 128, 11)?;
    face(target, view.face)?;
    let title = view.name.as_str();
    text(
        target,
        if title.is_empty() { "Iasis" } else { title },
        18,
        1,
        true,
        OFF,
    )?;
    let mut right = 127;
    for (shown, rows) in [
        (view.external, PLUG),
        (view.connected, USB),
        (view.internet_sharing, NETWORK),
    ] {
        if shown {
            right -= rows[0].len() as i32;
            glyph(target, rows, right, 1, OFF)?;
            right -= 2;
        }
    }
    for physical in Port::ALL {
        let x = physical.index() as i32 * 26;
        let (value, progress) = view.columns[physical.index()];
        let marked = view.ports & (1 << physical.index()) != 0;
        let filled = marked && view.filled;
        if filled {
            fill(target, x, 14, 23, 10)?;
        } else if marked {
            outline(target, x, 14, 23, 10)?;
        }
        let ink = if filled { OFF } else { ON };
        text(
            target,
            ["1", "2", "3", "4", "5"][physical.index()],
            x + 9,
            15,
            true,
            ink,
        )?;
        for bar in 0..i32::from(view.bars[physical.index()]) {
            let (left, top) = (x + 16 + bar * 3, 19 - bar * 3);
            line(target, (left, top), (left, 21), ink)?;
            line(target, (left + 1, top), (left + 1, 21), ink)?;
        }
        text(
            target,
            value,
            x + (23 - width(value, true)) / 2,
            26,
            true,
            ON,
        )?;
        if progress > 0 {
            fill(target, x, 36, progress, 2)?;
        }
    }
    line(target, (0, 39), (127, 39), ON)?;
    draw_details(target, &view.details)
}

fn draw_details<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    details: &Details,
) -> Result<(), D::Error> {
    match details {
        Details::All { voltages, summary } => {
            for (index, cell) in voltages.iter().enumerate() {
                let x = index as i32 * 26 + (23 - width(cell, true)) / 2;
                text(target, cell, x, 42, true, ON)?;
            }
            let empty = voltages.iter().all(|v| v.is_empty());
            centered(target, summary, if empty { 48 } else { 54 }, true)
        }
        Details::Port {
            label,
            voltage,
            line,
        } => {
            let label = label.as_str();
            if label.is_empty() {
                centered(target, voltage, 42, true)?;
            } else {
                glyph(target, TAG, 1, 43, ON)?;
                let right = 127 - width(voltage, true);
                let small = 13 + width(label, false) + 4 > right;
                text(target, label, 13, 41, small, ON)?;
                text(target, voltage, right, 42, true, ON)?;
            }
            let empty = label.is_empty() && voltage.is_empty();
            centered(target, line, if empty { 48 } else { 54 }, true)
        }
        Details::Message([first, second]) => {
            centered(
                target,
                first,
                if second.is_empty() { 47 } else { 41 },
                false,
            )?;
            centered(target, second, 54, true)
        }
        Details::Actions {
            choices: actions,
            selected,
            other_dfu_port,
        } => {
            let top = if *other_dfu_port {
                centered(target, "Use target's DFU port", 41, true)?;
                50
            } else {
                45
            };
            let width = |label: &str| width(label, false);
            let total = actions
                .iter()
                .map(|action| width(name(*action)))
                .sum::<i32>()
                + width("<");
            let gap = (SIZE.width as i32 - total) / (actions.len() as i32 + 2);
            let mut x = gap;
            for &action in actions {
                let label = name(action);
                let active = action == *selected;
                if active {
                    fill(target, x - 2, top, width(label) as u32 + 4, 14)?;
                }
                text(
                    target,
                    label,
                    x,
                    top + 2,
                    false,
                    if active { OFF } else { ON },
                )?;
                x += width(label) + gap;
            }
            text(target, "<", x, top + 2, false, ON)
        }
    }
}

pub fn draw_page<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    page: u8,
    view: &View,
) -> Result<(), D::Error> {
    let area = Rectangle::new(Point::new(0, i32::from(page) * 8), Size::new(128, 8));
    draw(&mut target.clipped(&area), view)
}

/// Width of a period in the small font: 1 pixel on the baseline, then 1 blank column. The font's
/// own period is a 3 x 3 plus that reads as "+" and opens a 7-pixel gap between digits.
const PERIOD: i32 = 2;

fn width(value: &str, small: bool) -> i32 {
    if !small {
        return value.len() as i32 * 6;
    }
    value
        .bytes()
        .map(|byte| if byte == b'.' { PERIOD } else { 5 })
        .sum()
}

fn text<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    value: &str,
    x: i32,
    y: i32,
    small: bool,
    color: BinaryColor,
) -> Result<(), D::Error> {
    let font = if small { &FONT_5X8 } else { &FONT_6X10 };
    let style = MonoTextStyle::new(font, color);
    if !small {
        Text::with_baseline(value, Point::new(x, y), style, Baseline::Top).draw(target)?;
        return Ok(());
    }
    let mut x = x;
    for (index, part) in value.split('.').enumerate() {
        if index > 0 {
            Pixel(Point::new(x, y + font.baseline as i32), color).draw(target)?;
            x += PERIOD;
        }
        x = Text::with_baseline(part, Point::new(x, y), style, Baseline::Top)
            .draw(target)?
            .x;
    }
    Ok(())
}

fn centered<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    value: &str,
    y: i32,
    small: bool,
) -> Result<(), D::Error> {
    let small = small || value.len() > 21;
    let width = width(value, small);
    text(
        target,
        value,
        SIZE.width as i32 / 2 - width / 2,
        y,
        small,
        ON,
    )
}

fn fill<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), D::Error> {
    Rectangle::new(Point::new(x, y), Size::new(width, height))
        .into_styled(PrimitiveStyle::with_fill(ON))
        .draw(target)
}

fn outline<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), D::Error> {
    Rectangle::new(Point::new(x, y), Size::new(width, height))
        .into_styled(PrimitiveStyle::with_stroke(ON, 1))
        .draw(target)
}

fn line<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    from: (i32, i32),
    to: (i32, i32),
    color: BinaryColor,
) -> Result<(), D::Error> {
    Line::new(Point::new(from.0, from.1), Point::new(to.0, to.1))
        .into_styled(PrimitiveStyle::with_stroke(color, 1))
        .draw(target)
}

fn glyph<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    rows: &[&str],
    x: i32,
    y: i32,
    color: BinaryColor,
) -> Result<(), D::Error> {
    target.draw_iter(rows.iter().enumerate().flat_map(|(dy, row)| {
        row.bytes()
            .enumerate()
            .filter(|(_, byte)| *byte == b'#')
            .map(move |(dx, _)| Pixel(Point::new(x + dx as i32, y + dy as i32), color))
    }))
}

fn face<D: DrawTarget<Color = BinaryColor>>(target: &mut D, face: Face) -> Result<(), D::Error> {
    line(target, (2, 1), (12, 1), OFF)?;
    line(target, (1, 2), (1, 8), OFF)?;
    line(target, (13, 2), (13, 8), OFF)?;
    line(target, (2, 9), (12, 9), OFF)?;
    let eye = if face == Face::Blink { 4 } else { 3 };
    line(target, (4, eye), (4, 4), OFF)?;
    line(target, (10, eye), (10, 4), OFF)?;
    // Raise the nose by 1 pixel to clear the frown.
    let nose = if face == Face::Fault { 4 } else { 5 };
    line(target, (7, 3), (7, nose), OFF)?;
    line(target, (6, nose), (7, nose), OFF)?;
    if let Face::Busy(tick) = face {
        let x = 6 + i32::from(tick);
        return line(target, (x, 7), (x, 7), OFF);
    }
    let (mouth, corners) = if face == Face::Fault { (6, 7) } else { (7, 6) };
    line(target, (5, mouth), (9, mouth), OFF)?;
    line(target, (4, corners), (4, corners), OFF)?;
    line(target, (10, corners), (10, corners), OFF)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iasis_protocol::{DebugActions, Observed, OperationStatus, Orientation, PortError};

    /// Example action list from a Mac's DFU port.
    fn contract(mv: u16, ma: u16) -> PortStatus {
        PortStatus {
            enabled: true,
            state: PortState::Contract,
            debug_actions: DebugActions::Listed([
                0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ]),
            supply: Supply::External,
            contract_mv: mv,
            contract_ma: ma,
            orientation: Some(Orientation::Cc2),
            ..PortStatus::default()
        }
    }

    /// A restore the host currently reports.
    fn job(phase: OperationPhase) -> PortStatus {
        PortStatus {
            observed: Some(Observed {
                usb: Usb::Absent,
                ecid: None,
            }),
            operation: Some(OperationStatus {
                kind: JobKind::Restore,
                ecid: 1,
                phase,
                progress: 0,
            }),
            ..contract(5000, 900)
        }
    }

    fn selecting(port: usize) -> Button {
        let mut button = Button::default();
        button.selected = Some(Port::ALL[port]);
        button
    }

    #[test]
    fn port_labels_distinguish_connection_power_and_job_states() {
        use OperationPhase::*;
        use iasis_protocol::{CommandError, PortFaults, Request};
        let ready = contract(9000, 3000);
        let seen = |mode| PortStatus {
            observed: Some(Observed {
                usb: Usb::Apple(mode),
                ecid: Some(1),
            }),
            ..ready
        };
        let asked = |action, port| PortStatus {
            request: Some(Request { action, at_ms: 0 }),
            ..port
        };
        // Fault pins and an old command outcome on an empty port.
        let stale = PortStatus {
            enabled: true,
            state: PortState::Unattached,
            faults: Some(PortFaults {
                power: true,
                cc: false,
            }),
            command_result: CommandResult::Unconfirmed,
            ..PortStatus::default()
        };
        for (index, (port, shown)) in [
            (stale, "--"),
            (PortStatus::default(), "OFF"),
            (
                PortStatus {
                    state: PortState::WaitingPower,
                    orientation: Some(Orientation::Cc1),
                    ..PortStatus::default()
                },
                "WAIT",
            ),
            (
                PortStatus {
                    state: PortState::Starting,
                    ..ready
                },
                "CONN",
            ),
            (
                PortStatus {
                    debug_actions: DebugActions::Silent,
                    ..ready
                },
                "PD",
            ),
            (
                PortStatus {
                    supply: Supply::HostPresence,
                    ..ready
                },
                "CONN",
            ),
            (
                PortStatus {
                    link: Some(Link::Usb3),
                    ..stale
                },
                "CONN",
            ),
            (ready, "PD"),
            (
                PortStatus {
                    command_result: CommandResult::Pending,
                    ..ready
                },
                "BUSY",
            ),
            // A command's outcome shows on the light. The label goes back to the device.
            (
                PortStatus {
                    command_result: CommandResult::Failed(CommandError::Transmission),
                    ..ready
                },
                "PD",
            ),
            // Only USB enumeration confirms the mode a request asked for.
            (asked(PortAction::Dfu, seen(AppleMode::Booted)), "BUSY"),
            (asked(PortAction::Dfu, seen(AppleMode::Dfu)), "DFU"),
            (asked(PortAction::Dfu, seen(AppleMode::KisDfu)), "DFU"),
            (asked(PortAction::Restart, seen(AppleMode::Booted)), "BUSY"),
            (seen(AppleMode::Recovery), "REC"),
            (asked(PortAction::Dfu, job(Preflight)), "REST"),
            (job(Running), "REST"),
            (
                PortStatus {
                    observed: None,
                    ..job(Running)
                },
                "SYNC",
            ),
            (job(Setup(StepKind::Activate)), "SET"),
            (job(OnDevice(StepKind::Activate)), "ACT!"),
            (job(Complete), "DONE"),
            (job(Unconfirmed(StepKind::Restore)), "UNKN"),
            (job(Failed(StepKind::Restore)), "FAIL"),
            (
                PortStatus {
                    error: Some(PortError::Voltage),
                    ..job(Complete)
                },
                "FAIL",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(label(&port, 0), shown, "case {index}");
        }
        assert!(!attention(&stale));
        let lapsed = asked(PortAction::Dfu, job(Complete));
        assert_eq!(label(&lapsed, iasis_protocol::REQUEST_MS), "UNKN");
        let confirmed = asked(PortAction::Dfu, seen(AppleMode::Dfu));
        assert_eq!(label(&confirmed, iasis_protocol::REQUEST_MS), "DFU");
        let restart = asked(PortAction::Restart, ready);
        assert_eq!(label(&restart, iasis_protocol::REQUEST_MS), "PD");
    }

    #[test]
    fn prompts_replace_progress_and_explain_the_action_on_selection() {
        use OperationPhase::*;
        let mut status = Status::default();
        status.ports[0] = job(Running);
        let selected = selecting(0);
        status.ports[0].operation.as_mut().unwrap().progress = 60;
        assert_eq!(view(&status, &selected, 0).columns[0], ("REST", 14));
        for (phase, prompt) in [(Unlock, "Unlock device"), (Trust, "Tap Trust on device")] {
            status.ports[0].operation.as_mut().unwrap().phase = phase;
            let frame = view(&status, &selected, 0);
            assert_eq!(frame.columns[0], ("ACT!", 0));
            assert!(matches!(frame.details, Details::Port { line, .. } if line == prompt));
        }
    }

    #[test]
    fn a_setup_outcome_still_shows_that_the_restore_finished() {
        use OperationPhase::*;
        let result = |phase| {
            let mut status = Status::default();
            status.ports[1] = job(phase);
            status.settings.port_labels[1] = Label::new("Intake").unwrap();
            view(&status, &selecting(1), 0).details
        };
        for (phase, text) in [
            (Failed(StepKind::Activate), "Setup failed"),
            (Unconfirmed(StepKind::Activate), "Setup unconfirmed"),
            (OnDevice(StepKind::RequestEnrollment), "Check device"),
        ] {
            assert_eq!(result(phase), message("Restored", text));
        }
        assert!(
            matches!(result(Failed(StepKind::Restore)), Details::Port { line, .. } if line == "Restore failed")
        );
    }

    #[test]
    fn done_keeps_its_column_while_selection_shows_the_label_and_power() {
        let mut status = Status::default();
        status.ports[0] = job(OperationPhase::Complete);
        status.ports[0].vbus_mv = Some(5060);
        status.settings.port_labels[0] = Label::new("Intake").unwrap();
        let all = view(&status, &Button::default(), 0);
        assert!(!all.filled);
        assert_eq!(all.ports, 1);
        let selected = view(&status, &selecting(0), 0);
        assert!(selected.filled);
        assert_eq!(selected.columns[0].0, "DONE");
        let Details::Port {
            label,
            voltage,
            line,
        } = selected.details
        else {
            panic!()
        };
        assert_eq!(label.as_str(), "Intake");
        assert_eq!(voltage, "5.1V");
        assert_eq!(line, "PD 5V 900mA (4.5W)");
    }

    #[test]
    fn installation_keeps_the_budget_beside_the_time_left() {
        let mut status = Status {
            supply: Supply::External,
            bus_mv: Some(20_200),
            power_budget_mw: 86000,
            ..Status::default()
        };
        status.ports[0] = job(OperationPhase::Running);
        status.ports[0].reserved_mw = 4200;
        let line = |s: &Status| {
            let Details::All { summary, .. } = view(s, &Button::default(), 0).details else {
                panic!()
            };
            summary
        };
        for (seconds, time) in [
            (1193, "20 min left"),
            (60, "1 min left"),
            (26, "<1 min left"),
        ] {
            status.host = Some(iasis_protocol::HostSession {
                id: 1,
                restore_ready: true,
                internet_sharing: false,
                restore_remaining_secs: Some(seconds),
            });
            let summary = line(&status);
            let (budget, remaining) = summary.split_once(' ').unwrap();
            assert_eq!(budget, "4/86W");
            assert_eq!(remaining.trim_start(), time);
        }
        status.ports[0].operation.as_mut().unwrap().phase = OperationPhase::Complete;
        assert_eq!(line(&status), "20.2V  4/86W");
    }

    #[test]
    fn a_selected_port_shows_the_power_agreement() {
        let usb = |type_c_ma| PortStatus {
            state: PortState::Ready,
            type_c_ma,
            ..contract(0, 0)
        };
        for (port, row) in [
            (contract(20_000, 2250), "PD 20V 2.25A (45W)"),
            (contract(20_000, 780), "PD 20V 780mA (15.6W)"),
            (contract(5000, 0), "PD 5V 0A (0W)"),
            (
                PortStatus {
                    enabled: true,
                    state: PortState::Unattached,
                    link: Some(Link::Usb2),
                    ..PortStatus::default()
                },
                "USB 2",
            ),
            (usb(900), "USB-C 5V 900mA"),
            (usb(1500), "USB-C 5V 1.5A"),
            (usb(3000), "USB-C 5V 3A"),
            (contract(9000, 2220), "PD 9V 2.22A (19.98W)"),
            (
                PortStatus {
                    state: PortState::Supplying,
                    orientation: None,
                    ..contract(4760, 500)
                },
                "SUPPLY 4.76V 500mA",
            ),
            // The host's 5 V / 0 mA contract carries Apple commands without supplying power.
            (
                PortStatus {
                    supply: Supply::HostPresence,
                    vbus_mv: Some(4767),
                    ..contract(5000, 0)
                },
                "HOST 4.8V 1.89A",
            ),
        ] {
            let mut status = Status {
                host_limit_ma: 1890,
                ..Status::default()
            };
            status.ports[0] = port;
            assert_eq!(power_line(&status, &port), row);
        }
    }

    #[test]
    fn host_power_shows_the_reading_nearest_the_shared_rail() {
        let fed = |mv| PortStatus {
            supply: Supply::HostPresence,
            vbus_mv: Some(mv),
            ..contract(5000, 0)
        };
        let mut status = Status {
            supply: Supply::HostPresence,
            host_limit_ma: 1890,
            ..Status::default()
        };
        let line = |status: &Status| overview(status, false);
        assert_eq!(line(&status), "HOST 1.89A");
        status.ports[0] = fed(4615);
        status.ports[3] = fed(4767);
        // A port on its own converter says nothing about the host's rail.
        status.ports[4] = PortStatus {
            vbus_mv: Some(9011),
            ..contract(9000, 1000)
        };
        assert_eq!(line(&status), "HOST 4.8V 1.89A");
    }

    #[test]
    fn the_screen_sleeps_when_idle_and_wakes_for_a_press_or_a_new_state() {
        let mut sleep = Sleep::default();
        let mut lit = |status: &Status, button: &Button, now| sleep.lit(status, button, now);
        let mut status = Status::default();
        let mut button = Button::default();
        assert!(lit(&status, &button, 0));
        assert!(lit(&status, &button, IDLE_MS - 1));
        assert!(!lit(&status, &button, IDLE_MS));

        status.ports[0] = contract(9000, 3000);
        assert!(lit(&status, &button, 200_000));
        assert!(lit(&status, &button, 200_000 + IDLE_MS - 1));
        assert!(!lit(&status, &button, 200_000 + IDLE_MS));
        status.bus_mv = Some(20_100);
        status.supply = Supply::External;
        assert!(lit(&status, &button, 400_000));
        status.bus_mv = Some(19_900);
        status.ports[0].vbus_mv = Some(8_950);
        status.ports[0].contract_ma = 2000;
        status.ports[0].link = Some(Link::Usb3);
        // The session and device reports come and go as the host sleeps and wakes.
        status.host = Some(iasis_protocol::HostSession {
            id: 1,
            restore_ready: true,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        status.ports[0].observed = Some(Observed {
            usb: Usb::Apple(AppleMode::Dfu),
            ecid: Some(1),
        });
        assert!(!lit(&status, &button, 400_000 + IDLE_MS));

        for (down, now) in [(true, 600_000), (true, 600_030)] {
            button.sample(&status, None, down, true, now);
        }
        assert!(lit(&status, &button, 600_030 + IDLE_MS - 1));
        assert!(!lit(&status, &button, 600_030 + IDLE_MS));

        status.ports[1] = job(OperationPhase::Running);
        assert!(lit(&status, &button, 800_000));
        status.ports[1].operation.as_mut().unwrap().progress = 40;
        assert!(lit(&status, &button, 800_000 + 10 * IDLE_MS));
        status.ports[1].operation.as_mut().unwrap().phase = OperationPhase::Complete;
        assert!(lit(&status, &button, 2_000_000));
        assert!(lit(&status, &button, 2_000_000 + IDLE_MS - 1));
        assert!(!lit(&status, &button, 2_000_000 + IDLE_MS));

        status.input_fault = true;
        assert!(lit(&status, &button, 3_000_000));
        assert!(!lit(&status, &button, 3_000_000 + IDLE_MS));

        status.upstream_orientation = Some(Orientation::Cc1);
        assert!(lit(&status, &button, 4_000_000));
        assert!(!lit(&status, &button, 4_000_000 + IDLE_MS));
        status.upstream_orientation = None;
        assert!(lit(&status, &button, 5_000_000));
    }

    #[test]
    fn a_notice_cannot_hide_a_fault() {
        let mut status = Status::default();
        status.ports[0] = PortStatus {
            debug_actions: DebugActions::Silent,
            ..contract(5000, 900)
        };
        let mut button = selecting(0);
        for (down, now) in [(false, 0), (true, 10), (true, 50), (true, 600)] {
            button.sample(&status, None, down, false, now);
        }
        let notice = button.notice(600).unwrap();
        let first = notice.split('\n').next().unwrap();
        assert!(
            matches!(view(&status, &button, 600).details, Details::Message([line, _]) if line == first)
        );
        status.ports[0].error = Some(PortError::DischargeTimeout);
        assert_eq!(
            view(&status, &button, 600).details,
            message(PortError::DischargeTimeout.text(), "")
        );
        status.ports[0].error = None;
        for fault in [
            Status {
                i2c_root_fault: true,
                ..status
            },
            Status {
                input_fault: true,
                ..status
            },
        ] {
            assert!(
                matches!(view(&fault, &button, 600).details, Details::Message([line, _]) if !line.is_empty() && line != first)
            );
        }
    }

    #[test]
    fn ssd1306_pages_match_the_complete_frame_and_never_flush_more_than_one_page() {
        use core::cell::RefCell;
        use display_interface::{DataFormat, DisplayError, WriteOnlyDataCommand};
        use ssd1306::{Ssd1306, command::AddrMode, prelude::*};

        struct Capture {
            pixels: [u8; 1024],
            offset: usize,
            written: usize,
            max_write: usize,
        }
        impl Default for Capture {
            fn default() -> Self {
                Self {
                    pixels: [0xa5; 1024],
                    offset: 0,
                    written: 0,
                    max_write: 0,
                }
            }
        }
        struct Interface<'a>(&'a RefCell<Capture>);
        impl WriteOnlyDataCommand for Interface<'_> {
            fn send_commands(&mut self, data: DataFormat<'_>) -> Result<(), DisplayError> {
                let DataFormat::U8(data) = data else {
                    panic!("unexpected format")
                };
                let mut capture = self.0.borrow_mut();
                match data {
                    [0x21, first, last] => assert_eq!((*first, *last), (0, 127)),
                    [0x22, first, _] => capture.offset = usize::from(*first) * 128,
                    [0x20, 0] => {}
                    _ => panic!("unexpected draw command"),
                }
                Ok(())
            }
            fn send_data(&mut self, data: DataFormat<'_>) -> Result<(), DisplayError> {
                let DataFormat::U8(data) = data else {
                    panic!("unexpected format")
                };
                let mut capture = self.0.borrow_mut();
                let offset = capture.offset;
                capture.pixels[offset..offset + data.len()].copy_from_slice(data);
                capture.offset += data.len();
                capture.written += data.len();
                capture.max_write = capture.max_write.max(data.len());
                Ok(())
            }
        }
        let mut status = Status::default();
        for (index, port) in status.ports.iter_mut().enumerate() {
            *port = PortStatus {
                vbus_mv: Some(5038),
                observed: Some(Observed {
                    usb: Usb::Apple(AppleMode::Restore),
                    ecid: Some(index as u64 + 1),
                }),
                ..contract(0, 0)
            };
            port.operation = Some(OperationStatus {
                kind: JobKind::Restore,
                ecid: index as u64 + 1,
                phase: OperationPhase::Running,
                progress: 37,
            });
        }
        let mut button = selecting(1);
        let pages = RefCell::new(Capture::default());
        let mut previous = None;
        // Draw into the previous frame to catch pixels left behind. After 18_200, change
        // one part of the screen at a time.
        for now in [
            0, 200, 400, 600, 640, 680, 720, 760, 15_000, 17_600, 17_800, 18_000, 18_200, 18_400,
            18_600, 18_800, 19_000,
        ] {
            match now {
                400 => status.ports[4].operation.as_mut().unwrap().progress = 0,
                600 => status.ports[1].observed = None,
                640 => status.ports[0].vbus_mv = Some(9011),
                680 => status.settings.port_labels[1] = Label::new("Workshop Bench 2").unwrap(),
                720 => status.ports[1].vbus_mv = Some(9011),
                760 => status.settings.port_labels[1] = Label::default(),
                15_000 => {
                    status.ports[1].operation = None;
                    for at in [14_000, 14_100, 15_000] {
                        button.sample(&status, None, true, false, at);
                    }
                }
                17_600 => {
                    status = Status::default();
                    button = Button::default();
                }
                18_400 => {
                    status.settings.name = iasis_protocol::Label::new("Workshop Bench 2").unwrap()
                }
                18_600 => status.supply = Supply::External,
                18_800 => {
                    status.host = Some(iasis_protocol::HostSession {
                        id: 1,
                        restore_ready: false,
                        internet_sharing: true,
                        restore_remaining_secs: None,
                    })
                }
                19_000 => {
                    status.ports[0].link = Some(Link::Usb3);
                    status.ports[1].link = Some(Link::Usb2);
                }
                _ => {}
            }
            let mut view = view(&status, &button, now);
            view.connected = now >= 200;
            assert_eq!(
                matches!(view.details, Details::Actions { .. }),
                now == 15_000
            );
            let full = RefCell::new(Capture::default());
            let mut driver = Ssd1306::new(
                Interface(&full),
                DisplaySize128x64,
                DisplayRotation::Rotate0,
            )
            .into_buffered_graphics_mode();
            driver.set_addr_mode(AddrMode::Horizontal).unwrap();
            draw(&mut driver, &view).unwrap();
            driver.flush().unwrap();
            let changed = view.changed_pages(previous.as_ref());
            match now {
                0 => assert_eq!(changed, 0xff),
                200 | 17_800 | 18_000 | 18_400 | 18_800 => assert_eq!(changed, 0b11),
                640 | 18_200 => assert_eq!(changed, 0),
                680 | 720 | 760 => assert_eq!(changed, 0b1110_0000),
                18_600 => assert_eq!(changed, 0b1110_0011),
                19_000 => assert_eq!(changed, 0b0110),
                _ => {}
            }
            for page in (0..8).filter(|p| changed & (1 << p) != 0) {
                pages.borrow_mut().written = 0;
                let mut driver = Ssd1306::new(
                    Interface(&pages),
                    DisplaySize128x64,
                    DisplayRotation::Rotate0,
                )
                .into_buffered_graphics_mode();
                driver.set_addr_mode(AddrMode::Horizontal).unwrap();
                draw_page(&mut driver, page, &view).unwrap();
                driver.flush().unwrap();
                assert_eq!(pages.borrow().written, 128);
                assert_eq!(pages.borrow().max_write, 128);
            }
            assert_eq!(pages.borrow().pixels, full.borrow().pixels, "at {now}");
            previous = Some(view);
        }
    }
}
