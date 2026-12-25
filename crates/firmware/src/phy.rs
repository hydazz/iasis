//! FUSB302B source controller and USB PD PHY. The controller's automatic GoodCRC misses
//! Get_Source_Cap_Extended because the message type shares GoodCRC's low 4 bits. Advertise
//! PD 2.0 to avoid that PD 3 exchange. See the [FUSB302B
//! datasheet](https://www.onsemi.com/pdf/datasheet/fusb302b-d.pdf).

use core::cell::{Cell, RefCell};

use core::future::Future;

use embassy_futures::select::{Either3, select3};
use embassy_rp::{gpio::Input, mode::Async};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, mutex::Mutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use heapless::{Deque, Vec};
use iasis_firmware::{message::Message, request::Tx};
use iasis_pd::{Offers, apple, cable};
use iasis_protocol::{CableMarker, CommandResult, I2cFailure, Orientation, PortAction, PortError};
use usbpd_traits::{Driver, DriverRxError, DriverTxError};

use crate::{
    bus::{Bus, SharedIo},
    log::log,
};

const ADDRESS: u8 = 0x22;
const SWITCHES0: u8 = 0x02;
const SWITCHES1: u8 = 0x03;
const MEASURE: u8 = 0x04;
const CONTROL0: u8 = 0x06;
const CONTROL1: u8 = 0x07;
const CONTROL2: u8 = 0x08;
const CONTROL3: u8 = 0x09;
const MASK: u8 = 0x0a;
const POWER: u8 = 0x0b;
const RESET: u8 = 0x0c;
const MASKA: u8 = 0x0e;
const MASKB: u8 = 0x0f;
const STATUS0A: u8 = 0x3c;
const STATUS0: u8 = 0x40;
const ACTIVITY: u8 = 1 << 6;
const RX_EMPTY: u8 = 1 << 5;
const FIFO: u8 = 0x43;

const TX_FLUSH: u8 = 0x40;
/// SWITCHES0 pull-ups on both CC pins.
const BOTH_RP: u8 = 0xc0;
/// Automatic retry with revision 2.0's nRetryCount = 3.
const RETRIES: u8 = 0x07;
const SEND_HARD_RESET: u8 = 0x40;
/// Source and DFP header roles, no pull-ups, measurement or GoodCRC.
const IDLE_ROLES: u8 = 0xb0;
/// Source, DFP, revision 2.0 GoodCRC headers, automatic GoodCRC.
const PD_ROLES: u8 = 0xb4;
/// Flush RX and enable SOP, SOP′ Debug and SOP″ Debug.
const RECEIVE: u8 = 0x64;
/// Also enable SOP′.
const RECEIVE_CABLE: u8 = RECEIVE | 0x01;
/// SOP′ role bits clear, revision 2.0 GoodCRC headers, automatic GoodCRC.
const CABLE_ROLES: u8 = 0x24;
/// Data message types.
const SOURCE_CAPABILITIES: u8 = 1;
const REQUEST: u16 = 2;
/// Control message type.
const PS_RDY: u8 = 6;
const SOP: [u8; 4] = [0x12, 0x12, 0x12, 0x13];
/// Sync-1, Sync-1, Sync-3, Sync-3.
const SOP_PRIME: [u8; 4] = [0x12, 0x12, 0x1b, 0x1b];
/// Sync-1, RST-2, Sync-3, Sync-2 (USB PD table 5.3).
const SOP_DEBUG_PP: [u8; 4] = [0x12, 0x16, 0x1b, 0x13];
/// JAM_CRC, EOP, TXOFF, TXON. Nothing transmits until TXON arrives.
const TRAILER: [u8; 4] = [0xff, 0x14, 0xfe, 0xa1];

/// A Type-C current. The comparator codes are 42 mV steps from 42 mV.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Rp {
    name: &'static str,
    /// HOST_CUR in CONTROL0.
    control: u8,
    /// Between the Ra and Rd ranges.
    ra: u8,
    /// Between the Rd range and an open line.
    open: u8,
}

impl Rp {
    const DEFAULT: Self = Self {
        name: "default",
        control: 0x04,
        ra: 4,      // 0.21 V
        open: 0x26, // 1.64 V
    };
    const MEDIUM: Self = Self {
        name: "1.5A",
        control: 0x08,
        ra: 9,      // 0.42 V
        open: 0x26, // 1.64 V
    };
    const HIGH: Self = Self {
        name: "3A",
        control: 0x0c,
        ra: 18,     // 0.80 V
        open: 0x3d, // 2.60 V
    };
}

/// Who a frame's SOP addresses.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Sop {
    Port,
    Cable,
    Debug,
}

impl Sop {
    /// From the token the controller queues ahead of a received frame.
    fn received(token: u8) -> Self {
        match token >> 5 {
            0b110 => Self::Cable,
            0b100 | 0b011 => Self::Debug,
            _ => Self::Port,
        }
    }

    fn sent(sop: [u8; 4]) -> Self {
        match sop {
            SOP => Self::Port,
            SOP_PRIME => Self::Cable,
            _ => Self::Debug,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Port => "",
            Self::Cable => " SOP'",
            Self::Debug => " SOP Debug",
        }
    }
}

type Packet = Vec<u8, 30>;
pub type Objects = Vec<u32, 7>;
/// tVDMSenderResponse, with margin for the service pass.
const DEBUG_REPLY: Duration = Duration::from_millis(60);
/// tVCONNStable. A cable marker can take this long to start.
const MARKER_START: Duration = Duration::from_millis(50);
/// Second attempt for a marker that started late.
const MARKER_RETRY: Duration = Duration::from_millis(25);
/// PD 2.0 Table 6-32. No explicit contract yet (24-30 ms).
const CABLE_REPLY: Duration = Duration::from_millis(30);
/// Poll before tVBUSOFF expires even if INT_N fails to signal a detach.
const HEALTH: Duration = Duration::from_millis(250);
/// Give the comparator time to settle on its new input.
const FIRST_READ: Duration = Duration::from_millis(5);
/// Rate-limit service when INT_N stays low so one controller cannot monopolize I²C.
const REASSERTED: Duration = Duration::from_millis(2);

pub async fn write(bus: &mut Bus, register: u8, value: u8) -> Result<(), PortError> {
    bus.write(ADDRESS, &[register, value]).await
}

/// Stop PD and remove both Rp and VCONN, including after cancelled cable discovery.
pub async fn release(bus: &mut Bus) -> Result<(), PortError> {
    stop(bus, 0).await
}

/// Return to default source current without interrupting Rp during VBUS discharge.
pub async fn detach(bus: &mut Bus) -> Result<(), PortError> {
    stop(bus, BOTH_RP).await
}

async fn stop(bus: &mut Bus, switches: u8) -> Result<(), PortError> {
    write(bus, CONTROL0, TX_FLUSH | Rp::DEFAULT.control).await?;
    write(bus, CONTROL2, 0).await?;
    write(bus, SWITCHES1, IDLE_ROLES).await?;
    write(bus, SWITCHES0, switches).await
}

pub struct Phy<'a> {
    io: &'a SharedIo,
    channel: usize,
    toggling: Cell<bool>,
    toggle: Cell<Option<Orientation>>,
    cc_open_since: Cell<Option<Instant>>,
    rp: Cell<Rp>,
    hard_reset: Cell<bool>,
    hard_sent: Cell<bool>,
    sent: Cell<Option<Tx>>,
    /// A cancelled sender leaves this set. Flush its frame before starting another.
    in_flight: Cell<bool>,
    inbox: RefCell<Deque<Packet, 4>>,
    failure: Cell<Option<PortError>>,
    retries: Cell<u16>,
    resets_sent: Cell<u16>,
    resets_received: Cell<u16>,
    debug_id: Cell<u8>,
    replies: RefCell<apple::Replies>,
    debug_sent: Cell<bool>,
    debug_reply: Cell<Option<Objects>>,
    cable: Cell<Option<CableMarker>>,
    rx_pending: Cell<bool>,
    read_due: Cell<Instant>,
    reasserted_due: Cell<Instant>,
    line: Signal<NoopRawMutex, ()>,
    received: Signal<NoopRawMutex, ()>,
    completed: Signal<NoopRawMutex, ()>,
    answered: Signal<NoopRawMutex, ()>,
    identified: Signal<NoopRawMutex, ()>,
    transmitter: Mutex<NoopRawMutex, ()>,
}

impl<'a> Phy<'a> {
    pub fn new(io: &'a SharedIo, channel: usize) -> Self {
        Self {
            io,
            channel,
            toggling: Cell::new(false),
            toggle: Cell::new(None),
            cc_open_since: Cell::new(None),
            rp: Cell::new(Rp::DEFAULT),
            hard_reset: Cell::new(false),
            hard_sent: Cell::new(false),
            sent: Cell::new(None),
            in_flight: Cell::new(false),
            inbox: RefCell::new(Deque::new()),
            failure: Cell::new(None),
            retries: Cell::new(0),
            resets_sent: Cell::new(0),
            resets_received: Cell::new(0),
            debug_id: Cell::new(0),
            replies: RefCell::new(apple::Replies::default()),
            debug_sent: Cell::new(false),
            debug_reply: Cell::new(None),
            cable: Cell::new(None),
            rx_pending: Cell::new(false),
            read_due: Cell::new(Instant::MIN),
            reasserted_due: Cell::new(Instant::MIN),
            line: Signal::new(),
            received: Signal::new(),
            completed: Signal::new(),
            answered: Signal::new(),
            identified: Signal::new(),
            transmitter: Mutex::new(()),
        }
    }

    /// Interrupts report edges. Read the initial line level after each configuration.
    fn set_up(&self) {
        self.read_due.set(Instant::now() + FIRST_READ);
    }

    fn forget(&self) {
        self.toggling.set(false);
        self.toggle.set(None);
        self.cc_open_since.set(None);
        self.rp.set(Rp::DEFAULT);
        self.hard_reset.set(false);
        self.hard_sent.set(false);
        self.sent.set(None);
        self.in_flight.set(false);
        self.rx_pending.set(false);
        self.inbox.borrow_mut().clear();
        *self.replies.borrow_mut() = apple::Replies::default();
        self.debug_reply.set(None);
        self.cable.set(None);
        self.failure.set(None);
    }

    pub async fn init(&self) -> Result<u8, PortError> {
        self.forget();
        let mut io = self.io.lock().await;
        let bus = io.port(self.channel).await?;
        let id = bus.register(ADDRESS, 0x01).await?;
        write(bus, RESET, 0x01).await?;
        Timer::after_millis(1).await;
        for (register, value) in [
            (POWER, 0x0f),
            (CONTROL0, Rp::DEFAULT.control),
            (CONTROL3, RETRIES),
            // Comparator change and collision.
            (MASK, 0xdd),
            // Toggle done, retries failed, hard reset sent or received, sent.
            (MASKA, 0xa2),
            // GoodCRC sent.
            (MASKB, 0x00),
            (SWITCHES0, 0),
            (SWITCHES1, IDLE_ROLES),
        ] {
            write(bus, register, value).await?;
        }
        Ok(id)
    }

    pub async fn toggle(&self) -> Result<(), PortError> {
        self.forget();
        let mut io = self.io.lock().await;
        let bus = io.port(self.channel).await?;
        release(bus).await?;
        write(bus, CONTROL2, 0x27).await?;
        self.toggling.set(true);
        self.set_up();
        Ok(())
    }

    pub fn toggled(&self) -> Option<Orientation> {
        self.toggle.take()
    }

    pub async fn attach(&self, orientation: Orientation) -> Result<(), PortError> {
        let line = match orientation {
            Orientation::Cc1 => 1,
            Orientation::Cc2 => 2,
        };
        self.forget();
        let mut io = self.io.lock().await;
        let bus = io.port(self.channel).await?;
        write(bus, CONTROL2, 0).await?;
        write(bus, RESET, 0x02).await?;
        write(bus, SWITCHES0, BOTH_RP | (line << 2)).await?;
        write(bus, MEASURE, Rp::DEFAULT.open).await?;
        write(bus, CONTROL0, TX_FLUSH | Rp::DEFAULT.control).await?;
        write(bus, CONTROL1, RECEIVE).await?;
        write(bus, SWITCHES1, IDLE_ROLES).await?;
        self.set_up();
        Ok(())
    }

    /// Rd, as opposed to Ra or an open line.
    pub async fn is_rd(&self) -> Result<bool, PortError> {
        let rp = self.rp.get();
        let mut io = self.io.lock().await;
        let bus = io.port(self.channel).await?;
        write(bus, MEASURE, rp.ra).await?;
        Timer::after_micros(300).await;
        let above_ra = bus.register(ADDRESS, STATUS0).await? & 0x20 != 0;
        write(bus, MEASURE, rp.open).await?;
        Timer::after_micros(300).await;
        let below_open = bus.register(ADDRESS, STATUS0).await? & 0x20 == 0;
        Ok(above_ra && below_open)
    }

    /// Ask the cable for its current rating before PD starts on an attachment. A marker
    /// loads the unused CC line with Ra and runs from VCONN, which stays on only for this
    /// exchange. The caller keeps [`Self::run`] going.
    pub async fn identify_cable(&self, orientation: Orientation) -> Result<CableMarker, PortError> {
        let (line, other) = match orientation {
            Orientation::Cc1 => (1, 2),
            Orientation::Cc2 => (2, 1),
        };
        let rp = self.rp.get();
        let holding = BOTH_RP | (line << 2);
        {
            let mut io = self.io.lock().await;
            let bus = io.port(self.channel).await?;
            write(bus, SWITCHES0, BOTH_RP | (other << 2)).await?;
            write(bus, MEASURE, rp.ra).await?;
            Timer::after_micros(300).await;
            let ra = bus.register(ADDRESS, STATUS0).await? & 0x20 == 0;
            write(bus, SWITCHES0, holding).await?;
            write(bus, MEASURE, rp.open).await?;
            Timer::after_micros(300).await;
            if !ra {
                write(bus, SWITCHES1, PD_ROLES | line).await?;
                return Ok(CableMarker::Absent);
            }
            // VCONN replaces the pull-up on the marker's line.
            let powering = (0x40 << (line - 1)) | (0x10 << (other - 1)) | (line << 2);
            write(bus, SWITCHES0, powering).await?;
            write(bus, SWITCHES1, CABLE_ROLES | line).await?;
            write(bus, CONTROL1, RECEIVE_CABLE).await?;
        }
        self.cable.set(None);
        self.identified.reset();
        let _ = with_timeout(MARKER_START, self.reset_pending()).await;
        let mut sent = self
            .send(SOP_PRIME, &cable::discover_identity(0), false)
            .await?;
        if sent == Tx::Unanswered && !self.hard_reset.get() {
            // The controller has exhausted its automatic retries. This is a
            // new Discover Identity message on SOP', so advance MessageID.
            let _ = with_timeout(MARKER_RETRY, self.reset_pending()).await;
            sent = self
                .send(SOP_PRIME, &cable::discover_identity(1), false)
                .await?;
        }
        if sent == Tx::Sent && !self.hard_reset.get() {
            let _ = with_timeout(CABLE_REPLY, self.identified.wait()).await;
        }
        let mut io = self.io.lock().await;
        let bus = io.port(self.channel).await?;
        // Rev A powers VCONN for discovery only. Continued VCONN needs
        // a qualified shared rail and overload path. Mark dependent
        // cables unsupported and never take a higher rating from them.
        let marker = self.cable.take().unwrap_or(CableMarker::Silent);
        if let CableMarker::Identity(id) = marker
            && let Some(rating) = cable::Rating::read(id)
            && !rating.supported
        {
            log!(Warning, port self.channel, "unsupported cable termination, VCONN will turn off");
        }
        write(bus, SWITCHES0, holding).await?;
        write(bus, SWITCHES1, PD_ROLES | line).await?;
        write(bus, CONTROL1, RECEIVE).await?;
        Ok(marker)
    }

    /// Reset PD but keep Rp, as a Hard Reset has to.
    pub async fn pd_reset(&self) -> Result<(), PortError> {
        let mut io = self.io.lock().await;
        let bus = io.port(self.channel).await?;
        write(bus, RESET, 0x02).await?;
        write(bus, CONTROL0, TX_FLUSH | self.rp.get().control).await?;
        write(bus, CONTROL1, RECEIVE).await?;
        drop(io);
        // A second reset is a new event. Only the PD driver consumes the latch.
        self.in_flight.set(false);
        self.hard_sent.set(false);
        self.sent.set(None);
        self.rx_pending.set(false);
        self.inbox.borrow_mut().clear();
        Ok(())
    }

    async fn reset_pending(&self) {
        while !self.hard_reset.get() {
            self.received.wait().await;
        }
    }

    pub fn cc_open(&self) -> bool {
        self.cc_open_since.get().is_some()
    }

    pub fn cc_open_since(&self) -> Option<Instant> {
        self.cc_open_since.get()
    }

    pub fn retries(&self) -> u16 {
        self.retries.get()
    }

    pub fn hard_resets(&self) -> (u16, u16) {
        (self.resets_sent.get(), self.resets_received.get())
    }

    pub fn failure(&self) -> Option<PortError> {
        self.failure.take()
    }

    /// Local transport faults end the attachment via the supervisor. They
    /// say nothing about whether the partner acknowledged a packet.
    async fn stop_pd(&self, error: PortError) -> Result<(), DriverTxError> {
        self.fail(error);
        core::future::pending().await
    }

    fn fail(&self, error: PortError) {
        if self.failure.get().is_none() {
            self.failure.set(Some(error));
        }
        self.line.signal(());
    }

    /// Resolves when the CC line, a counter or a failure has changed.
    pub async fn changed(&self) {
        self.line.wait().await;
    }

    pub async fn service(&self) -> Result<(), PortError> {
        let mut frames = Vec::<(Sop, Packet), 4>::new();
        let mut hard_reset = false;
        let mut cc = None;
        let result = self.read(&mut frames, &mut hard_reset, &mut cc).await;
        // Format entries once the bus is free, including what a failed read had already
        // taken from the controller.
        for (sop, packet) in &frames {
            self.log_message("RX", *sop, packet, "");
        }
        if hard_reset {
            log!(Warning, port self.channel, "RX Hard Reset");
        }
        // The comparator means nothing while Rp alternates between the lines.
        if let Some(open) = cc
            && !self.toggling.get()
        {
            let text = if open { "open" } else { "not open" };
            log!(Info, port self.channel, "CC comparator {text}");
        }
        result
    }

    async fn read(
        &self,
        frames: &mut Vec<(Sop, Packet), 4>,
        hard_reset: &mut bool,
        cc: &mut Option<bool>,
    ) -> Result<(), PortError> {
        let mut io = self.io.read().await;
        let bus = io.port(self.channel).await?;
        let mut status = [0; 7];
        bus.read(ADDRESS, STATUS0A, &mut status).await?;
        let [_, status1a, a, b, status0, status1, interrupt] = status;
        let mut rx = [status0, status1];
        let (mut line, mut received, mut completed) = (false, false, false);
        // The toggle state retains the detected CC pin after its interrupt is cleared.
        if self.toggling.get() {
            match (status1a >> 3) & 7 {
                1 => self.toggle.set(Some(Orientation::Cc1)),
                2 => self.toggle.set(Some(Orientation::Cc2)),
                _ => {}
            }
        }
        // INTERRUPTA clears on read. Publish a reset before another bus
        // transaction can fail or yield, even when TXSENT is set too.
        *hard_reset = a & 0x01 != 0;
        if *hard_reset {
            self.hard_reset.set(true);
            self.inbox.borrow_mut().clear();
            self.rx_pending.set(false);
            self.resets_received
                .set(self.resets_received.get().saturating_add(1));
            self.received.signal(());
            self.completed.signal(());
            self.identified.signal(());
            line = true;
        }
        // A comparator change during the burst can make the STATUS0 byte stale.
        let comparator = if interrupt & 0x20 != 0 {
            bus.register(ADDRESS, STATUS0).await?
        } else {
            status0
        };
        if a & 0x08 != 0 {
            self.hard_sent.set(true);
            completed = true;
        }
        let sent = if *hard_reset {
            None
        } else if a & 0x04 != 0 {
            Some(Tx::Sent)
        } else if a & 0x10 != 0 {
            Some(Tx::Unanswered)
        } else if interrupt & 0x02 != 0 {
            Some(Tx::Collision)
        } else {
            None
        };
        if sent.is_some() {
            self.sent.set(sent);
            completed = true;
        }
        let open = comparator & 0x20 != 0;
        if self.cc_open() != open {
            // Timestamp the edge before draining the FIFO or waking the port.
            self.cc_open_since.set(open.then(Instant::now));
            *cc = Some(open);
            line = true;
        }
        // TXSENT queues the partner's GoodCRC. GCRCSENT queues the packet we acknowledged.
        // RX_EMPTY can clear after just the SOP token. Read ACTIVITY and RX_EMPTY together
        // before taking each frame, including frames behind the one that raised the IRQ.
        if !*hard_reset && (a & 0x04 != 0 || b & 0x01 != 0 || self.rx_pending.get()) {
            while rx[1] & RX_EMPTY == 0 && rx[0] & ACTIVITY == 0 {
                let mut head = [0; 3];
                bus.read(ADDRESS, FIFO, &mut head).await?;
                let header = u16::from_le_bytes([head[1], head[2]]);
                let body = usize::from((header >> 12) & 7) * 4;
                let mut rest = [0; 32];
                bus.read(ADDRESS, FIFO, &mut rest[..body + 4]).await?;
                // The partner's GoodCRC for our own message is queued too.
                let good_crc = header & 0xf01f == 1;
                let vendor = header & 0x801f == 15 && body != 0;
                // Apple debug replies arrive over SOP′ Debug or SOP″ Debug.
                let sop = Sop::received(head[0]);
                let debug = sop == Sop::Debug;
                let id = ((header >> 9) & 7) as u8;
                let mut packet = Packet::new();
                let _ = packet.extend_from_slice(&head[1..]);
                let _ = packet.extend_from_slice(&rest[..body]);
                if debug && good_crc {
                    self.replies.borrow_mut().good_crc(id);
                }
                if debug && vendor {
                    let (words, _) = rest[..body].as_chunks::<4>();
                    let objects: Objects = words.iter().copied().map(u32::from_le_bytes).collect();
                    let mut replies = self.replies.borrow_mut();
                    let previous = replies.reported_mapping;
                    if replies.vendor(head[0] >> 5 == 0b011, id, &objects) {
                        self.debug_reply.set(Some(objects));
                        self.answered.signal(());
                    }
                    line |= replies.reported_mapping != previous;
                }
                // Only a reply that arrived intact can raise the cable's limit.
                let crc = rest[body..]
                    .first_chunk()
                    .map(|crc| u32::from_le_bytes(*crc));
                if sop == Sop::Cable && vendor && crc == Some(cable::crc32(&packet)) {
                    let (words, _) = rest[..body].as_chunks::<4>();
                    let objects: Objects = words.iter().copied().map(u32::from_le_bytes).collect();
                    let identity = cable::identity(header, &objects);
                    self.cable.set(Some(
                        identity.map_or(CableMarker::Unidentified, CableMarker::Identity),
                    ));
                    self.identified.signal(());
                }
                if !good_crc && let Err((sop, packet)) = frames.push((sop, packet.clone())) {
                    self.log_message("RX", sop, &packet, "");
                }
                if head[0] & 0xe0 == 0xe0 && !good_crc {
                    if header & 0x1f == REQUEST && body != 0 {
                        self.io.expect_reply(self.channel);
                    }
                    let mut inbox = self.inbox.borrow_mut();
                    if inbox.is_full() {
                        inbox.pop_front();
                    }
                    let _ = inbox.push_back(packet);
                    received = true;
                }
                bus.read(ADDRESS, STATUS0, &mut rx).await?;
            }
            self.rx_pending.set(rx[1] & RX_EMPTY == 0);
        }
        drop(io);
        let interval = if self.rx_pending.get() {
            REASSERTED
        } else {
            HEALTH
        };
        self.read_due.set(Instant::now() + interval);
        self.reasserted_due.set(Instant::now() + REASSERTED);
        if line {
            self.line.signal(());
        }
        if received {
            self.received.signal(());
        }
        if completed {
            self.completed.signal(());
        }
        Ok(())
    }

    fn log_message(&self, direction: &str, sop: Sop, message: &[u8], result: &str) {
        if let [low, high, body @ ..] = message {
            let header = u16::from_le_bytes([*low, *high]);
            let debug = sop == Sop::Debug;
            let before = if result.is_empty() { "" } else { ", " };
            log!(
                Info,
                port self.channel,
                "{direction}{} {}{before}{result}",
                sop.label(),
                Message { debug, header, body }
            );
        }
    }

    /// Finish each service pass before returning to the caller. Reading the interrupt
    /// registers clears them.
    pub async fn wait(
        &self,
        int: &mut Input<'static, Async>,
        other: impl Future<Output = ()>,
    ) -> Result<(), PortError> {
        let due = Timer::at(self.read_due.get());
        let raised = async {
            if int.is_low() {
                Timer::at(self.reasserted_due.get()).await;
            }
            int.wait_for_low().await;
        };
        match select3(raised, due, other).await {
            Either3::Third(()) => Ok(()),
            _ => self.service().await,
        }
    }

    pub async fn run(&self, int: &mut Input<'static, Async>) -> PortError {
        loop {
            if let Err(error) = self.wait(int, core::future::pending()).await {
                return error;
            }
        }
    }

    async fn send(&self, sop: [u8; 4], message: &[u8], repeating: bool) -> Result<Tx, PortError> {
        let _transmitter = self.transmitter.lock().await;
        // A cancelled sender may leave a partial or retrying frame. Flush it before
        // accepting completion for this message.
        if self.in_flight.get() {
            self.flush().await?;
        }
        let mut frame = Vec::<u8, 40>::new();
        let _ = frame.push(FIFO);
        let _ = frame.extend_from_slice(&sop);
        let _ = frame.push(0x80 | message.len() as u8);
        let _ = frame.extend_from_slice(message);
        frame
            .extend_from_slice(&TRAILER)
            .map_err(|_| PortError::Protocol)?;
        for attempt in 1..=3 {
            let written = {
                let mut io = self.io.reply(self.channel).await;
                let bus = io.port(self.channel).await?;
                if self.hard_reset.get() {
                    return Ok(Tx::NotSent);
                }
                // Another port can occupy the bus while the partner starts
                // an exchange. Let the protocol layer inspect that SOP first.
                if sop == SOP && !self.inbox.borrow().is_empty() {
                    return Ok(Tx::Collision);
                }
                self.sent.set(None);
                self.in_flight.set(true);
                bus.write(ADDRESS, &frame).await
            };
            let (result, text) = match written {
                Ok(()) => {
                    let completion = async {
                        while !self.hard_reset.get() && self.sent.get().is_none() {
                            self.completed.wait().await;
                        }
                    };
                    if with_timeout(Duration::from_millis(20), completion)
                        .await
                        .is_err()
                        && sop == SOP
                    {
                        // The shared bus can delay interrupt service past the watchdog.
                        // Read the latched outcome once. Only I_RETRYFAIL proves exhaustion.
                        log!(Warning, port self.channel, "checking delayed TX result");
                        self.service().await?;
                    }
                    if self.hard_reset.get() {
                        return Ok(Tx::NotSent);
                    }
                    match self.sent.take() {
                        Some(sent) => (sent, sent.text()),
                        None if sop == SOP => return Err(PortError::PdTimeout),
                        None => (Tx::Unanswered, "no result within 20ms"),
                    }
                }
                Err(PortError::I2c {
                    failure: failure @ (I2cFailure::NoAcknowledge | I2cFailure::OtherAbort(_)),
                    ..
                }) => {
                    // A busy PHY rejects FIFO writes before TXON. Retry the entire frame.
                    log!(
                        Info,
                        port self.channel,
                        "FUSB302B FIFO write {attempt} of 3 failed: {failure}"
                    );
                    self.retries.set(self.retries.get().saturating_add(1));
                    self.line.signal(());
                    self.flush().await?;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if !repeating || result != Tx::Unanswered {
                self.log_message("TX", Sop::sent(sop), message, text);
            }
            if result == Tx::Sent {
                self.in_flight.set(false);
            } else {
                self.flush().await?;
            }
            return Ok(result);
        }
        Ok(Tx::NotSent)
    }

    async fn flush(&self) -> Result<(), PortError> {
        let mut io = self.io.lock().await;
        let bus = io.port(self.channel).await?;
        write(bus, CONTROL0, TX_FLUSH | self.rp.get().control).await?;
        drop(io);
        Timer::after_millis(1).await;
        self.in_flight.set(false);
        Ok(())
    }

    /// Show the Type-C current for this 5 V allowance.
    pub async fn set_current(&self, milliamps: u16) -> Result<(), PortError> {
        let rp = match milliamps {
            3000.. => Rp::HIGH,
            1500.. => Rp::MEDIUM,
            _ => Rp::DEFAULT,
        };
        let old = self.rp.get();
        if old == rp {
            return Ok(());
        }
        let mut io = self.io.lock().await;
        let bus = io.port(self.channel).await?;
        // Rd has to stay below the open threshold on both sides of the change.
        write(bus, MEASURE, old.open.max(rp.open)).await?;
        write(bus, CONTROL0, rp.control).await?;
        write(bus, MEASURE, rp.open).await?;
        self.rp.set(rp);
        drop(io);
        log!(Info, port self.channel, "Rp set to {}", rp.name);
        Ok(())
    }

    pub async fn send_debug(&self, objects: &[u32]) -> Result<Tx, PortError> {
        let id = self.debug_id.get();
        self.debug_id.set((id + 1) & 7);
        self.send(SOP_DEBUG_PP, &apple::message(id, objects), false)
            .await
    }

    pub fn reported_mapping(&self) -> Option<bool> {
        self.replies.borrow().reported_mapping
    }

    pub fn interrupted_action(&self, action: PortAction) -> CommandResult {
        let sent = if self.debug_sent.get() || self.replies.borrow().acknowledged() {
            Tx::Sent
        } else {
            Tx::Unanswered
        };
        sent.result(action, self.debug_reply.take().as_deref())
    }

    pub async fn ask_debug(
        &self,
        objects: &[u32],
        kind: apple::Reply,
        wait: bool,
    ) -> Result<(Tx, Option<Objects>), PortError> {
        self.debug_reply.set(None);
        self.debug_sent.set(false);
        self.answered.reset();
        self.replies.borrow_mut().begin(kind, self.debug_id.get());
        let mut sent = self.send_debug(objects).await?;
        self.debug_sent.set(sent == Tx::Sent);
        let reply = if wait && matches!(sent, Tx::Sent | Tx::Unanswered) {
            let _ = with_timeout(DEBUG_REPLY, self.answered.wait()).await;
            self.debug_reply.take()
        } else {
            None
        };
        let mut replies = self.replies.borrow_mut();
        if replies.acknowledged() {
            sent = Tx::Sent;
        }
        replies.close(matches!(sent, Tx::Collision | Tx::NotSent));
        Ok((sent, reply))
    }
}

pub struct PdPhy<'a, 'p> {
    pub phy: &'a Phy<'p>,
    pub offering: &'a Cell<Option<Offers>>,
    pub offers: &'a Cell<Offers>,
    pub sent_mw: &'a Cell<Option<u32>>,
    /// The last message was an offer that got no GoodCRC. Repeats of it aren't logged.
    pub repeating: bool,
    pub blocked: u8,
}

impl Driver for PdPhy<'_, '_> {
    const HAS_AUTO_GOOD_CRC: bool = true;
    const HAS_AUTO_RETRY: bool = true;

    // The engine starts once the port has VBUS at vSafe5V.
    async fn wait_for_vbus(&mut self) {}

    async fn wait_for_hard_reset(&mut self) {
        self.phy.reset_pending().await;
        self.phy.hard_reset.set(false);
    }

    async fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, DriverRxError> {
        loop {
            if self.phy.hard_reset.take() {
                return Err(DriverRxError::HardReset);
            }
            if let Some(packet) = self.phy.inbox.borrow_mut().pop_front() {
                self.blocked = 0;
                buffer[..packet.len()].copy_from_slice(&packet);
                return Ok(packet.len());
            }
            self.phy.received.wait().await;
        }
    }

    async fn transmit(&mut self, data: &[u8]) -> Result<(), DriverTxError> {
        if self.phy.hard_reset.take() {
            return Err(DriverTxError::HardReset);
        }
        let control = data[1] & 0xf0 == 0;
        let ps_rdy = control && data[0] & 0x1f == PS_RDY;
        let offer = !control && data[0] & 0x1f == SOURCE_CAPABILITIES;
        let repeating = offer && self.repeating;
        let proposed = self.offering.get().filter(|_| offer);
        let sent = self.phy.send(SOP, data, repeating).await;
        if self.phy.hard_reset.take() {
            return Err(DriverTxError::HardReset);
        }
        let sent = match sent {
            Ok(result) => result,
            Err(error) => return self.phy.stop_pd(error).await,
        };
        if let Some(proposed) = proposed {
            if matches!(sent, Tx::Sent | Tx::Unanswered) {
                self.offers.set(proposed);
            }
            self.sent_mw
                .set(sent.offer_reservation(self.sent_mw.get(), proposed.cost_mw()));
            self.phy.line.signal(());
        }
        if matches!(sent, Tx::Collision | Tx::NotSent) {
            // The engine retries unsent messages with the same ID. Bound
            // repeated local failures separately from missing GoodCRC.
            self.blocked += 1;
            if self.blocked == 3 {
                return self.phy.stop_pd(PortError::PdTimeout).await;
            }
            return Err(DriverTxError::NotSent);
        }
        self.blocked = 0;
        self.repeating = offer && sent == Tx::Unanswered;
        if self.repeating {
            self.offering.set(None);
            self.phy.line.signal(());
        }
        if sent == Tx::Unanswered {
            return Err(DriverTxError::Discarded);
        }
        // USB Type-C §4.6.2.4 permits 3 A Rp after the first acknowledged PS_RDY.
        if ps_rdy && let Err(error) = self.phy.set_current(3000).await {
            return self.phy.stop_pd(error).await;
        }
        if self.phy.hard_reset.take() {
            return Err(DriverTxError::HardReset);
        }
        Ok(())
    }

    async fn transmit_hard_reset(&mut self) -> Result<(), DriverTxError> {
        let _transmitter = self.phy.transmitter.lock().await;
        self.phy.hard_sent.set(false);
        let written = async {
            let mut io = self.phy.io.lock().await;
            let bus = io.port(self.phy.channel).await?;
            if self.phy.hard_reset.get() {
                return Ok(());
            }
            write(bus, CONTROL3, RETRIES | SEND_HARD_RESET).await
        }
        .await;
        if self.phy.hard_reset.take() {
            return Err(DriverTxError::HardReset);
        }
        if let Err(error) = written {
            return self.phy.stop_pd(error).await;
        }
        let sent = async {
            while !self.phy.hard_reset.get() && !self.phy.hard_sent.get() {
                self.phy.completed.wait().await;
            }
        };
        // tHardResetComplete bounds the wait for an idle line.
        let _ = with_timeout(Duration::from_millis(5), sent).await;
        if self.phy.hard_sent.take() {
            self.phy
                .resets_sent
                .set(self.phy.resets_sent.get().saturating_add(1));
            self.phy.line.signal(());
            log!(Warning, port self.phy.channel, "TX Hard Reset sent");
        } else {
            log!(Warning, port self.phy.channel, "TX Hard Reset not confirmed");
        }
        if self.phy.hard_reset.take() {
            return Err(DriverTxError::HardReset);
        }
        Ok(())
    }
}
