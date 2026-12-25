//! Runs the [short-circuit watch](iasis_firmware::short) from a 1 kHz interrupt, so a
//! shorted port's switch opens on time whatever the main loop is doing.

use core::cell::RefCell;

use cortex_m::peripheral::{SYST, syst::SystClkSource};
use cortex_m_rt::exception;
use embassy_rp::{clocks::clk_sys_freq, pac};
use embassy_sync::blocking_mutex::CriticalSectionMutex;
use embassy_time::Instant;
use iasis_firmware::{
    power,
    short::{Trip, Watch},
};
use iasis_protocol::{PORT_COUNT, Supply};

use crate::board;

/// The ADC inputs of ports 1–5 and the HV bus, as `main` reads them.
const PORTS: [u8; PORT_COUNT] = [0, 1, 2, 3, 5];
const BUS: u8 = 4;

#[derive(Clone, Copy)]
struct Port {
    watch: Watch,
    /// The switch is about to close, so its output gets the starting allowance.
    closing: bool,
    /// The interrupt opened the switch. The port's task clears this once it has released.
    tripped: bool,
    report: Option<Report>,
}

/// A switch the interrupt opened, for the log.
#[derive(Clone, Copy)]
pub struct Report {
    pub trip: Trip,
    pub at_us: u64,
    pub mv: Option<u16>,
}

struct State {
    ports: [Port; PORT_COUNT],
    ran_us: u64,
    /// The longest the interrupt was held off with a port charging.
    held_us: u64,
}

static STATE: CriticalSectionMutex<RefCell<State>> =
    CriticalSectionMutex::new(RefCell::new(State {
        ports: [Port {
            watch: Watch::IDLE,
            closing: false,
            tripped: false,
            report: None,
        }; PORT_COUNT],
        ran_us: 0,
        held_us: 0,
    }));

/// Start the interrupt. The ADC has to be running.
pub fn start(mut timer: SYST) {
    timer.set_clock_source(SystClkSource::Core);
    timer.set_reload(clk_sys_freq() / 1000 - 1);
    timer.clear_current();
    timer.enable_interrupt();
    timer.enable_counter();
}

/// Run a conversion of the main loop's without the interrupt taking the ADC halfway.
pub fn quiet<R>(convert: impl FnOnce() -> R) -> R {
    STATE.lock(|_| convert())
}

fn port<R>(index: usize, with: impl FnOnce(&mut Port) -> R) -> R {
    STATE.lock(|state| with(&mut state.borrow_mut().ports[index]))
}

/// Call just before closing a port's external switch.
pub fn closing(index: usize) {
    port(index, |port| port.closing = true);
}

pub fn tripped(index: usize) -> bool {
    port(index, |port| port.tripped)
}

/// Forget a trip once the port has released. Returns whether there was one.
pub fn clear(index: usize) -> bool {
    port(index, |port| core::mem::take(&mut port.tripped))
}

/// The output last read low outside its starting allowance.
pub fn suspect(index: usize) -> bool {
    port(index, |port| port.watch.suspect())
}

pub fn report(index: usize) -> Option<Report> {
    port(index, |port| port.report.take())
}

/// The longest the interrupt was held off with a port charging, since the last call.
pub fn held_us() -> u64 {
    STATE.lock(|state| core::mem::take(&mut state.borrow_mut().held_us))
}

fn convert(input: u8) -> Option<u16> {
    let adc = pac::ADC;
    adc.cs().modify(|w| {
        w.set_ainsel(input);
        w.set_start_once(true);
        w.set_err(true);
    });
    while !adc.cs().read().ready() {}
    (!adc.cs().read().err())
        .then(|| adc.result().read().result())
        .and_then(power::millivolts)
}

#[exception]
fn SysTick() {
    STATE.lock(|state| {
        let mut state = state.borrow_mut();
        let now = Instant::now().as_micros();
        let feeds = board::target_feeds();
        if feeds.contains(&Supply::External) {
            state.held_us = state.held_us.max(now - state.ran_us);
        }
        state.ran_us = now;
        // The converters can't hold their outputs once the input has gone, and an input that
        // returns restarts them.
        let input_low = convert(BUS).is_some_and(|mv| mv < iasis_pd::input::MIN_BUS_MV);
        for (index, port) in state.ports.iter_mut().enumerate() {
            if feeds[index] != Supply::External {
                port.watch = Watch::IDLE;
                continue;
            }
            if core::mem::take(&mut port.closing) || input_low {
                port.watch = Watch::closing(now);
            }
            if input_low {
                continue;
            }
            let mv = convert(PORTS[index]);
            if let Some(trip) = port.watch.take(now, mv) {
                board::open_external_switch(index);
                port.tripped = true;
                port.report = Some(Report {
                    trip,
                    at_us: now,
                    mv,
                });
            }
        }
    });
}
