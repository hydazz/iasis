//! Status and button feedback on the 128×64 screen.

use core::fmt::Write;

use embedded_graphics::{
    mono_font::{
        MonoTextStyle,
        ascii::{FONT_5X8, FONT_6X10},
    },
    pixelcolor::BinaryColor,
    prelude::*,
    primitives::{Circle, Line, PrimitiveStyle, Rectangle},
    text::{Baseline, Text},
};
use heapless::{String, Vec};
use iasis_protocol::{
    AppleMode, CommandError, CommandResult, Gesture, Link, Port, PortAction, PortError, PortState,
    PortStatus, RestorePhase, Status, Supply, Usb,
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
    Activity(u8),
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
    let tick = (now / FRAME_MS % 3) as u8;
    let columns = status.ports.each_ref().map(|port| {
        let indicator = if attention(port) {
            Indicator::Attention
        } else {
            match port.restore.map(|r| (r.phase, r.progress)) {
                _ if let Some(percent) = fetching(port) => {
                    Indicator::Progress((u32::from(percent) * 23).div_ceil(100))
                }
                Some((RestorePhase::Preparing, _) | (RestorePhase::Running, 0)) => {
                    Indicator::Activity(tick)
                }
                Some((RestorePhase::Running, percent)) => {
                    Indicator::Progress((u32::from(percent) * 23).div_ceil(100).min(22))
                }
                _ => Indicator::None,
            }
        };
        (
            label(port, now, status.restore_session().is_some()),
            indicator,
        )
    });
    let face = if status.i2c_root_fault
        || status.brick_input_fault
        || columns.iter().any(|(_, i)| *i == Indicator::Attention)
    {
        Face::Fault
    } else if columns
        .iter()
        .any(|(_, i)| matches!(i, Indicator::Activity(_) | Indicator::Progress(_)))
    {
        Face::Busy(tick)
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
    } else if let Some(lines) = selected
        .map(|port| details(status, port))
        .filter(|lines| !lines[0].is_empty())
    {
        view.lines = lines;
    } else if let Some(notice) = button.notice(now) {
        view.lines = pair(notice, "");
    } else if let Some(port) = selected {
        view.lines = readings(port);
    } else {
        for (cell, port) in view.cells.iter_mut().zip(&status.ports) {
            if let Some(mv) = port.vbus_mv.map(u32::from)
                && port.occupied()
            {
                if mv >= 9950 {
                    write!(cell, "{}V", (mv + 500) / 1000).unwrap();
                } else {
                    let tenths = (mv + 50) / 100;
                    write!(cell, "{}.{}V", tenths / 10, tenths % 10).unwrap();
                }
            }
        }
        view.lines[1] = overview(status);
    }
    view
}

fn pair(first: &str, second: &str) -> [String<32>; 2] {
    [first.try_into().unwrap(), second.try_into().unwrap()]
}

fn attention(port: &PortStatus) -> bool {
    port.error.is_some()
        || port.state == PortState::Fault
        || (port.restore.is_none()
            && matches!(port.state, PortState::Ready | PortState::Contract)
            && matches!(
                port.attachment_result(),
                CommandResult::Failed(_) | CommandResult::Unconfirmed
            ))
        || port
            .restore
            .is_some_and(|r| matches!(r.phase, RestorePhase::Failed | RestorePhase::Unconfirmed))
}

fn fetching(port: &PortStatus) -> Option<u8> {
    port.fetch.filter(|_| {
        port.restore
            .is_none_or(|job| job.phase == RestorePhase::Preparing)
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
    if fetching(port).is_some() {
        return "REST";
    }
    if let Some(job) = port.restore {
        return match job.phase {
            RestorePhase::Preparing | RestorePhase::Running => "REST",
            RestorePhase::Reported => "DONE",
            RestorePhase::Unconfirmed => "UNKN",
            RestorePhase::Failed => "FAIL",
        };
    }
    if matches!(port.state, PortState::Ready | PortState::Contract) {
        let usb = port.observed.map(|seen| seen.usb);
        if usb == Some(Usb::Apple(AppleMode::Restore)) {
            return "REST";
        }
        if let Some(request) = port.mode_request() {
            return if request.pending(now) { "BUSY" } else { "UNKN" };
        }
        match usb {
            Some(Usb::Apple(AppleMode::Dfu | AppleMode::KisDfu)) => return "DFU",
            Some(Usb::Apple(AppleMode::Recovery)) => return "REC",
            _ => {}
        }
        match port.attachment_result() {
            CommandResult::Failed(_) => return "FAIL",
            CommandResult::Unconfirmed => return "UNKN",
            CommandResult::Pending => return "BUSY",
            _ => {}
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

fn details(status: &Status, port: &PortStatus) -> [String<32>; 2] {
    if let Some(error) = port.error {
        let mut lines = pair(error.text(), "");
        match error {
            PortError::PortProtection {
                pins: f,
                converter_status,
            } => {
                let pins = match (f.cc, f.power) {
                    (true, true) => "CC and power",
                    (true, false) => "CC",
                    (false, true) => "Power",
                    (false, false) => "",
                };
                lines[1].push_str(pins).unwrap();
                if let Some(raw) = converter_status {
                    write!(lines[1], " {raw:#04x}").unwrap();
                }
            }
            PortError::ConverterStatus { raw } => write!(lines[1], "STATUS {raw:#04x}").unwrap(),
            PortError::ConverterMode { raw, .. } => write!(lines[1], "MODE {raw:#04x}").unwrap(),
            PortError::ConverterCurrentLimitDisabled { raw } => {
                write!(lines[1], "IOUT_LIMIT {raw:#04x}").unwrap()
            }
            PortError::StageReadback { register, raw, .. } => {
                write!(lines[1], "Reg {register:#04x} = {raw:#x}").unwrap()
            }
            PortError::I2c {
                address, operation, ..
            } => {
                use iasis_protocol::I2cOperation::*;
                let (op, byte) = match operation {
                    Read { register } => ("R", Some(register)),
                    Write { register } => ("W", register),
                    Select { mask } => ("Select", Some(mask)),
                    DisplayWrite { control } => ("W", Some(control)),
                };
                write!(lines[1], "{op} {address:#04x}").unwrap();
                if let Some(byte) = byte {
                    write!(lines[1], " {byte:#04x}").unwrap();
                }
            }
            _ => {}
        }
        return lines;
    }
    if port.state == PortState::Fault {
        return pair("Port fault", "");
    }
    if let Some(percent) = fetching(port) {
        let mut lines = pair("Fetching image", "");
        write!(lines[1], "{percent}%").unwrap();
        return lines;
    }
    if let Some(job) = port.restore {
        return match job.phase {
            RestorePhase::Preparing => pair("Preparing", ""),
            RestorePhase::Running => {
                let mut lines = pair("Installing", "");
                if job.progress > 0 {
                    write!(lines[1], "{}%", job.progress.min(99)).unwrap();
                }
                lines
            }
            RestorePhase::Reported => pair("Done", ""),
            RestorePhase::Unconfirmed => pair("Outcome unknown", "Check host"),
            RestorePhase::Failed => pair("Install failed", "Check host"),
        };
    }
    if port.state == PortState::WaitingPower {
        let mut lines = pair("Waiting for power", "");
        if let Some(error) = status.upstream_error {
            lines[1].push_str(error.text()).unwrap();
        } else if status.supply == Supply::Brick {
            lines[1].push_str("Charging power in use").unwrap();
        } else if status.host_allowance_ma == 0 || status.host_power_short {
            lines[1].push_str("Connect power supply").unwrap();
        } else {
            write!(lines[1], "Host offers {}mA", status.host_allowance_ma).unwrap();
        }
        return lines;
    }
    if let Some(request) = port.mode_request()
        && matches!(port.state, PortState::Ready | PortState::Contract)
    {
        return match request.action {
            PortAction::Reboot => pair("Reboot sent", ""),
            _ if status.host.is_some() => pair("DFU sent", "Waiting for USB"),
            _ => pair("DFU sent", "No host to confirm"),
        };
    }
    let message = if matches!(port.state, PortState::Ready | PortState::Contract) {
        match port.attachment_result() {
            CommandResult::Pending => "Sending signal",
            CommandResult::Unconfirmed => return pair("No PD reply", "Check target"),
            CommandResult::Failed(error) => match error {
                CommandError::StaleAttachment => "Attachment changed",
                CommandError::NotReady => "Target not ready",
                CommandError::Busy => "Target busy",
                CommandError::Hardware => "Hardware error",
                CommandError::Transmission => "Signal failed",
                CommandError::Unsupported => "Action unsupported",
                CommandError::Mapping => "Mapping mismatch",
            },
            _ => "",
        }
    } else {
        ""
    };
    pair(message, "")
}

fn watts(milliwatts: u32) -> u32 {
    (milliwatts + 500) / 1000
}

fn readings(port: &PortStatus) -> [String<32>; 2] {
    if !port.occupied() {
        return pair("No target", "");
    }
    let mut lines = pair("", "");
    if let Some(mv) = port.vbus_mv {
        write!(lines[0], "VBUS {}.{:02}V", mv / 1000, mv % 1000 / 10).unwrap();
    }
    let link = match port.link {
        Some(Link::Usb2) => Some("USB2"),
        Some(Link::Usb3) => Some("USB3"),
        Some(Link::Down) | None => None,
    };
    if let Some(link) = link {
        if !lines[0].is_empty() {
            lines[0].push(' ').unwrap();
        }
        lines[0].push_str(link).unwrap();
    }
    if port.supply == Supply::HostPresence {
        if port.contract_mv > 0 {
            lines[1].push_str("No charging").unwrap();
        }
        return lines;
    }
    let (kind, mv, ma) = if port.contract_mv > 0 {
        ("PD", port.contract_mv, port.contract_ma)
    } else if port.type_c_ma > 0 {
        ("USB", 5000, port.type_c_ma)
    } else {
        return lines;
    };
    write!(lines[1], "{kind} {}V ", mv / 1000).unwrap();
    iasis_pd::write_current(&mut lines[1], ma).unwrap();
    let mw = u32::from(mv) * u32::from(ma) / 1000;
    write!(lines[1], " ({}W)", watts(mw)).unwrap();
    lines
}

fn overview(status: &Status) -> String<32> {
    let mut line = String::new();
    if status.supply != Supply::Brick
        && let Some(error) = status.upstream_error
    {
        line.push_str(error.text()).unwrap();
    } else if status.supply == Supply::Off {
        line.push_str("Target power off").unwrap();
    } else if let Some(seconds) = status.host.and_then(|host| host.restore_remaining_secs) {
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
            Indicator::Activity(active) => {
                for i in 0..3 {
                    let style = if i == *active {
                        PrimitiveStyle::with_fill(ON)
                    } else {
                        PrimitiveStyle::with_stroke(ON, 1)
                    };
                    Circle::new(Point::new(x + 3 + i32::from(i) * 7, 34), 4)
                        .into_styled(style)
                        .draw(target)?;
                }
            }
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
    use iasis_protocol::{DebugActions, Orientation, RestoreStatus};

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
        for now in [0, 3000, 15_000, 90_000] {
            let view = view(&status, &one, now);
            assert_eq!(view.ports, 1);
            assert_eq!(view.lines, pair("", "PD 5V 900mA (5W)"));
        }
        let empty = selecting(2);
        let vacant = view(&status, &empty, 0);
        assert_eq!((vacant.ports, &*vacant.lines[0]), (0, "No target"));
        status.i2c_root_fault = true;
        assert_eq!(
            view(&status, &one, 0).lines,
            pair("I2C fault", "Targets off")
        );
    }

    #[test]
    fn a_selected_port_shows_its_contract_and_measured_voltage() {
        let mut status = Status::default();
        status.ports[0] = contract(20_000, 2250);
        let button = selecting(0);
        status.ports[0].vbus_mv = None;
        assert_eq!(
            view(&status, &button, 0).lines,
            pair("", "PD 20V 2.25A (45W)")
        );
        status.ports[0].vbus_mv = Some(5038);
        assert_eq!(
            view(&status, &button, 0).lines,
            pair("VBUS 5.03V", "PD 20V 2.25A (45W)")
        );
        status.ports[0] = PortStatus {
            allocated_mw: iasis_pd::Contract::USB_DEFAULT.cost_mw(),
            ..contract(5000, 0)
        };
        assert_eq!(view(&status, &button, 0).lines[1], "PD 5V 0A (0W)");
        status.ports[0] = PortStatus {
            supply: Supply::HostPresence,
            ..contract(5000, 0)
        };
        assert_eq!(view(&status, &button, 0).lines, pair("", "No charging"));
    }

    #[test]
    fn power_rows_center_the_whole_line() {
        let usb = |type_c_ma| PortStatus {
            state: PortState::Ready,
            type_c_ma,
            ..contract(0, 0)
        };
        for (port, row) in [
            (contract(20_000, 780), "PD 20V 780mA (16W)"),
            (contract(20_000, 220), "PD 20V 220mA (4W)"),
            (contract(5000, 30), "PD 5V 30mA (0W)"),
            (contract(5000, 0), "PD 5V 0A (0W)"),
            (usb(900), "USB 5V 900mA (5W)"),
            (usb(1500), "USB 5V 1.5A (8W)"),
            (usb(3000), "USB 5V 3A (15W)"),
        ] {
            let mut status = Status::default();
            status.ports[0] = port;
            let view = view(&status, &selecting(0), 0);
            assert_eq!(view.lines[1], row);
            let frame = frame(&view);
            let mut lit =
                (0..128).filter(|&x| (54..64).any(|y| frame.pixel(Point::new(x, y)) == Some(ON)));
            let left = lit.next().unwrap();
            let right = 127 - lit.next_back().unwrap();
            assert!(left.abs_diff(right) <= 2, "{row}: {left}, {right}");
        }
    }

    #[test]
    fn power_only_and_usb_attachments_share_a_label() {
        use iasis_protocol::Observed;
        let mut status = Status::default();
        status.ports[0] = PortStatus {
            state: PortState::Ready,
            enabled: true,
            vbus_mv: Some(5038),
            supply: Supply::HostPresence,
            ..PortStatus::default()
        };
        for (link, usb, reading) in [
            (None, None, "VBUS 5.03V"),
            (Some(Link::Down), Some(Usb::Absent), "VBUS 5.03V"),
            (Some(Link::Usb3), None, "VBUS 5.03V USB3"),
            (None, Some(Usb::Other), "VBUS 5.03V"),
        ] {
            status.ports[0].link = link;
            status.ports[0].observed = usb.map(|usb| Observed { usb, ecid: None });
            let view = view(&status, &selecting(0), 0);
            assert_eq!(view.columns[0].0, "CONN");
            assert_eq!(view.lines, pair(reading, ""));
            assert_eq!(status.gesture_mask(Gesture::Dfu), 0);
            assert_eq!(status.gesture_mask(Gesture::Restore), 0);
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
    }

    #[test]
    fn a_host_names_the_mode_and_a_sent_dfu_waits_for_one() {
        use iasis_protocol::{HostSession, Observed, Request};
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
            "UNKN"
        );
        assert_eq!(
            view(&status, &button, 0).lines,
            pair("DFU sent", "No host to confirm")
        );
        status.host = Some(HostSession {
            id: 1,
            restore_ready: false,
            internet_sharing: false,
            restore_remaining_secs: None,
        });
        assert!(view(&status, &button, 0).connected);
        status.ports[0].observed = seen(AppleMode::Booted);
        assert_eq!(label(&status.ports[0], 0, false), "BUSY");
        assert_eq!(
            view(&status, &button, 0).lines,
            pair("DFU sent", "Waiting for USB")
        );
        for mode in [AppleMode::Dfu, AppleMode::KisDfu] {
            status.ports[0].observed = seen(mode);
            assert_eq!(label(&status.ports[0], 0, false), "DFU");
            assert_eq!(view(&status, &button, 0).lines, pair("", "PD 9V 3A (27W)"));
        }
        status.ports[0].request = None;
        assert_eq!(label(&status.ports[0], 0, false), "DFU");
        status.ports[0].fetch = Some(43);
        assert_eq!(label(&status.ports[0], 0, false), "REST");
        assert_eq!(
            view(&status, &button, 0).lines,
            pair("Fetching image", "43%")
        );
        status.ports[0].restore = Some(RestoreStatus {
            ecid: 1,
            phase: RestorePhase::Preparing,
            progress: 0,
        });
        assert_eq!(label(&status.ports[0], 0, false), "REST");
        assert_eq!(
            view(&status, &button, 0).lines,
            pair("Fetching image", "43%")
        );
        status.ports[0].fetch = None;
        assert_eq!(label(&status.ports[0], 0, false), "REST");
        status.ports[0].restore = None;
        status.ports[0].observed = seen(AppleMode::Recovery);
        assert_eq!(label(&status.ports[0], 0, false), "REC");
        status.ports[0].observed = seen(AppleMode::Booted);
        assert_eq!(label(&status.ports[0], 0, false), "RDY");
        status.ports[0].request = Some(Request {
            action: PortAction::Reboot,
            at_ms: 0,
        });
        assert_eq!(label(&status.ports[0], 0, false), "BUSY");
        assert_eq!(view(&status, &button, 0).lines, pair("Reboot sent", ""));
    }

    #[test]
    fn a_debug_port_without_dfu_keeps_its_power_readings() {
        let mut status = Status::default();
        // An M1 Mac's other port lists only reboot. An M5 also lists DFU.
        for list in [
            [0x0105, 0x0303, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            [0x4606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ] {
            status.ports[0] = PortStatus {
                debug_actions: DebugActions::Listed(list),
                ..contract(5000, 2000)
            };
            assert!(!status.ports[0].offers(PortAction::Dfu));
            assert_eq!(label(&status.ports[0], 0, false), "RDY");
            assert_eq!(view(&status, &selecting(0), 0).lines[1], "PD 5V 2A (10W)");
        }
        assert_eq!(label(&contract(5000, 2000), 0, false), "RDY");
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
        assert_eq!(view(&status, &button, 0).lines[1], "PD 5V 0A (0W)");
        for now in [10, 50, 600] {
            button.sample(&status, None, true, now);
        }
        let menu = view(&status, &button, 600);
        assert_eq!(menu.lines[0], "Use target's DFU port");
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
        assert_eq!(after.name, status.settings.name);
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
        status.host = None;
        assert!(shows(&status, PLUG, 122));
        assert!(shows(&status, &["........."; 9], 111));
    }

    #[test]
    fn sharing_adds_the_network_glyph_beside_usb_even_with_a_full_title() {
        let mut status = Status {
            supply: Supply::Brick,
            host: Some(iasis_protocol::HostSession {
                id: 1,
                restore_ready: false,
                internet_sharing: false,
                restore_remaining_secs: None,
            }),
            ..Status::default()
        };
        status.settings.name = iasis_protocol::HubName::new("ABCDEFGHIJKLMNOP").unwrap();
        let button = Button::default();
        let idle = view(&status, &button, 0);
        status.host.as_mut().unwrap().internet_sharing = true;
        let active = view(&status, &button, 0);
        assert_eq!(active.changed_pages(Some(&idle)), 0b11);
        let before = frame(&idle);
        let after = frame(&active);
        for point in after.bounding_box().points() {
            if (100..109).contains(&point.x) && (1..10).contains(&point.y) {
                assert_eq!(before.pixel(point), Some(ON));
                let ink = NETWORK[(point.y - 1) as usize].as_bytes()[(point.x - 100) as usize];
                assert_eq!(after.pixel(point), Some(if ink == b'#' { OFF } else { ON }));
            } else {
                assert_eq!(after.pixel(point), before.pixel(point));
            }
        }
        status.host = None;
        let disconnected = view(&status, &button, 0);
        assert!(!disconnected.internet_sharing);
        assert_eq!(disconnected.changed_pages(Some(&active)), 0b11);
    }

    #[test]
    fn a_selected_port_names_its_link() {
        let mut status = Status::default();
        status.ports[0] = contract(9000, 3000);
        status.ports[0].vbus_mv = Some(9030);
        let button = selecting(0);
        let line = |status: &Status| view(status, &button, 0).lines[0].clone();
        assert_eq!(line(&status), "VBUS 9.03V");
        for (link, text) in [
            (Link::Down, "VBUS 9.03V"),
            (Link::Usb2, "VBUS 9.03V USB2"),
            (Link::Usb3, "VBUS 9.03V USB3"),
        ] {
            status.ports[0].link = Some(link);
            assert_eq!(line(&status), text);
        }
        status.ports[0].link = Some(Link::Down);
        let before = view(&status, &button, 0);
        assert_eq!(before.bars, [0; 5]);
        status.ports[0].link = Some(Link::Usb3);
        status.ports[1].link = Some(Link::Usb2);
        let after = view(&status, &button, 0);
        assert_eq!(after.bars, [2, 1, 0, 0, 0]);
        assert_eq!(
            after.changed_pages(Some(&before)) & 0b0000_0110,
            0b0000_0110
        );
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
        assert_eq!(
            view(&status, &selecting(3), 0).lines[1],
            "USB 5V 900mA (5W)"
        );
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
        let limited = Status::default();
        assert_eq!(view(&limited, &button, 0).lines[1], "Target power off");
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
            restore: Some(RestoreStatus {
                ecid: 1,
                phase: RestorePhase::Running,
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
        assert_eq!(
            view(&status, &all, 0).lines,
            pair("Power fault", "Targets off")
        );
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
            pair("Installing", "42%")
        );
        let session = crate::host_session::Session::default();
        assert!(session.report(status.host.unwrap(), 0));
        status.host = session.active(iasis_protocol::HOST_SESSION_MS);
        assert_eq!(view(&status, &all, 0).lines, power.lines);
    }

    #[test]
    fn selected_job_uses_the_workspace_without_repeating_the_port() {
        let mut status = Status::default();
        status.ports[1] = PortStatus {
            command_result: CommandResult::Acknowledged,
            ..contract(5000, 900)
        };
        let button = selecting(1);
        assert_eq!(view(&status, &button, 0).lines[1], "PD 5V 900mA (5W)");
        status.ports[1].restore = Some(RestoreStatus {
            ecid: 1,
            phase: RestorePhase::Running,
            progress: 255,
        });
        assert_eq!(view(&status, &button, 0).lines, pair("Installing", "99%"));
        assert_eq!(view(&status, &Button::default(), 0).lines[0], "");
        status.ports[1].restore.as_mut().unwrap().progress = 0;
        assert_eq!(view(&status, &button, 0).lines, pair("Installing", ""));
        status.ports[1].restore.as_mut().unwrap().phase = RestorePhase::Reported;
        assert_eq!(view(&status, &button, 0).lines, pair("Done", ""));
        status.ports[1].error = Some(PortError::DischargeTimeout);
        assert_eq!(view(&status, &button, 0).lines[0], "Discharge timeout");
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
        status.ports[2].restore = Some(RestoreStatus {
            ecid: 1,
            phase: RestorePhase::Running,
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
        assert_eq!(view(&status, &button, 1300).lines[0], "Reboot requested");
        button.selected = Some(Port::ALL[0]);
        status.ports[0].error = Some(PortError::DischargeTimeout);
        assert_eq!(view(&status, &button, 1350).lines[0], "Discharge timeout");
        status.ports[0].error = None;
        assert_eq!(view(&status, &button, 3900).lines[1], "PD 5V 900mA (5W)");
    }

    #[test]
    fn waiting_explains_the_budget_without_repeating_selection() {
        let mut status = Status {
            ports: [PortStatus {
                enabled: true,
                state: PortState::WaitingPower,
                orientation: Some(Orientation::Cc1),
                ..PortStatus::default()
            }; 5],
            ..Status::default()
        };
        for port in 0..5 {
            let view = view(&status, &selecting(port), 0);
            assert_eq!(view.ports, 1 << port);
            assert_eq!(
                view.lines,
                pair("Waiting for power", "Connect power supply")
            );
        }

        // Host power carries some devices but not all of them.
        status.supply = Supply::HostPresence;
        status.host_allowance_ma = 1500;
        status.host_power_short = true;
        let waiting = pair("Waiting for power", "Connect power supply");
        assert_eq!(details(&status, &status.ports[0]), waiting);
        let all = Button::default();
        let overview = pair("", "Connect power supply");
        assert_eq!(view(&status, &all, 0).lines, overview);
        status.supply = Supply::Brick;
        assert_ne!(view(&status, &all, 0).lines, overview);
    }

    #[test]
    fn inactive_fault_pins_and_old_commands_do_not_override_an_idle_port() {
        let status = Status::default();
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
        assert_eq!(details(&status, &port), pair("", ""));
        port.state = PortState::Fault;
        port.error = Some(PortError::PortProtection {
            pins: iasis_protocol::PortFaults {
                cc: true,
                power: false,
            },
            converter_status: None,
        });
        port.restore = Some(RestoreStatus {
            ecid: 1,
            phase: RestorePhase::Reported,
            progress: 100,
        });
        assert_eq!(label(&port, 0, false), "FAIL");
        assert!(attention(&port));
        assert_eq!(details(&status, &port), pair("Protection tripped", "CC"));
    }

    #[test]
    fn the_easter_egg_redraws_every_page_as_each_frame_starts() {
        let status = Status::default();
        let mut button = Button::default();
        let plain = view(&status, &button, 0);
        assert_eq!((plain.egg, plain.due), (None, FRAME_MS));
        for (down, now) in [(false, 1), (true, 10), (true, 40), (true, 10_010)] {
            button.sample(&status, None, down, now);
        }
        let first = view(&status, &button, 10_010);
        assert_eq!((first.egg, first.due), (Some(0), 10_110));
        assert_eq!(first.changed_pages(Some(&plain)), 0xff);
        let second = view(&status, &button, 10_140);
        assert_eq!((second.egg, second.due), (Some(1), 10_210));
        assert_eq!(second.changed_pages(Some(&first)), 0xff);
        for (down, now) in [
            (false, 10_200),
            (false, 10_240),
            (true, 10_300),
            (true, 10_340),
        ] {
            button.sample(&status, None, down, now);
        }
        let after = view(&status, &button, 10_340);
        assert_eq!((after.egg, after.due), (None, 10_340 + FRAME_MS));
        assert_eq!(after.changed_pages(Some(&second)), 0xff);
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
                ..contract(0, 0)
            };
            port.restore = Some(RestoreStatus {
                ecid: index as u64 + 1,
                phase: RestorePhase::Running,
                progress: 37,
            });
        }
        let mut button = selecting(1);
        let pages = RefCell::new(Capture::default());
        let mut previous = None;
        // Draw into the previous frame to catch pixels left behind.
        for now in [
            0, 200, 400, 600, 800, 15_000, 17_600, 17_800, 18_000, 18_200,
        ] {
            if now == 400 {
                status.ports[4].restore.as_mut().unwrap().progress = 0;
            }
            if now == 17_600 {
                status = Status::default();
            }
            match now {
                15_000 => {
                    status.ports[1].restore = None;
                    for at in [14_000, 14_100, 15_000] {
                        button.sample(&status, None, true, at);
                    }
                }
                17_600 => button = Button::default(),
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
            if now < 17_600 {
                let frame = full.borrow();
                // A 23-pixel bar at 37% fills 9 pixels.
                let bar_row = &frame.pixels[4 * 128..4 * 128 + 23];
                for (x, column) in bar_row.iter().enumerate() {
                    assert_eq!(column & (1 << 5) != 0, x < 9);
                }
                if (400..=800).contains(&now) {
                    let active = (now / FRAME_MS % 3) as usize;
                    for i in 0..3 {
                        let center = 4 * 26 + 4 + i * 7;
                        assert_eq!(frame.pixels[4 * 128 + center] & (1 << 3) != 0, i == active);
                    }
                }
            }
            let changed = view.changed_pages(previous.as_ref());
            match now {
                0 => assert_eq!(changed, 0xff),
                200 | 17_800 | 18_000 => assert_eq!(changed, 0b11),
                18_200 => assert_eq!(changed, 0),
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
            assert_eq!(pages.borrow().pixels, full.borrow().pixels);
            previous = Some(view);
        }
    }
}
