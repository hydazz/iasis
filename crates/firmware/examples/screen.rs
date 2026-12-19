//! Export firmware frames: an annotated SVG for the README, the site's picture of a selected
//! port, and a bitmap texture for the 3D model.

use std::{fmt::Display, fs, io, path::Path};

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
use iasis_pd::{
    Cable, Contract, fixed_offers,
    power::{DemandState, Grant, PortDemand, allocate, charging_budget_mw},
};
use iasis_protocol::{DebugActions, HostSession, Link, Port, PortState, Status, Supply};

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
/// Action codes for DFU over USB, DFU and reboot.
const READY: [u16; 12] = [0x0606, 0x0106, 0x0105, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// Simulated VBUS offset above each contract voltage, in mV.
const OVER: [u16; 5] = [20, 80, 30, 30, 20];
const LINKS: [Link; 5] = [Link::Usb2, Link::Usb2, Link::Usb2, Link::Usb3, Link::Usb3];

/// Budget voltage of a 20 V, 4.7 A supply.
const CHARGER_MV: u16 = 19_400;
const CHARGER_50MA: u8 = 94;

/// The site's callouts point at this port's box and readings.
const SITE_PORT: Port = Port::ALL[0];

fn main() -> io::Result<()> {
    let status = status();
    let frame = draw(&status, None);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    fs::write(root.join("screen.svg"), diagram(&frame))?;
    let site = draw(&status, Some(SITE_PORT));
    fs::write(
        root.join("../../site/src/assets/screen-port.svg"),
        bare(&site),
    )?;
    let renders = root.join("../../build/renders");
    fs::create_dir_all(&renders)?;
    fs::write(renders.join("screen.bmp"), bitmap(&frame))
}

fn status() -> Status {
    let budget = charging_budget_mw(CHARGER_MV, CHARGER_50MA, false);
    let reserved = settle(budget);
    let mut status = Status {
        supply: Supply::Brick,
        bus_mv: Some(20_040),
        charging_budget_mw: budget,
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
        port.supply = Supply::Brick;
        port.debug_actions = DebugActions::Listed(READY);
        port.contract_mv = millivolts;
        port.contract_ma = milliamps;
        port.allocated_mw = reserved[i];
        port.vbus_mv = Some(millivolts + OVER[i]);
        port.link = Some(LINKS[i]);
    }
    status
}

fn settle(budget: u32) -> [u32; 5] {
    let mut ports = CONTRACTS.map(|(millivolts, milliamps)| {
        let contract = Contract {
            millivolts,
            operating_ma: milliamps,
            limit_ma: milliamps,
        };
        PortDemand {
            attached: true,
            active: Some(contract),
            demand: DemandState::Satisfied(contract),
            ..Default::default()
        }
    });
    // Each round can shrink what the last one advertised.
    for _ in 0..8 {
        let grants = allocate(budget, CHARGER_MV, ports);
        for (port, grant) in ports.iter_mut().zip(grants) {
            let Grant::Brick { mw, .. } = grant else {
                panic!("a port lost power");
            };
            port.advertised_mw = fixed_offers(mw, CHARGER_MV, false, Cable::Standard).cost_mw();
        }
    }
    ports.map(|port| port.allocated_mw(true))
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

const PIXEL: f64 = 5.0;
const CANVAS: f64 = 1120.0;
const BEZEL: f64 = 14.0;
const FONT: f64 = 26.0;
const LEFT: f64 = (CANVAS - WIDTH as f64 * PIXEL) / 2.0;
const TOP: f64 = 114.0;
const FRAME_LEFT: f64 = LEFT - BEZEL;
const FRAME_TOP: f64 = TOP - BEZEL;
const FRAME_RIGHT: f64 = CANVAS - FRAME_LEFT;
const FRAME_BOTTOM: f64 = TOP + HEIGHT as f64 * PIXEL + BEZEL;

fn x(column: f64) -> f64 {
    LEFT + column * PIXEL
}

fn y(row: f64) -> f64 {
    TOP + row * PIXEL
}

fn n(value: f64) -> impl Display {
    (value * 10.0).round() / 10.0
}

fn lit(frame: &Frame, column: u32, row: u32) -> bool {
    frame.pixel(Point::new(column as i32, row as i32)) == Some(BinaryColor::On)
}

/// Centre the callout between the first and last matching columns.
fn middle(
    frame: &Frame,
    columns: std::ops::Range<u32>,
    rows: std::ops::Range<u32>,
    on: bool,
) -> f64 {
    let found = || {
        columns
            .clone()
            .filter(|&column| rows.clone().any(|row| lit(frame, column, row) == on))
    };
    let (first, last) = (found().min().unwrap(), found().max().unwrap());
    f64::from(first + last + 1) / 2.0
}

#[derive(Default)]
struct Callouts {
    leaders: Vec<String>,
    dots: String,
    labels: String,
}

impl Callouts {
    fn line(&mut self, (dot_x, dot_y): (f64, f64), (end_x, end_y): (f64, f64)) {
        let (dot_x, dot_y) = (n(dot_x), n(dot_y));
        self.leaders
            .push(format!("M{dot_x} {dot_y} L{} {}", n(end_x), n(end_y)));
        self.dots += &format!(r#"<circle cx="{dot_x}" cy="{dot_y}" r="4"/>"#);
    }

    fn label(&mut self, at: f64, base: f64, anchor: &str, text: &str) {
        let (at, base) = (n(at), n(base));
        self.labels +=
            &format!(r#"<text x="{at}" y="{base}" text-anchor="{anchor}">{text}</text>"#);
    }

    fn vertical(&mut self, column: f64, tier: f64, anchor: &str, text: &str, above: bool) {
        let column = x(column);
        let (dot, base, end) = if above {
            let base = FRAME_TOP - 30.0 - (tier - 1.0) * 42.0;
            (TOP, base, base + 8.0)
        } else {
            let base = FRAME_BOTTOM + 48.0 + (tier - 1.0) * 42.0;
            (y(61.0), base, base - 20.0)
        };
        let shift = match anchor {
            "end" => 8.0,
            "start" => -8.0,
            _ => 0.0,
        };
        self.line((column, dot), (column, end));
        self.label(column + shift, base, anchor, text);
    }

    fn left(&mut self, dot: (f64, f64), text: &str) {
        let (dot_x, dot_y) = dot;
        let row = dot_y.floor();
        let at = FRAME_LEFT - 40.0;
        self.line((x(dot_x), y(dot_y)), (at + 12.0, y(row) + PIXEL / 2.0));
        self.label(at, y(row) + PIXEL / 2.0 + FONT * 0.35, "end", text);
    }
}

/// Lit pixels as one path, a rectangle per run along each row.
fn pixel_path(frame: &Frame, left: f64, top: f64, size: f64) -> String {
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
            let run = f64::from(column - start) * size;
            path += &format!(
                "M{} {}h{run}v{size}h{}z",
                left + f64::from(start) * size,
                top + f64::from(row) * size,
                -run
            );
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
        pixel_path(frame, 0.0, 0.0, 1.0)
    )
}

fn diagram(frame: &Frame) -> String {
    let pixels = pixel_path(frame, LEFT, TOP, PIXEL);

    // The columns and rows come from the layout in `display.rs`.
    let mut callouts = Callouts::default();
    let name = middle(frame, 18..95, 1..10, false);
    callouts.vertical(name, 1.0, "middle", "Hub Name", true);
    callouts.vertical(104.5, 2.0, "end", "Internet Sharing", true);
    callouts.vertical(115.5, 1.0, "middle", "Host", true);
    callouts.vertical(124.5, 2.0, "start", "External Power", true);
    callouts.left((0.0, 18.5), "Selected Ports");
    callouts.left((1.0, 45.5), "Port Voltage");
    let supply = middle(frame, 0..64, 54..61, true);
    callouts.vertical(supply, 1.0, "end", "Supply Voltage", false);
    let watts = middle(frame, 64..128, 54..61, true);
    let text = "Allocated/Available Watts";
    callouts.vertical(watts, 1.0, "start", text, false);

    // Keep the callout clear of port 5's link bars.
    const BAR: f64 = 4.0;
    let (key_x, key_y) = (FRAME_RIGHT + 40.0, y(19.0));
    callouts.line((x(126.5), key_y), (key_x - 12.0, key_y));
    for (row, bars, text) in [(-1.0, 1, "USB2"), (1.0, 2, "USB3")] {
        let base = key_y + 9.0 + row * 18.0;
        for bar in 0..bars {
            let height = 3.0 * f64::from(bar + 1) * BAR;
            callouts.labels += &format!(
                r#"<rect x="{}" y="{}" width="{}" height="{height}" stroke="none"/>"#,
                n(key_x + 3.0 * f64::from(bar) * BAR),
                n(base - height),
                2.0 * BAR,
            );
        }
        let at = n(key_x + 5.0 * BAR + 9.0);
        callouts.labels += &format!(r#"<text x="{at}" y="{}">{text}</text>"#, n(base));
    }

    let height = FRAME_BOTTOM + 64.0;
    let (frame_width, frame_height) = (FRAME_RIGHT - FRAME_LEFT, FRAME_BOTTOM - FRAME_TOP);
    let Callouts {
        leaders,
        dots,
        labels,
    } = callouts;
    let leaders = leaders.join(" ");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{CANVAS}" height="{height}" viewBox="0 0 {CANVAS} {height}">
<style>
.c{{fill:#59636e;stroke:#59636e}}
text{{font:{FONT}px -apple-system,BlinkMacSystemFont,"Segoe UI","Noto Sans",Helvetica,Arial,sans-serif;stroke:none}}
@media (prefers-color-scheme:dark){{.c{{fill:#9198a1;stroke:#9198a1}}}}
</style>
<rect x="{FRAME_LEFT}" y="{FRAME_TOP}" width="{frame_width}" height="{frame_height}" rx="10" fill="#000"/>
<path fill="#fff" d="{pixels}"/>
<g class="c">
<path fill="none" stroke-width="2" d="{leaders}"/>
{dots}
{labels}
</g>
</svg>
"##
    )
}
