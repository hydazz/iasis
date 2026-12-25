use core::sync::atomic::{AtomicBool, Ordering};

use embassy_rp::{otp, pac};
use embassy_time::{Duration, Instant};
use iasis_firmware::hardware::{self, Hardware};
use iasis_protocol::{Build, Supply};

const PASSWORD: u32 = 0x5afe_0000;
// A fault can happen before we know which GPIOs are safe to drive.
static CONTROLS_STARTED: AtomicBool = AtomicBool::new(false);
static HOST_ALLOWED: AtomicBool = AtomicBool::new(false);
/// The first scratch register says what the others hold. Each use overwrites the last.
const HANDOFF: u32 = 0x4941_5302;
const PANICKED: u32 = 0x4941_5311;
const FAULTED: u32 = 0x4941_5312;
/// GPIO pairs (external, host), in physical port order.
const TARGET_ENABLES: [usize; 10] = [3, 39, 38, 37, 34, 35, 29, 31, 26, 27];
const HOST_ENABLES: [u32; 2] = {
    let mut masks = [0; 2];
    let mut port = 0;
    while port < 5 {
        let pin = TARGET_ENABLES[port * 2 + 1];
        masks[pin / 32] |= 1 << (pin % 32);
        port += 1;
    }
    masks
};
const ORIENTATION: [usize; 5] = [6, 9, 12, 15, 18];
const SIDE_POWER: usize = 22;
const SHIFT_DISABLE: usize = 30;
const EXPANDER_RESET: usize = 32;
// Bit order in the bootloader handoff.
const RETAINED_PINS: [usize; 3] = [SIDE_POWER, SHIFT_DISABLE, EXPANDER_RESET];

unsafe extern "C" {
    // Defined by memory.x at the descriptor in the linker's build-ID note.
    static __iasis_build_id: [u8; 20];
}

pub fn build() -> Build {
    // SAFETY: the linker places the 20-byte ID in flash.
    Build(unsafe { __iasis_build_id })
}

fn build_word() -> u32 {
    let Build([a, b, c, d, ..]) = build();
    u32::from_be_bytes([a, b, c, d])
}

#[derive(Clone, Copy)]
pub enum Cause {
    /// The file and line, unless another build panicked.
    Panic(Option<(&'static str, u32)>),
    /// The stacked program counter and the fault status register.
    Fault { pc: u32, cfsr: u32 },
}

/// Why the previous run stopped itself. The scratch registers keep it through [`stop`]'s
/// reset. A watchdog timeout, the RESET button and power loss clear them.
#[derive(Clone, Copy)]
pub struct Stopped {
    pub cause: Cause,
    pub uptime_s: u32,
    /// The start of the build ID.
    pub build: u32,
}

impl Stopped {
    fn check(words: &[u32]) -> u32 {
        !words.iter().fold(0, |sum, word| sum ^ word)
    }

    fn save(kind: u32, detail: [u32; 2]) {
        let uptime_s = Instant::now().as_secs() as u32;
        let mut words = [kind, build_word(), uptime_s, detail[0], detail[1], 0];
        words[5] = Self::check(&words[..5]);
        for (index, word) in words.into_iter().enumerate().rev() {
            pac::POWMAN.scratch(index).write_value(word);
        }
    }

    fn take() -> Option<Self> {
        let words: [u32; 6] = core::array::from_fn(|index| pac::POWMAN.scratch(index).read());
        let [kind, build, uptime_s, a, b, check] = words;
        if check != Self::check(&words[..5]) {
            return None;
        }
        let cause = match kind {
            PANICKED if build == build_word() && a != 0 => {
                let (length, line) = (b >> 16, b & 0xffff);
                // SAFETY: this build saved the address of its own file name, which is in flash.
                let file = unsafe { core::slice::from_raw_parts(a as *const u8, length as usize) };
                Cause::Panic(Some((core::str::from_utf8(file).ok()?, line)))
            }
            PANICKED => Cause::Panic(None),
            FAULTED => Cause::Fault { pc: a, cfsr: b },
            _ => return None,
        };
        Some(Self {
            cause,
            uptime_s,
            build,
        })
    }
}

pub struct Handoff {
    pub retained: bool,
    pub levels: u32,
    pub reset_reason: u32,
    pub watchdog_reason: u8,
    pub shift: u16,
    pub stopped: Option<Stopped>,
}

impl Handoff {
    pub fn take() -> Self {
        let power = pac::POWMAN;
        let stopped = Stopped::take();
        let reason = power.chip_reset().read();
        let watchdog = pac::WATCHDOG.reason().read();
        let levels = power.scratch(1).read();
        let shift = power.scratch(3).read();
        let retained = power.scratch(0).read() == HANDOFF
            && power.scratch(2).read() == !levels
            && levels & !7 == 0
            && shift <= u32::from(u16::MAX)
            && power.scratch(4).read() == !shift
            // ROM reboot leaves POWMAN.CHIP_RESET stale. A chip reset clears
            // WATCHDOG.REASON and RUN also clears scratch.
            && watchdog.timer();
        power.scratch(0).write_value(0);
        Self {
            retained,
            levels: if retained { levels } else { 2 },
            reset_reason: reason.0,
            watchdog_reason: watchdog.0 as u8,
            shift: if retained { shift as u16 } else { 0 },
            stopped,
        }
    }
}

pub fn use_external_vcore() {
    // The shared external VCORE rail powers both the hub and RP2354B.
    pac::POWMAN.vreg_ctrl().modify(|w| {
        w.0 |= PASSWORD;
        w.set_unlock(true);
    });
    wait_for_vreg();
    pac::POWMAN.vreg().modify(|w| {
        w.0 |= PASSWORD;
        w.set_hiz(true);
    });
    wait_for_vreg();
    assert!(pac::POWMAN.vreg().read().hiz(), "VREG HIZ write failed");
}

pub fn identify() -> Option<Hardware> {
    let row = usize::from(iasis_protocol::HardwareId::OTP_ROW);
    let pair = [
        otp::read_ecc_word(row).ok()?,
        otp::read_ecc_word(row + 1).ok()?,
    ];
    hardware::identify(pair)
}

pub struct Controls {
    levels: u32,
    pub shift: u16,
}

impl Controls {
    pub fn new(handoff: &Handoff) -> Self {
        CONTROLS_STARTED.store(true, Ordering::Relaxed);
        for pin in TARGET_ENABLES {
            output(pin, false);
        }
        for (index, pin) in RETAINED_PINS.into_iter().enumerate() {
            output(pin, handoff.levels & (1 << index) != 0);
        }
        for pin in ORIENTATION {
            output(pin, false);
        }
        Self {
            levels: handoff.levels,
            shift: handoff.shift,
        }
    }

    pub fn cut_stages(&mut self) {
        for &pin in TARGET_ENABLES.iter().step_by(2) {
            pac::SIO
                .gpio_out(pin / 32)
                .value_clr()
                .write_value(1 << (pin % 32));
        }
    }

    pub fn external(&mut self, index: usize, enabled: bool) {
        output(TARGET_ENABLES[index * 2 + 1], false);
        output(TARGET_ENABLES[index * 2], enabled);
    }

    pub fn host(&mut self, index: usize, enabled: bool) {
        output(TARGET_ENABLES[index * 2], false);
        output(
            TARGET_ENABLES[index * 2 + 1],
            enabled && HOST_ALLOWED.load(Ordering::Relaxed),
        );
    }

    pub fn target(&mut self, index: usize, supply: Supply) {
        match supply {
            Supply::HostPresence => self.host(index, true),
            Supply::External => self.external(index, true),
            Supply::Off => self.external(index, false),
        }
    }

    pub fn orientation(&mut self, index: usize, cc1: bool) {
        // CC1 is on mux bank C (SEL=1), CC2 on bank B.
        output(ORIENTATION[index], cc1);
    }

    pub fn enable_shift(&mut self) {
        output(SHIFT_DISABLE, false);
        self.levels &= !2;
    }

    pub fn release_expander(&mut self) {
        output(EXPANDER_RESET, true);
        self.levels |= 4;
    }

    pub fn side_power_enabled(&self) -> bool {
        self.levels & 1 != 0
    }

    pub fn shift_outputs_enabled(&self) -> bool {
        self.levels & 2 == 0
    }

    pub fn enter_bootloader(&mut self) -> ! {
        for pin in TARGET_ENABLES {
            output(pin, false);
            isolate(pin);
        }
        // Keep CM5 power, host selection, hub reset and SuperSpeed orientation stable
        // through the ROM.
        for pin in RETAINED_PINS {
            isolate(pin);
        }
        pac::WATCHDOG.ctrl().modify(|w| w.set_enable(false));
        pac::POWMAN
            .wdsel()
            .write_value(pac::powman::regs::Wdsel(PASSWORD));
        pac::POWMAN.scratch(1).write_value(self.levels);
        pac::POWMAN.scratch(2).write_value(!self.levels);
        pac::POWMAN.scratch(3).write_value(self.shift.into());
        pac::POWMAN.scratch(4).write_value(!u32::from(self.shift));
        pac::POWMAN.scratch(0).write_value(HANDOFF);
        cortex_m::asm::dsb();
        bootloader()
    }
}

pub fn bootloader() -> ! {
    // Use PICOBOOT only. Suppress the ROM activity LED even if OTP assigns it a board
    // pin.
    if embassy_rp::rom_data::reboot(0x102, 10, 0x21, u32::MAX) != 0 {
        // Avoid recursing through the panic handler if the ROM rejects recovery.
        configure_failure_reset();
        pac::WATCHDOG.ctrl().write(|w| w.set_trigger(true));
    }
    loop {
        cortex_m::asm::wfi();
    }
}

fn wait_for_vreg() {
    let deadline = Instant::now() + Duration::from_millis(10);
    while pac::POWMAN.vreg().read().update_in_progress() {
        assert!(Instant::now() < deadline, "VREG update timed out");
    }
}

fn isolate(pin: usize) {
    pac::PADS_BANK0.gpio(pin).modify(|w| w.set_iso(true));
}

fn output(pin: usize, high: bool) {
    // Set the output level before releasing ISO. Embassy's GPIO constructor releases ISO
    // first.
    isolate(pin);
    let mask = 1 << (pin % 32);
    let out = pac::SIO.gpio_out(pin / 32);
    if high {
        out.value_set().write_value(mask);
    } else {
        out.value_clr().write_value(mask);
    }
    pac::SIO.gpio_oe(pin / 32).value_set().write_value(mask);
    pac::IO_BANK0.gpio(pin).ctrl().write(|w| w.set_funcsel(5));
    pac::PADS_BANK0.gpio(pin).write(|w| {
        w.set_iso(true);
        w.set_ie(true);
        w.set_schmitt(true);
    });
    pac::PADS_BANK0.gpio(pin).modify(|w| w.set_iso(false));
}

pub fn configure_failure_reset() {
    // A watchdog reset must cut power even after a failed handoff.
    pac::POWMAN
        .wdsel()
        .write_value(pac::powman::regs::Wdsel(PASSWORD | 1));
    pac::PSM
        .wdsel()
        .write_value(pac::psm::regs::Wdsel(u32::MAX));
}

/// Block port tasks from reasserting a request while an I²C operation is pending.
pub fn allow_host_requests(allowed: bool) -> bool {
    let previous = HOST_ALLOWED.swap(allowed, Ordering::Relaxed);
    if allowed || !previous {
        return previous;
    }
    for (bank, mask) in HOST_ENABLES.into_iter().enumerate() {
        pac::SIO.gpio_out(bank).value_clr().write_value(mask);
    }
    previous
}

/// Read the switch enables. The allocator can already have a path reserved
/// while the converter is starting, or the rail guard can have opened it.
pub fn target_feeds() -> [Supply; 5] {
    let banks = [0, 1].map(|bank| pac::SIO.gpio_out(bank).value().read());
    let on = |pin: usize| banks[pin / 32] & (1 << (pin % 32)) != 0;
    core::array::from_fn(|i| {
        if on(TARGET_ENABLES[2 * i]) {
            Supply::External
        } else if on(TARGET_ENABLES[2 * i + 1]) {
            Supply::HostPresence
        } else {
            Supply::Off
        }
    })
}

/// Open one of a port's switches without waiting for the I²C lock. The caller has to stop
/// the port's task from closing it again.
fn open_switch(pin: usize) {
    pac::SIO
        .gpio_out(pin / 32)
        .value_clr()
        .write_value(1 << (pin % 32));
}

pub fn open_host_switch(index: usize) {
    open_switch(TARGET_ENABLES[index * 2 + 1]);
}

pub fn open_external_switch(index: usize) {
    open_switch(TARGET_ENABLES[index * 2]);
}

pub fn panicked(location: Option<&core::panic::Location<'static>>) -> ! {
    let detail = location.map_or([0; 2], |at| {
        let file = at.file();
        [
            file.as_ptr() as u32,
            (file.len() as u32) << 16 | at.line().min(0xffff),
        ]
    });
    stop(PANICKED, detail)
}

pub fn faulted(pc: u32) -> ! {
    // SAFETY: reading the status has no side effects.
    let cfsr = unsafe { (*cortex_m::peripheral::SCB::PTR).cfsr.read() };
    stop(FAULTED, [pc, cfsr])
}

/// Switch off every power pin, save why this run stopped and restart. With the pins off,
/// this reset can leave POWMAN and its scratch registers alone. A hang can't switch them
/// off, so a watchdog timeout resets POWMAN too.
fn stop(kind: u32, detail: [u32; 2]) -> ! {
    cortex_m::interrupt::disable();
    pac::POWMAN.scratch(0).write_value(0);
    if !CONTROLS_STARTED.load(Ordering::Relaxed) {
        bootloader();
    }
    for pin in TARGET_ENABLES {
        output(pin, false);
    }
    output(SIDE_POWER, false);
    output(SHIFT_DISABLE, true);
    output(EXPANDER_RESET, false);
    Stopped::save(kind, detail);
    pac::POWMAN
        .wdsel()
        .write_value(pac::powman::regs::Wdsel(PASSWORD));
    pac::PSM
        .wdsel()
        .write_value(pac::psm::regs::Wdsel(u32::MAX));
    pac::WATCHDOG.ctrl().write(|w| w.set_trigger(true));
    loop {
        cortex_m::asm::wfi();
    }
}
