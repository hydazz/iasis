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
    AppleMode, CommandResult, Gesture, JobKind, Link, OperationPhase, Port, PortState, PortStatus,
    PowerAgreement, Status, StepKind, Supply, Usb,
};

use crate::{
    button::{Button, IDLE_MS},
    egg,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Face {
    Idle,
    Blink,
    Busy(u8),
    Fault,
}

#[derive(PartialEq, Eq)]
enum Indicator {
    None,
    Attention,
    Progress(u32),
}

pub struct View {
    pub due: u64,
    pub egg: Option<u64>,
    pub ports: u8,
    /// Fill selected ports that accept the current gesture. Outline the others.
    pub targets: u8,
    pub connected: bool,
    internet_sharing: bool,
    name: iasis_protocol::Label,
    external: bool,
    face: Face,
    /// USB link speed in bars (1 for USB 2, 2 for USB 3).
    bars: [u8; 5],
    columns: [(&'static str, Indicator); 5],
    pub action: Option<(Vec<Gesture, 3>, Gesture)>,
    pub cells: [String<4>; 5],
    pub lines: [String<32>; 2],
}

/// A change here wakes the screen. Host sessions and device reports are left out because they
/// come and go as the host sleeps and wakes. Its CC connection and jobs outlast them.
#[derive(Clone, Copy, PartialEq, Eq)]
struct WakeState {
    occupied: u8,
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
            occupied: status.occupied_mask(),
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
        if (self.ports, self.targets, self.bars) != (old.ports, old.targets, old.bars) {
            pages |= 0b0000_0110;
        }
        if self.columns != old.columns {
            pages |= 0b0001_1000;
        }
        if self.cells != old.cells || self.lines != old.lines || self.action != old.action {
            pages |= 0b1110_0000;
        }
        pages
    }
}

pub fn view(status: &Status, button: &Button, now: u64) -> View {
    let ports = button.marked(status);
    let acting = button.confirmation().is_some() || button.action().is_some();
    let columns = status.ports.each_ref().map(|port| {
        let indicator = if attention(port) {
            Indicator::Attention
        } else if !port.live_operation() {
            Indicator::None
        } else if let Some(percent) = fetching(port) {
            Indicator::Progress((u32::from(percent) * 23).div_ceil(100))
        } else if let Some(job) = port
            .operation
            .filter(|job| job.phase == OperationPhase::Running && job.progress > 0)
        {
            Indicator::Progress((u32::from(job.progress) * 23).div_ceil(100).min(22))
        } else {
            Indicator::None
        };
        (
            label(port, now, status.restore_session().is_some()),
            indicator,
        )
    });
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
    let mut view = View {
        due: now + egg.map_or(FRAME_MS, |played| egg::FRAME_MS - played % egg::FRAME_MS),
        name: status.settings.name,
        egg: egg.map(|played| played / egg::FRAME_MS),
        ports,
        targets: if acting {
            ports
        } else {
            ports & button.reach()
        },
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
        action: None,
        cells: Default::default(),
        lines: pair("", ""),
    };
    let selected = button.selected.map(|port| &status.ports[port.index()]);
    if status.i2c_root_fault {
        view.lines = pair("I2C fault", "Targets off");
    } else if status.input_fault {
        view.lines = pair("Power fault", "Targets off");
    } else if let Some(selection) = button.confirmation() {
        let count = selection.ecids.iter().filter(|&&id| id != 0).count();
        view.lines = pair("", "Hold 3s / tap cancel");
        let noun = if count == 1 { "device" } else { "devices" };
        let _ = write!(view.lines[0], "Erase {count} {noun}?");
    } else if button.identifying() {
        view.lines = pair("Identifying devices", "Tap to cancel");
    } else if let Some(action) = button.action() {
        view.action = Some((button.actions().collect(), action));
        if action == Gesture::Restart && selected.is_some_and(PortStatus::dfu_on_another_port) {
            view.lines = pair("Use target's DFU port", "");
        }
    } else if let Some(fault) = selected.and_then(fault) {
        view.lines = pair(fault, "");
    } else if let Some(notice) = button.notice(now) {
        let (first, second) = notice.split_once('\n').unwrap_or((notice, ""));
        view.lines = pair(first, second);
    } else {
        if let Some(port) = selected
            && let Some(job) = port.operation
            && port.state != PortState::WaitingPower
            && job.kind == JobKind::Restore
            && let OperationPhase::Failed(step)
            | OperationPhase::Unconfirmed(step)
            | OperationPhase::OnDevice(step) = job.phase
            && !matches!(step, StepKind::Restore | StepKind::Revive)
        {
            view.lines = pair("Restored", operation_line(port, job));
            return view;
        }
        // Selecting a port changes what the summary row describes, not the layout.
        for (cell, port) in view.cells.iter_mut().zip(&status.ports) {
            if let Some(mv) = port.vbus_mv.map(u32::from)
                && port.occupied()
                && port.supply == Supply::External
            {
                if mv >= 9950 {
                    write!(cell, "{}V", (mv + 500) / 1000).unwrap();
                } else {
                    tenths(cell, mv);
                }
            }
        }
        view.lines[1] = match selected {
            Some(port) => port_line(status, port),
            None => overview(status, restoring),
        };
    }
    view
}

fn pair(first: &str, second: &str) -> [String<32>; 2] {
    [first.try_into().unwrap(), second.try_into().unwrap()]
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

fn label(port: &PortStatus, now: u64, restore_ready: bool) -> &'static str {
    if port.error.is_some() || port.state == PortState::Fault {
        return "FAIL";
    }
    if !port.occupied() {
        return if port.state == PortState::Disabled {
            "OFF"
        } else {
            "--"
        };
    }
    if port.state == PortState::WaitingPower {
        return "WAIT";
    }
    if port
        .mode_request()
        .is_some_and(|request| request.pending(now))
        && !port.operating()
    {
        return "BUSY";
    }
    if let Some(job) = port.operation {
        use OperationPhase::*;
        return match job.phase {
            phase if phase.active() && !port.live_operation() => "SYNC",
            Preflight | Preparing | Running | Restarting => "REST",
            Setup(_) => "SET",
            Trust | Unlock | OnDevice(_) => "USER",
            Complete | ShuttingDown => "DONE",
            Unconfirmed(_) => "UNKN",
            EraseFailed | NotStarted | Failed(_) => "FAIL",
        };
    }
    if matches!(port.state, PortState::Ready | PortState::Contract) {
        let usb = port.observed.map(|seen| seen.usb);
        if port
            .mode_request()
            .is_some_and(|request| request.pending(now))
        {
            return "BUSY";
        }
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
        PortState::Ready | PortState::Contract if port.operable(restore_ready) => "RDY",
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

/// The small type on the bottom line fits 25 characters.
fn operation_line(port: &PortStatus, job: iasis_protocol::OperationStatus) -> &'static str {
    use OperationPhase::*;
    let revive = job.kind == JobKind::Revive;

    match job.phase {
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
        Complete => match job.kind {
            JobKind::Restore => "Restore complete",
            JobKind::Revive => "Revive complete",
            JobKind::AdvanceSetup => "Setup complete",
        },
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
    }
}

/// Current operation or power agreement.
fn port_line(status: &Status, port: &PortStatus) -> String<32> {
    let mut line = String::new();
    if let Some(job) = port
        .operation
        .filter(|_| port.state != PortState::WaitingPower)
    {
        if port.live_operation()
            && let Some(percent) = fetching(port)
        {
            write!(line, "Fetching image {percent}%").unwrap();
        } else {
            line.push_str(operation_line(port, job)).unwrap();
            if port.live_operation() && job.phase == OperationPhase::Running && job.progress > 0 {
                write!(line, " {}%", job.progress.min(99)).unwrap();
            }
        }
    } else if port.state == PortState::WaitingPower && status.supply != Supply::External {
        line.push_str("Connect external power").unwrap();
    } else if let Some(power) = port.power() {
        let (mv, ma) = (power.millivolts, power.milliamps);
        match power.agreement {
            PowerAgreement::Pd => line.push_str("PD ").unwrap(),
            PowerAgreement::TypeC => line.push_str("USB-C ").unwrap(),
            PowerAgreement::Supply => line.push_str("Supply ").unwrap(),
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
        if seconds < 60 {
            line.push_str("Less than 1 min left").unwrap();
        } else {
            let minutes = seconds.saturating_add(30) / 60;
            write!(line, "About {minutes} min left").unwrap();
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
        // Unlabelled on purpose. The board's README says what the pair counts.
        write!(
            line,
            "{}/{}W",
            watts(status.reserved_mw()),
            watts(status.power_budget_mw)
        )
        .unwrap();
    }
    line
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
        let (value, indicator) = &view.columns[physical.index()];
        let marked = view.ports & (1 << physical.index()) != 0;
        let target_port = view.targets & (1 << physical.index()) != 0;
        if target_port {
            fill(target, x, 14, 23, 10)?;
        } else if marked {
            outline(target, x, 14, 23, 10)?;
        }
        let ink = if target_port { OFF } else { ON };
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
        match indicator {
            Indicator::None => {}
            Indicator::Attention => line(target, (x, 36), (x + 22, 36), ON)?,
            Indicator::Progress(width) => fill(target, x, 36, *width, 2)?,
        }
    }
    line(target, (0, 39), (127, 39), ON)?;
    if let Some((actions, selected)) = &view.action {
        let top = if view.lines[0].is_empty() {
            45
        } else {
            centered(target, &view.lines[0], 41, true)?;
            50
        };
        let width = |label: &str| 6 * label.len() as i32;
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
        return text(target, "<", x, top + 2, false, ON);
    }
    for (index, cell) in view.cells.iter().enumerate() {
        let x = index as i32 * 26 + (23 - width(cell, true)) / 2;
        text(target, cell, x, 42, true, ON)?;
    }
    let two = !view.lines[1].is_empty();
    centered(target, &view.lines[0], if two { 41 } else { 47 }, false)?;
    centered(target, &view.lines[1], 54, true)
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
    use iasis_protocol::{
        DebugActions, Observed, OperationStatus, Orientation, PortAction, PortError,
    };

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
    fn port_labels_mean_what_the_board_readme_says() {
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
                "CONN",
            ),
            (ready, "RDY"),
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
                "RDY",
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
            (job(Trust), "USER"),
            (job(OnDevice(StepKind::Activate)), "USER"),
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
            assert_eq!(label(&port, 0, false), shown, "case {index}");
        }
        assert!(!attention(&stale));
        let lapsed = asked(PortAction::Dfu, seen(AppleMode::Booted));
        assert_eq!(label(&lapsed, iasis_protocol::REQUEST_MS, false), "RDY");
    }

    #[test]
    fn a_setup_outcome_still_shows_that_the_restore_finished() {
        use OperationPhase::*;
        let lines = |phase| {
            let mut status = Status::default();
            status.ports[1] = job(phase);
            view(&status, &selecting(1), 0).lines
        };
        let restored = lines(Failed(StepKind::Activate))[0].clone();
        assert!(!restored.is_empty());
        for phase in [
            Unconfirmed(StepKind::Activate),
            OnDevice(StepKind::RequestEnrollment),
        ] {
            assert_eq!(lines(phase)[0], restored);
        }
        for phase in [Failed(StepKind::Restore), Unconfirmed(StepKind::Restore)] {
            assert_ne!(lines(phase)[0], restored);
        }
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
                "Supply 4.76V 500mA",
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
            assert_eq!(view(&status, &selecting(0), 0).lines, pair("", row));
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
        let line = |status: &Status| view(status, &Button::default(), 0).lines[1].clone();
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
        assert_eq!(view(&status, &button, 600).lines[0], first);
        status.ports[0].error = Some(PortError::DischargeTimeout);
        assert_eq!(
            view(&status, &button, 600).lines,
            pair(PortError::DischargeTimeout.text(), "")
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
            let lines = view(&fault, &button, 600).lines;
            assert!(!lines[0].is_empty() && lines[0] != first);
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
            0, 200, 400, 600, 800, 15_000, 17_600, 17_800, 18_000, 18_200, 18_400, 18_600, 18_800,
            19_000,
        ] {
            match now {
                400 => status.ports[4].operation.as_mut().unwrap().progress = 0,
                600 => status.ports[1].observed = None,
                800 => status.ports[0].vbus_mv = Some(9011),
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
            assert_eq!(view.action.is_some(), now == 15_000);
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
                18_200 => assert_eq!(changed, 0),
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
