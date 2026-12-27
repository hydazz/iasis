//! Export firmware frames: an annotated SVG for the README, the site's picture of a selected
//! port, and a bitmap texture for the 3D model.

use std::{fs, io, path::Path};

use embedded_graphics::{
    framebuffer::Framebuffer,
    image::GetPixel,
    pixelcolor::{
        BinaryColor,
        raw::{BigEndian, RawU1},
    },
    prelude::*,
};
use iasis_firmware::{button::Button, display};
use iasis_pd::{Contract, power::power_budget_mw};
use iasis_protocol::{
    AppleMode, HostSession, JobKind, Label, Link, Observed, OperationPhase, OperationStatus, Port,
    PortState, Status, Supply, Usb,
};

const WIDTH: u32 = 128;
const HEIGHT: u32 = 64;
type Frame = Framebuffer<BinaryColor, RawU1, BigEndian, 128, 64, 1024>;

/// Example port contracts in mV and mA.
const CONTRACTS: [(u16, u16); 5] = [
    (9_000, 1_500),
    (5_000, 1_000),
    (9_000, 1_200),
    (15_000, 1_000),
    (20_000, 600),
];
/// Simulated VBUS offset above each contract voltage, in mV.
const OVER: [u16; 5] = [20, 80, 30, 30, 20];
const LINKS: [Link; 5] = [Link::Usb2, Link::Usb2, Link::Usb2, Link::Usb3, Link::Usb3];

/// Budget voltage of a 20 V, 4.7 A supply.
const CHARGER_MV: u16 = 19_400;
const CHARGER_50MA: u8 = 94;

/// The callouts in the guide and on the site point at port 1.
const SELECTED: Port = Port::ALL[0];

fn main() -> io::Result<()> {
    let mut status = status();
    let frame = draw(&status, None);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    status.settings.port_labels[SELECTED.index()] = Label::new("Intake").unwrap();
    let site = draw(&status, Some(SELECTED));
    fs::write(
        root.join("../../site/src/assets/screen-port.svg"),
        bare(&site),
    )?;
    let jobs = batch(status);
    fs::write(root.join("screen.svg"), diagram(&frame, &jobs))?;
    let renders = root.join("../../build/renders");
    fs::create_dir_all(&renders)?;
    fs::write(renders.join("screen.bmp"), bitmap(&frame))
}

fn status() -> Status {
    let budget = power_budget_mw(CHARGER_MV, CHARGER_50MA, false);
    let mut status = Status {
        supply: Supply::External,
        bus_mv: Some(20_040),
        power_budget_mw: budget,
        host: Some(HostSession {
            id: 1,
            restore_ready: true,
            internet_sharing: true,
            restore_remaining_secs: None,
        }),
        ..Default::default()
    };
    for (i, port) in status.ports.iter_mut().enumerate() {
        let (millivolts, milliamps) = CONTRACTS[i];
        port.enabled = true;
        port.generation = 1;
        port.state = PortState::Contract;
        port.supply = Supply::External;
        port.contract_mv = millivolts;
        port.contract_ma = milliamps;
        port.reserved_mw = Contract::usb(millivolts, milliamps).cost_mw();
        port.vbus_mv = Some(millivolts + OVER[i]);
        port.link = Some(LINKS[i]);
    }
    status
}

/// The operator has selected the device that needs attention.
fn batch(mut status: Status) -> Frame {
    use OperationPhase::{Complete, Running, Unlock};
    for (index, phase, progress, mode) in [
        (0, Unlock, 0, AppleMode::Booted),
        (1, Complete, 100, AppleMode::Booted),
        (4, Running, 60, AppleMode::Restore),
    ] {
        let port = &mut status.ports[index];
        let ecid = index as u64 + 1;
        port.observed = Some(Observed {
            usb: Usb::Apple(mode),
            ecid: Some(ecid),
        });
        port.operation = Some(OperationStatus {
            ecid,
            kind: JobKind::Restore,
            phase,
            progress,
        });
    }
    draw(&status, Some(SELECTED))
}

fn draw(status: &Status, selected: Option<Port>) -> Frame {
    let now = 60_000;
    let mut button = Button::default();
    button.selected = selected;
    button.sample(status, None, false, false, now);
    let mut frame = Frame::new();
    display::draw(&mut frame, &display::view(status, &button, now)).unwrap();
    frame
}

/// A 1-bit BMP, which stores the bottom row first.
fn bitmap(frame: &Frame) -> Vec<u8> {
    let pixels = frame.data();
    let start = 62;
    let mut bmp = b"BM".to_vec();
    // File size, reserved, pixel offset, then the 40-byte header: width, height.
    for word in [start + pixels.len() as u32, 0, start, 40, WIDTH, HEIGHT] {
        bmp.extend(word.to_le_bytes());
    }
    bmp.extend([1, 0, 1, 0]); // planes and bits per pixel
    for word in [0, pixels.len() as u32, 0, 0, 2, 0] {
        bmp.extend(word.to_le_bytes());
    }
    bmp.extend([0, 0, 0, 0, 255, 255, 255, 0]);
    for row in pixels.chunks(WIDTH as usize / 8).rev() {
        bmp.extend(row);
    }
    bmp
}

fn lit(frame: &Frame, column: u32, row: u32) -> bool {
    frame.pixel(Point::new(column as i32, row as i32)) == Some(BinaryColor::On)
}

/// Lit pixels as one path, a rectangle per run along each row.
fn pixel_path(frame: &Frame) -> String {
    let mut path = String::new();
    for row in 0..HEIGHT {
        let mut column = 0;
        while column < WIDTH {
            let start = column;
            while column < WIDTH && lit(frame, column, row) {
                column += 1;
            }
            if column == start {
                column += 1;
                continue;
            }
            let run = column - start;
            path += &format!("M{start} {row}h{run}v1h-{run}z");
        }
    }
    path
}

/// The screen alone, one unit per pixel.
fn bare(frame: &Frame) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {HEIGHT}" shape-rendering="crispEdges">
<rect width="{WIDTH}" height="{HEIGHT}" fill="#000"/>
<path fill="#fff" d="{}"/>
</svg>
"##,
        pixel_path(frame)
    )
}

/// Leaders point to the fixed rows and glyphs in `display::draw`. Both frames use
/// 3 SVG units per screen pixel so the text and bar indicators stay sharp.
fn diagram(overview: &Frame, selected: &Frame) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="624" height="528" viewBox="0 0 624 528">
<style>
text{{font:14px -apple-system,BlinkMacSystemFont,"Segoe UI","Noto Sans",Helvetica,Arial,sans-serif}}
.key{{fill:#495562}}
.leaders{{fill:none;stroke:#748496;stroke-width:1.5}}
@media (prefers-color-scheme:dark){{.key{{fill:#b5c1ce}}.leaders{{stroke:#899aab}}}}
</style>
<g fill="#08090a">
<rect x="111" y="48" width="402" height="210" rx="8"/>
<rect x="111" y="312" width="402" height="210" rx="8"/>
</g>
<g fill="white">
<path transform="translate(120 57) scale(3)" d="{overview}"/>
<path transform="translate(120 321) scale(3)" d="{selected}"/>
</g>
<defs>
<marker id="dot" markerWidth="6" markerHeight="6" refX="3" refY="3" markerUnits="userSpaceOnUse">
<circle cx="3" cy="3" r="2.5" fill="#8194aa"/>
</marker>
</defs>
<g class="leaders" marker-start="url(#dot)">
<path d="M433 57V38L402 16"/><path d="M466 57V27"/><path d="M493 57V38L525 16"/>
<path d="M120 113H99"/><path d="M121 194H99"/><path d="M499 113H528"/>
<path d="M257 244V269"/><path d="M377 244V269"/>
<path d="M128 377H99"/><path d="M118 411H99"/><path d="M120 460H99"/><path d="M477 432H527"/>
</g>
<g class="key">
<text x="395" y="21" text-anchor="end">Internet sharing</text>
<text x="466" y="21" text-anchor="middle">Host agent</text>
<text x="532" y="21">PD IN</text>
<g text-anchor="end">
<text x="92" y="118">Connected</text>
<text x="92" y="199">Port voltage</text>
<text x="92" y="382">Selected</text>
<text x="92" y="416">Check device</text>
<text x="92" y="465">Port label</text>
</g>
<path d="M535 102h4v6h-4z M535 123h4v6h-4z M541 117h4v12h-4z"/>
<text x="552" y="108">USB 2</text>
<text x="552" y="129">USB 3</text>
<text x="257" y="285" text-anchor="middle">Input voltage</text>
<text x="377" y="285" text-anchor="middle">Allocated / budget</text>
<text x="533" y="437">Progress</text>
</g>
</svg>
"##,
        overview = pixel_path(overview),
        selected = pixel_path(selected)
    )
}
