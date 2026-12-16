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
    Status, StepKind, Supply, Usb,
};

use crate::{button::Button, egg};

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
    name: iasis_protocol::HubName,
    brick: bool,
    face: Face,
    /// USB link speed in bars (1 for USB 2, 2 for USB 3).
    bars: [u8; 5],
    columns: [(&'static str, Indicator); 5],
    pub action: Option<(Vec<Gesture, 3>, Gesture)>,
    pub cells: [String<4>; 5],
    pub lines: [String<32>; 2],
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
            self.brick,
            self.connected,
            self.internet_sharing,
            self.face,
        ) != (
            old.name,
            old.brick,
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
    let face = if status.i2c_root_fault
        || status.brick_input_fault
        || columns.iter().any(|(_, i)| *i == Indicator::Attention)
    {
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
        brick: status.supply == Supply::Brick,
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
    } else if status.brick_input_fault {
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
        if action == Gesture::Reboot && selected.is_some_and(PortStatus::dfu_on_another_port) {
            view.lines = pair("Use target's DFU port", "");
        }
    } else if let Some(fault) = selected.and_then(fault) {
        view.lines = pair(fault, "");
    } else if let Some(notice) = button.notice(now) {
        view.lines = pair(notice, "");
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
                && port.supply == Supply::Brick
            {
                if mv >= 9950 {
                    write!(cell, "{}V", (mv + 500) / 1000).unwrap();
                } else {
                    let tenths = (mv + 50) / 100;
                    write!(cell, "{}.{}V", tenths / 10, tenths % 10).unwrap();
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

fn attention(port: &PortStatus) -> bool {
    port.error.is_some()
        || port.state == PortState::Fault
        || port.operation.is_some_and(|r| {
            matches!(
                r.phase,
                OperationPhase::Failed(_)
                    | OperationPhase::EraseFailed
                    | OperationPhase::NotStarted
                    | OperationPhase::Unconfirmed(_)
                    | OperationPhase::OnDevice(_)
                    | OperationPhase::Trust
                    | OperationPhase::Unlock
            )
        })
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
            phase if phase.active() && !port.live_operation() => "HOLD",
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

/// The selected port has room for 21 characters.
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
        Setup(StepKind::SetRegion) => "Setting region",
        Setup(StepKind::Activate) => "Activating",
        Setup(StepKind::RequestEnrollment) => "Requesting enrollment",
        Setup(_) => "Checking setup",
        Complete => match job.kind {
            JobKind::Restore => "Restore complete",
            JobKind::Revive => "Revive complete",
            JobKind::AdvanceSetup => "Setup steps complete",
        },
        EraseFailed => "Erase failed",
        NotStarted if revive => "Revive did not start",
        NotStarted => "Restore did not start",
        Failed(StepKind::Restore) => "Restore failed",
        Failed(StepKind::Revive) => "Revive failed",
        Failed(StepKind::SetRegion) => "Region failed",
        Failed(StepKind::Activate) => "Activation failed",
        Failed(StepKind::RequestEnrollment) => "Enrollment failed",
        Failed(_) => "Setup failed",
        Unconfirmed(StepKind::Restore) => "Restore unconfirmed",
        Unconfirmed(StepKind::Revive) => "Revive unconfirmed",
        Unconfirmed(_) => "Setup unconfirmed",
        OnDevice(_) => "Continue on device",
    }
}

/// Current operation or power supplied from the charging input.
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
    } else if port.state == PortState::WaitingPower && status.supply != Supply::Brick {
        line.push_str("Connect power supply").unwrap();
    } else if port.supply == Supply::Brick {
        let (mv, ma) = if port.contract_mv > 0 {
            (port.contract_mv, port.contract_ma)
        } else if port.type_c_ma > 0 {
            (5000, port.type_c_ma)
        } else {
            return line;
        };
        write!(line, "{}V ", mv / 1000).unwrap();
        iasis_pd::write_current(&mut line, ma).unwrap();
        write!(line, " {}W", watts(u32::from(mv) * u32::from(ma) / 1000)).unwrap();
    }
    line
}

fn overview(status: &Status, restoring: bool) -> String<32> {
    let mut line = String::new();
    if status.supply != Supply::Brick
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
        line.push_str("Connect power supply").unwrap();
    } else if status.supply == Supply::Brick {
        if let Some(mv) = status.bus_mv {
            write!(line, "{}.{}V  ", mv / 1000, mv % 1000 / 100).unwrap();
        }
        write!(
            line,
            "{}/{}W",
            watts(status.allocated_mw()),
            watts(status.charging_budget_mw)
        )
        .unwrap();
    }
    line
}

fn name(action: Gesture) -> &'static str {
    match action {
        Gesture::Dfu => "DFU",
        Gesture::Reboot => "Reboot",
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
        (view.brick, PLUG),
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
            x + (23 - value.len() as i32 * 5) / 2,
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
        let x = index as i32 * 26 + (23 - cell.len() as i32 * 5) / 2;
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

fn text<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    value: &str,
    x: i32,
    y: i32,
    small: bool,
    color: BinaryColor,
) -> Result<(), D::Error> {
    Text::with_baseline(
        value,
        Point::new(x, y),
        MonoTextStyle::new(if small { &FONT_5X8 } else { &FONT_6X10 }, color),
        Baseline::Top,
    )
    .draw(target)?;
    Ok(())
}

fn centered<D: DrawTarget<Color = BinaryColor>>(
    target: &mut D,
    value: &str,
    y: i32,
    small: bool,
) -> Result<(), D::Error> {
    let small = small || value.len() > 21;
    let width = value.len() as i32 * if small { 5 } else { 6 };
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
    use embedded_graphics::{
        framebuffer::Framebuffer,
        image::GetPixel,
        pixelcolor::raw::{BigEndian, RawU1},
    };
    use iasis_protocol::{
        DebugActions, Observed, OperationStatus, Orientation, PortAction, PortError,
    };

    fn frame(view: &View) -> Framebuffer<BinaryColor, RawU1, BigEndian, 128, 64, 1024> {
        let mut pixels = Framebuffer::new();
        draw(&mut pixels, view).unwrap();
        pixels
    }

    /// Example action list from a Mac's DFU port.
    fn contract(mv: u16, ma: u16) -> PortStatus {
        PortStatus {
            enabled: true,
            state: PortState::Contract,
            debug_actions: DebugActions::Listed([
                0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ]),
            supply: Supply::Brick,
            allocated_mw: iasis_pd::Contract {
                millivolts: mv,
                operating_ma: ma,
                limit_ma: ma,
            }
            .cost_mw(),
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
    fn only_occupied_ports_highlight_and_faults_do_not_steal_focus() {
        let mut status = Status::default();
        status.ports[0] = contract(5000, 900);
        status.ports[1].error = Some(PortError::Voltage);
        status.ports[4].error = Some(PortError::Isolated { channel: 4 });
        let all = Button::default();
        assert_eq!(view(&status, &all, 0).ports, 0b10011);
        let one = selecting(0);
        let readings = pair("", "5V 900mA 5W");
        for now in [0, 3000, 15_000, 90_000] {
            let view = view(&status, &one, now);
            assert_eq!(view.ports, 1);
            assert_eq!(view.lines, readings);
        }
        let empty = selecting(2);
        let vacant = view(&status, &empty, 0);
        assert_eq!(vacant.ports, 0);
        assert_eq!(vacant.lines, pair("", ""));
        status.i2c_root_fault = true;
        let fault = view(&status, &one, 0).lines;
        assert!(!fault[0].is_empty() && fault != readings);
    }

    #[test]
    fn a_selected_port_shows_only_the_power_the_hub_supplies() {
        let mut status = Status::default();
        status.ports[0] = contract(20_000, 2250);
        status.ports[0].vbus_mv = Some(20_038);
        status.ports[0].link = Some(Link::Usb3);
        let button = selecting(0);
        assert_eq!(view(&status, &button, 0).lines, pair("", "20V 2.25A 45W"));
        status.ports[0] = PortStatus {
            allocated_mw: iasis_pd::Contract::USB_DEFAULT.cost_mw(),
            ..contract(5000, 0)
        };
        assert_eq!(view(&status, &button, 0).lines[1], "5V 0A 0W");
        // The host's 5 V / 0 mA contract carries Apple commands, not charging.
        status.ports[0] = PortStatus {
            supply: Supply::HostPresence,
            vbus_mv: Some(5038),
            ..contract(5000, 0)
        };
        assert_eq!(view(&status, &button, 0).lines, pair("", ""));
    }

    #[test]
    fn power_rows_center_the_whole_line() {
        let usb = |type_c_ma| PortStatus {
            state: PortState::Ready,
            type_c_ma,
            ..contract(0, 0)
        };
        for (port, row) in [
            (contract(20_000, 780), "20V 780mA 16W"),
            (contract(20_000, 220), "20V 220mA 4W"),
            (contract(5000, 30), "5V 30mA 0W"),
            (contract(5000, 0), "5V 0A 0W"),
            (usb(900), "5V 900mA 5W"),
            (usb(1500), "5V 1.5A 8W"),
            (usb(3000), "5V 3A 15W"),
        ] {
            let mut status = Status::default();
            status.ports[0] = port;
            let view = view(&status, &selecting(0), 0);
            assert_eq!(view.lines, pair("", row));
            let frame = frame(&view);
            let mut lit =
                (0..128).filter(|&x| (54..62).any(|y| frame.pixel(Point::new(x, y)) == Some(ON)));
            let left = lit.next().unwrap();
            let right = 127 - lit.next_back().unwrap();
            assert!(left.abs_diff(right) <= 2, "{row}: {left}, {right}");
        }
    }

    #[test]
    fn power_only_and_usb_attachments_share_a_label() {
        let mut status = Status::default();
        status.ports[0] = PortStatus {
            state: PortState::Ready,
            enabled: true,
            vbus_mv: Some(5038),
            supply: Supply::HostPresence,
            ..PortStatus::default()
        };
        for (link, usb) in [
            (None, None),
            (Some(Link::Down), Some(Usb::Absent)),
            (Some(Link::Usb3), None),
            (None, Some(Usb::Other)),
        ] {
            status.ports[0].link = link;
            status.ports[0].observed = usb.map(|usb| Observed { usb, ecid: None });
            let view = view(&status, &selecting(0), 0);
            assert_eq!(view.columns[0].0, "CONN");
            assert_eq!(view.lines, pair("", ""));
            assert_eq!(status.signal_targets(iasis_protocol::PortAction::Dfu), 0);
            assert_eq!(status.restore_mask(), 0);
        }
    }

    #[test]
    fn only_a_requested_action_shows_busy() {
        let mut status = Status::default();
        let button = Button::default();
        let mut port = contract(5000, 0);
        port.pd_transition = true;
        for (state, label) in [
            (PortState::Debouncing, "CONN"),
            (PortState::Starting, "CONN"),
            (PortState::Ready, "CONN"),
            (PortState::Contract, "RDY"),
        ] {
            port.state = state;
            status.ports[0] = port;
            assert_eq!(view(&status, &button, 0).columns[0].0, label);
        }
        status.ports[0].command_result = CommandResult::Pending;
        assert_eq!(view(&status, &button, 0).columns[0].0, "BUSY");
        // A command's outcome shows on the light. The label goes back to the device.
        for result in [
            CommandResult::Unconfirmed,
            CommandResult::Failed(iasis_protocol::CommandError::Transmission),
        ] {
            status.ports[0].command_result = result;
            assert_eq!(view(&status, &button, 0).columns[0].0, "RDY");
            assert!(!attention(&status.ports[0]));
        }
    }

    #[test]
    fn a_host_names_the_mode_and_a_sent_dfu_waits_for_one() {
        use iasis_protocol::{HostSession, Request};
        let mut status = Status::default();
        status.ports[0] = contract(9000, 3000);
        let button = selecting(0);
        let seen = |mode| {
            Some(Observed {
                usb: Usb::Apple(mode),
                ecid: Some(1),
            })
        };
        assert_eq!(label(&status.ports[0], 0, false), "RDY");
        status.ports[0].request = Some(Request {
            action: PortAction::Dfu,
            at_ms: 0,
        });
        assert_eq!(label(&status.ports[0], 0, false), "BUSY");
        assert_eq!(
            label(&status.ports[0], iasis_protocol::REQUEST_MS, false),
            "RDY"
        );
        let power = pair("", "9V 3A 27W");
        assert_eq!(view(&status, &button, 0).lines, power);
        status.host = Some(HostSession {
            id: 1,
            restore_ready: false,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        assert!(view(&status, &button, 0).connected);
        status.ports[0].observed = seen(AppleMode::Booted);
        assert_eq!(label(&status.ports[0], 0, false), "BUSY");
        assert_eq!(view(&status, &button, 0).lines, power);
        for mode in [AppleMode::Dfu, AppleMode::KisDfu] {
            status.ports[0].observed = seen(mode);
            assert_eq!(label(&status.ports[0], 0, false), "DFU");
            assert_eq!(view(&status, &button, 0).lines, power);
        }
        status.ports[0].request = None;
        assert_eq!(label(&status.ports[0], 0, false), "DFU");
        status.ports[0].fetch = Some(43);
        assert_eq!(label(&status.ports[0], 0, false), "DFU");
        assert_eq!(view(&status, &button, 0).lines, power);
        status.ports[0].operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Preparing,
            progress: 0,
        });
        assert_eq!(label(&status.ports[0], 0, false), "REST");
        assert_eq!(
            view(&status, &button, 0).lines,
            pair("", "Fetching image 43%")
        );
        status.ports[0].fetch = None;
        assert_eq!(label(&status.ports[0], 0, false), "REST");
        assert_eq!(
            view(&status, &button, 0).lines,
            pair("", "Preparing restore")
        );
        status.ports[0].operation = None;
        status.ports[0].observed = seen(AppleMode::Recovery);
        assert_eq!(label(&status.ports[0], 0, false), "REC");
        status.ports[0].observed = seen(AppleMode::Booted);
        assert_eq!(label(&status.ports[0], 0, false), "RDY");
        status.ports[0].request = Some(Request {
            action: PortAction::Reboot,
            at_ms: 0,
        });
        assert_eq!(label(&status.ports[0], 0, false), "BUSY");
        assert_eq!(view(&status, &button, 0).lines, power);
    }

    #[test]
    fn a_connector_without_dfu_usb_explains_the_missing_action_in_the_menu() {
        let mut status = Status::default();
        // Action list from a non-DFU port on an M5 Air or MacBook Neo.
        status.ports[4] = PortStatus {
            debug_actions: DebugActions::Listed([
                0x4606, 0x0106, 0x0105, 0x0303, 0x0803, 0x0809, 0x0103, 0, 0, 0, 0, 0,
            ]),
            ..contract(5000, 0)
        };
        let mut button = selecting(4);
        button.sample(&status, None, false, 0);
        assert_eq!(label(&status.ports[4], 0, false), "RDY");
        assert_eq!(view(&status, &button, 0).lines[1], "5V 0A 0W");
        for now in [10, 50, 600] {
            button.sample(&status, None, true, now);
        }
        let menu = view(&status, &button, 600);
        assert!(!menu.lines[0].is_empty());
        assert_eq!(menu.action.unwrap().0.as_slice(), &[Gesture::Reboot]);
        for now in [610, 650] {
            button.sample(&status, None, false, now);
        }
        status.ports[4].debug_actions =
            DebugActions::Listed([0x4606, 0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0]);
        button.sample(&status, None, false, 660);
        let menu = view(&status, &button, 660);
        assert_eq!(menu.lines, pair("", ""));
        let (actions, selected) = menu.action.unwrap();
        assert_eq!(actions.as_slice(), &[Gesture::Dfu, Gesture::Reboot]);
        assert_eq!(selected, Gesture::Reboot);
    }

    #[test]
    fn a_highlighted_target_is_filled_and_any_other_port_outlined() {
        let mut status = Status::default();
        status.ports[0] = contract(9000, 3000);
        status.ports[1] = PortStatus {
            state: PortState::Ready,
            allocated_mw: iasis_pd::Contract::USB_DEFAULT.cost_mw(),
            debug_actions: DebugActions::Silent,
            ..contract(0, 0)
        };
        status.ports[2].error = Some(PortError::Voltage);
        // A USB-C to Lightning cable can negotiate power without answering Apple debug.
        status.ports[3] = PortStatus {
            debug_actions: DebugActions::Silent,
            ..contract(9000, 2220)
        };
        let mut button = Button::default();
        button.sample(&status, None, false, 0);
        let view = view(&status, &button, 0);
        assert_eq!((view.ports, view.targets), (0b1111, 0b0001));
        assert_eq!(label(&status.ports[0], 0, false), "RDY");
        assert_eq!(label(&status.ports[1], 0, false), "CONN");
        assert_eq!(label(&status.ports[3], 0, false), "CONN");
        let frame = frame(&view);
        let lit = |port, dx, y| frame.pixel(Point::new(port * 26 + dx, y)) == Some(ON);
        assert!(lit(0, 0, 18) && lit(0, 2, 18));
        for port in [1, 2, 3] {
            assert!(lit(port, 0, 18) && lit(port, 22, 18) && lit(port, 2, 14));
            assert!(!lit(port, 2, 18));
        }
        assert!(!lit(4, 0, 18));
    }

    #[test]
    fn renaming_a_hub_refreshes_its_title() {
        let mut status = Status::default();
        let button = Button::default();
        let before = view(&status, &button, 0);
        status.settings.name = iasis_protocol::HubName::new("Workshop Bench 2").unwrap();
        let after = view(&status, &button, 0);
        assert_eq!(after.changed_pages(Some(&before)), 0b11);
    }

    #[test]
    fn the_menubar_keeps_its_outer_pixels_lit_around_every_face_and_glyph() {
        let mut status = Status {
            supply: Supply::Brick,
            host: Some(iasis_protocol::HostSession {
                id: 1,
                restore_ready: false,
                internet_sharing: true,
                restore_remaining_secs: None,
            }),
            ..Status::default()
        };
        status.settings.name = iasis_protocol::HubName::new("ABCDEFGHIJKLMNOP").unwrap();
        let mut shown = view(&status, &Button::default(), 0);
        for face in [
            Face::Idle,
            Face::Blink,
            Face::Busy(0),
            Face::Busy(2),
            Face::Fault,
        ] {
            shown.face = face;
            let pixels = frame(&shown);
            for point in pixels.bounding_box().points() {
                if point.y <= 10 && (point.y % 10 == 0 || point.x % 127 == 0) {
                    assert_eq!(pixels.pixel(point), Some(ON), "{point:?}");
                }
            }
        }
    }

    #[test]
    fn menubar_glyphs_pack_against_the_right_edge() {
        let mut status = Status {
            host: Some(iasis_protocol::HostSession {
                id: 1,
                restore_ready: false,
                internet_sharing: true,
                restore_remaining_secs: None,
            }),
            ..Status::default()
        };
        // A full title runs under the glyphs.
        status.settings.name = iasis_protocol::HubName::new("ABCDEFGHIJKLMNOP").unwrap();
        let shows = |status: &Status, rows: &[&str], x: i32| {
            let pixels = frame(&view(status, &Button::default(), 0));
            rows.iter().enumerate().all(|(dy, row)| {
                row.bytes().enumerate().all(|(dx, ink)| {
                    let point = Point::new(x + dx as i32, 1 + dy as i32);
                    pixels.pixel(point) == Some(if ink == b'#' { OFF } else { ON })
                })
            })
        };
        assert!(shows(&status, USB, 118));
        assert!(shows(&status, NETWORK, 107));
        status.supply = Supply::Brick;
        assert!(shows(&status, PLUG, 122));
        assert!(shows(&status, USB, 111));
        assert!(shows(&status, NETWORK, 100));
        let sharing = view(&status, &Button::default(), 0);
        status.host.as_mut().unwrap().internet_sharing = false;
        let idle = view(&status, &Button::default(), 0);
        assert_eq!(sharing.changed_pages(Some(&idle)), 0b11);
        status.host = None;
        assert!(shows(&status, PLUG, 122));
        assert!(shows(&status, &["........."; 9], 111));
    }

    #[test]
    fn usb_links_show_as_bars_beside_the_port_number() {
        let mut status = Status::default();
        status.ports[0] = contract(9000, 3000);
        status.ports[0].link = Some(Link::Down);
        let button = selecting(0);
        let before = view(&status, &button, 0);
        assert_eq!(before.bars, [0; 5]);
        status.ports[0].link = Some(Link::Usb3);
        status.ports[1].link = Some(Link::Usb2);
        let after = view(&status, &button, 0);
        assert_eq!(after.bars, [2, 1, 0, 0, 0]);
        assert_eq!(after.changed_pages(Some(&before)), 0b0000_0110);
    }

    #[test]
    fn the_hub_total_includes_a_usb_port_without_a_pd_contract() {
        let mut status = Status {
            supply: Supply::Brick,
            bus_mv: Some(20164),
            ch224_current_50ma: Some(94),
            charging_budget_mw: 67_940,
            ..Status::default()
        };
        status.ports[0] = contract(20_000, 2250);
        status.ports[1] = contract(9000, 830);
        status.ports[3] = PortStatus {
            state: PortState::Ready,
            allocated_mw: iasis_pd::Contract::USB_DEFAULT.cost_mw(),
            type_c_ma: 900,
            ..contract(0, 0)
        };
        for (port, mv) in [(0, 20_038), (1, 9011), (3, 5038), (4, 5038)] {
            status.ports[port].vbus_mv = Some(mv);
        }
        let button = Button::default();
        assert_eq!(view(&status, &selecting(3), 0).lines[1], "5V 900mA 5W");
        let brick = view(&status, &button, 0);
        assert_eq!(brick.cells, ["20V", "9.0V", "", "5.0V", ""]);
        assert_eq!(brick.lines, pair("", "20.1V  58/68W"));

        let host = Status {
            supply: Supply::HostPresence,
            host_allowance_ma: 1500,
            host_limit_ma: 550,
            ..Status::default()
        };
        let host = view(&host, &button, 0);
        assert_eq!(host.cells, ["", "", "", "", ""]);
        assert_eq!(host.lines[1], "");
        let unpowered = Status::default();
        assert!(!view(&unpowered, &button, 0).lines[1].is_empty());
    }

    #[test]
    fn the_overview_shows_the_restore_countdown_below_the_connector_voltages() {
        let mut status = Status {
            supply: Supply::Brick,
            charging_budget_mw: 20_000,
            host: Some(iasis_protocol::HostSession {
                id: 7,
                restore_ready: true,
                internet_sharing: false,
                restore_remaining_secs: None,
            }),
            ..Status::default()
        };
        status.ports[0] = PortStatus {
            vbus_mv: Some(5040),
            observed: Some(Observed {
                usb: Usb::Absent,
                ecid: None,
            }),
            operation: Some(OperationStatus {
                kind: iasis_protocol::JobKind::Restore,
                ecid: 1,
                phase: OperationPhase::Running,
                progress: 42,
            }),
            ..contract(5000, 900)
        };
        let all = Button::default();
        let power = view(&status, &all, 0);
        assert_eq!(power.lines, pair("", "5/20W"));
        status.host.as_mut().unwrap().restore_remaining_secs = Some(12 * 60);
        let estimated = view(&status, &all, 0);
        assert_eq!(estimated.lines, pair("", "About 12 min left"));
        assert_eq!(estimated.cells[0], "5.0V");
        assert_eq!(estimated.changed_pages(Some(&power)), 0b1110_0000);
        let (before, after) = (frame(&power), frame(&estimated));
        let mut changed = after
            .bounding_box()
            .points()
            .filter(|&p| before.pixel(p) != after.pixel(p))
            .peekable();
        assert!(changed.peek().is_some());
        assert!(changed.all(|p| p.y >= 54));
        status.brick_input_fault = true;
        let fault = view(&status, &all, 0).lines;
        assert!(!fault[0].is_empty() && fault != estimated.lines);
        status.brick_input_fault = false;
        for (seconds, text) in [
            (89, "About 1 min left"),
            (90, "About 2 min left"),
            (60, "About 1 min left"),
            (59, "Less than 1 min left"),
            (0, "Less than 1 min left"),
        ] {
            status.host.as_mut().unwrap().restore_remaining_secs = Some(seconds);
            assert_eq!(view(&status, &all, 0).lines[1], text);
        }
        assert_eq!(view(&status, &all, 0).columns[0].0, "REST");
        assert_eq!(
            view(&status, &selecting(0), 0).lines,
            pair("", "Restoring 42%")
        );
        // A live session can omit a port while its attachment settles.
        status.ports[0].observed = None;
        assert_eq!(view(&status, &all, 0).lines, power.lines);
        let session = crate::host_session::Session::default();
        assert!(session.report(status.host.unwrap(), 0));
        status.host = session.active(iasis_protocol::HOST_SESSION_MS);
        assert_eq!(view(&status, &all, 0).lines, power.lines);
        let held = view(&status, &selecting(0), 0);
        assert_eq!(held.columns[0].0, "HOLD");
        assert!(held.columns[0].1 == Indicator::None);
        assert!(held.face == Face::Idle);
        assert_eq!(held.lines, pair("", "Awaiting host report"));
        assert!(status.ports[0].restoring());
    }

    #[test]
    fn a_selected_restore_shows_progress_and_its_outcome_stays_in_the_label() {
        let mut status = Status::default();
        status.ports[1] = PortStatus {
            command_result: CommandResult::Acknowledged,
            observed: Some(Observed {
                usb: Usb::Absent,
                ecid: None,
            }),
            ..contract(5000, 900)
        };
        let button = selecting(1);
        let power = pair("", "5V 900mA 5W");
        assert_eq!(view(&status, &button, 0).lines, power);
        status.ports[1].operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Running,
            progress: 255,
        });
        assert_eq!(view(&status, &button, 0).lines, pair("", "Restoring 99%"));
        assert_eq!(view(&status, &Button::default(), 0).lines[0], "");
        status.ports[1].operation.as_mut().unwrap().progress = 0;
        assert_eq!(view(&status, &button, 0).lines, pair("", "Restoring"));
        use OperationPhase::*;
        for (phase, shown, title, detail) in [
            (Preflight, "REST", "", "Preparing restore"),
            (Unlock, "USER", "", "Unlock device"),
            (Trust, "USER", "", "Tap Trust on device"),
            (Restarting, "REST", "", "Restarting"),
            (Setup(StepKind::CheckSetup), "SET", "", "Checking setup"),
            (Setup(StepKind::Activate), "SET", "", "Activating"),
            (
                Setup(StepKind::RequestEnrollment),
                "SET",
                "",
                "Requesting enrollment",
            ),
            (Complete, "DONE", "", "Restore complete"),
            (ShuttingDown, "DONE", "", "Shutting down"),
            (Failed(StepKind::Restore), "FAIL", "", "Restore failed"),
            (
                Failed(StepKind::Activate),
                "FAIL",
                "Restored",
                "Activation failed",
            ),
            (
                OnDevice(StepKind::Activate),
                "USER",
                "Restored",
                "Continue on device",
            ),
            (
                Unconfirmed(StepKind::Restore),
                "UNKN",
                "",
                "Restore unconfirmed",
            ),
            (
                Unconfirmed(StepKind::Activate),
                "UNKN",
                "Restored",
                "Setup unconfirmed",
            ),
        ] {
            status.ports[1].operation.as_mut().unwrap().phase = phase;
            let view = view(&status, &button, 0);
            assert_eq!(
                (view.columns[1].0, view.lines),
                (shown, pair(title, detail))
            );
            assert!(detail.len() <= 21);
            if !title.is_empty() {
                assert!(view.cells.iter().all(|cell| cell.is_empty()));
            }
        }
        status.ports[1].error = Some(PortError::DischargeTimeout);
        assert_eq!(
            view(&status, &button, 0).lines,
            pair(PortError::DischargeTimeout.text(), "")
        );
    }

    #[test]
    fn a_hold_offers_actions_and_its_feedback_cannot_hide_a_fault() {
        let mut status = Status {
            supply: Supply::Brick,
            host: Some(iasis_protocol::HostSession {
                id: 1,
                restore_ready: true,
                internet_sharing: false,
                restore_remaining_secs: Some(180),
            }),
            ..Status::default()
        };
        status.ports[0] = contract(5000, 900);
        status.ports[0].restore_access = iasis_protocol::RestoreAccess::EnterDfu;
        status.ports[2] = contract(5000, 900);
        status.ports[2].operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Running,
            progress: 1,
        });
        let mut button = Button::default();
        for (down, now) in [(false, 0), (true, 50), (true, 80), (true, 600)] {
            button.sample(&status, None, down, now);
        }
        let menu = view(&status, &button, 600);
        let (actions, highlighted) = menu.action.as_ref().unwrap();
        assert_eq!(
            actions.as_slice(),
            &[Gesture::Dfu, Gesture::Reboot, Gesture::Restore]
        );
        assert_eq!(*highlighted, Gesture::Dfu);
        assert_eq!(menu.ports, 1);
        let first = frame(&menu);
        assert_eq!(first.pixel(Point::new(3, 45)), Some(ON));
        assert!((116..122).any(|x| (47..57).any(|y| first.pixel(Point::new(x, y)) == Some(ON))));
        for now in [610, 640] {
            button.sample(&status, None, false, now);
        }
        assert_eq!(
            view(&status, &button, 650).action.map(|(_, action)| action),
            Some(Gesture::Dfu)
        );
        for (down, now) in [(true, 660), (true, 700), (false, 710), (false, 750)] {
            button.sample(&status, None, down, now);
        }
        let menu = view(&status, &button, 750);
        assert_eq!(
            menu.action.as_ref().map(|(_, action)| *action),
            Some(Gesture::Reboot)
        );
        let second = frame(&menu);
        assert_eq!(second.pixel(Point::new(3, 45)), Some(OFF));
        assert_eq!(second.pixel(Point::new(26, 45)), Some(ON));
        for now in [760, 800, 1300] {
            button.sample(&status, None, true, now);
        }
        let notice = button.notice(1300).unwrap();
        assert_eq!(view(&status, &button, 1300).lines[0], notice);
        button.selected = Some(Port::ALL[0]);
        status.ports[0].error = Some(PortError::DischargeTimeout);
        assert_eq!(
            view(&status, &button, 1350).lines[0],
            PortError::DischargeTimeout.text()
        );
        status.ports[0].error = None;
        assert_eq!(view(&status, &button, 3900).lines[1], "5V 900mA 5W");
    }

    #[test]
    fn a_waiting_port_asks_for_a_power_supply_only_without_one() {
        let mut status = Status {
            ports: [PortStatus {
                enabled: true,
                state: PortState::WaitingPower,
                orientation: Some(Orientation::Cc1),
                ..PortStatus::default()
            }; 5],
            supply: Supply::HostPresence,
            host_allowance_ma: 1500,
            host_power_short: true,
            ..Status::default()
        };
        let connect = pair("", "Connect power supply");
        for port in 0..5 {
            let view = view(&status, &selecting(port), 0);
            assert_eq!(view.ports, 1 << port);
            assert_eq!(view.lines, connect);
        }
        let all = Button::default();
        assert_eq!(view(&status, &all, 0).lines, connect);
        status.supply = Supply::Brick;
        assert_eq!(view(&status, &selecting(0), 0).lines, pair("", ""));
        assert_ne!(view(&status, &all, 0).lines, connect);
    }

    #[test]
    fn inactive_fault_pins_and_old_commands_do_not_override_an_idle_port() {
        let mut status = Status::default();
        let mut port = PortStatus {
            state: PortState::Unattached,
            faults: Some(iasis_protocol::PortFaults {
                power: true,
                cc: false,
            }),
            command_result: CommandResult::Unconfirmed,
            ..PortStatus::default()
        };
        assert_eq!(label(&port, 0, false), "--");
        assert!(!attention(&port));
        assert_eq!(fault(&port), None);
        port.state = PortState::Fault;
        let error = PortError::PortProtection {
            pins: iasis_protocol::PortFaults {
                cc: true,
                power: false,
            },
            converter_status: None,
        };
        port.error = Some(error);
        port.operation = Some(OperationStatus {
            kind: iasis_protocol::JobKind::Restore,
            ecid: 1,
            phase: OperationPhase::Complete,
            progress: 100,
        });
        assert_eq!(label(&port, 0, false), "FAIL");
        assert!(attention(&port));
        status.ports[0] = port;
        assert_eq!(
            view(&status, &selecting(0), 0).lines,
            pair(error.text(), "")
        );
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
    fn a_selected_port_shows_the_power_its_supply_delivers() {
        let usb = |type_c_ma| PortStatus {
            state: PortState::Ready,
            type_c_ma,
            ..contract(0, 0)
        };
        for (port, row) in [
            (contract(20_000, 2250), "20V 2.25A 45W"),
            (contract(20_000, 780), "20V 780mA 16W"),
            (contract(5000, 0), "5V 0A 0W"),
            (usb(900), "5V 900mA 5W"),
            (usb(1500), "5V 1.5A 8W"),
            (usb(3000), "5V 3A 15W"),
            // The host's 5 V / 0 mA contract carries Apple commands, not charging.
            (
                PortStatus {
                    supply: Supply::HostPresence,
                    ..contract(5000, 0)
                },
                "",
            ),
        ] {
            let mut status = Status::default();
            status.ports[0] = port;
            assert_eq!(view(&status, &selecting(0), 0).lines, pair("", row));
        }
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
            button.sample(&status, None, down, now);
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
                brick_input_fault: true,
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
                        button.sample(&status, None, true, at);
                    }
                }
                17_600 => {
                    status = Status::default();
                    button = Button::default();
                }
                18_400 => {
                    status.settings.name = iasis_protocol::HubName::new("Workshop Bench 2").unwrap()
                }
                18_600 => status.supply = Supply::Brick,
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
