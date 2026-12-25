#![no_std]
#![no_main]

mod board;
mod bus;
mod hublink;
mod input;
mod log;
mod oled;
mod outputs;
mod phy;
mod ports;
mod stage;
mod trip;
mod upstream;
mod usb;

use core::{
    cell::{Cell, RefCell},
    fmt::{self, Write},
};

use embassy_executor::Spawner;
use embassy_futures::{
    join::{join, join4},
    yield_now,
};
use embassy_rp::{
    adc::{Adc, Channel},
    bind_interrupts, dma,
    flash::Flash,
    gpio::{self, Input, Pull},
    i2c,
    mode::{Async, Blocking},
    peripherals, pio,
    pio_programs::ws2812::{PioWs2812, PioWs2812Program},
    usb::Driver,
    watchdog::Watchdog,
};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer};
use embassy_usb::{
    Builder, Config,
    driver::{self, Endpoint, EndpointIn},
    msos,
};
use iasis_firmware::button::{Button, Edges};
use iasis_firmware::power::{self, HostLimit, Inputs};
use iasis_firmware::{history, message::Pdos, thermal, timeline};
use iasis_protocol::{
    self as protocol, HostRp, Info, LogLevel, Milli, PortFaults, PortMask, Reading, Status, Supply,
    Thermistor,
};

use log::log;
use static_cell::StaticCell;

include!(concat!(env!("OUT_DIR"), "/config.rs"));

#[unsafe(link_section = ".bi_entries")]
#[used]
static PICOTOOL_ENTRIES: [embassy_rp::binary_info::EntryAddr; 4] = [
    embassy_rp::binary_info::rp_program_name!(c"IasisOS"),
    embassy_rp::binary_info::rp_cargo_version!(),
    embassy_rp::binary_info::int!(
        embassy_rp::binary_info::make_tag(b"IA"),
        1,
        protocol::VERSION as u32
    ),
    embassy_rp::binary_info::int!(
        embassy_rp::binary_info::make_tag(b"IA"),
        2,
        iasis_firmware::hardware::SUPPORTED_MASK
    ),
];

const FLASH_BYTES: usize = 2 * 1024 * 1024;
/// Saving a setting can hold the trip interrupt off for 3 ms. Anything longer delays the
/// charging ports' protection and belongs in the log.
const TRIP_HELD_US: u64 = 5000;
type SettingsStore = iasis_firmware::settings::Store<Flash<'static, Blocking, FLASH_BYTES>>;

#[derive(Clone, Copy, Default)]
struct Measured {
    bus_mv: Option<u16>,
    thermistors_mc: [Option<i32>; 2],
    rp_die_mc: Option<i32>,
    host_limiter_fault: bool,
    host_limiter_assertions: u32,
}

fn winusb<'d, D: driver::Driver<'d>>(
    function: &mut embassy_usb::FunctionBuilder<'_, 'd, D>,
    guid: &str,
) {
    function.msos_feature(msos::CompatibleIdFeatureDescriptor::new("WINUSB", ""));
    function.msos_feature(msos::RegistryPropertyFeatureDescriptor::new(
        "DeviceInterfaceGUIDs",
        msos::PropertyData::RegMultiSz(&[guid]),
    ));
}

bind_interrupts!(struct Irqs {
    IO_IRQ_BANK0 => gpio::InterruptHandler<peripherals::PIN_8>,
        gpio::InterruptHandler<peripherals::PIN_10>,
        gpio::InterruptHandler<peripherals::PIN_13>,
        gpio::InterruptHandler<peripherals::PIN_16>,
        gpio::InterruptHandler<peripherals::PIN_19>,
        gpio::InterruptHandler<peripherals::PIN_21>;
    USBCTRL_IRQ => embassy_rp::usb::InterruptHandler<peripherals::USB>;
    I2C0_IRQ => i2c::InterruptHandler<peripherals::I2C0>;
    PIO0_IRQ_0 => pio::InterruptHandler<peripherals::PIO0>;
    DMA_IRQ_0 => dma::InterruptHandler<peripherals::DMA_CH0>;
});

/// Each port has its own task, which runs ahead of the main task. A PD reply then waits for
/// at most the poll that is already running, not for a pass over the rest of the hub.
#[embassy_executor::task(pool_size = protocol::PORT_COUNT)]
async fn port(
    ports: &'static ports::Ports,
    io: &'static bus::SharedIo,
    measured: &'static Cell<Measured>,
    index: usize,
    int: Input<'static, Async>,
) -> ! {
    ports.run(io, measured, index, int).await
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let handoff = board::Handoff::take();
    let p = embassy_rp::init(Default::default());
    board::use_external_vcore();
    let Some(hardware) = board::identify() else {
        board::bootloader();
    };
    log::start();
    log!(Info, "hardware {}", hardware.id);
    let mut controls = board::Controls::new(&handoff);
    let mut watchdog = Watchdog::new(p.WATCHDOG);
    watchdog.start(Duration::from_secs(2));
    let mut settings =
        SettingsStore::open(Flash::new_blocking(p.FLASH)).expect("failed to read hub settings");
    // No port has power yet, so erase every sector the last run left.
    while settings.reclaim().unwrap_or(false) {
        watchdog.feed(Duration::from_secs(2));
    }
    let settings = RefCell::new(settings);
    board::configure_failure_reset();
    Timer::after_micros(10).await;
    controls.release_expander();

    let power_faults = [
        Input::new(p.PIN_2, Pull::None),
        Input::new(p.PIN_36, Pull::None),
        Input::new(p.PIN_33, Pull::None),
        Input::new(p.PIN_28, Pull::None),
        Input::new(p.PIN_23, Pull::None),
    ];
    let cc_faults = [
        Input::new(p.PIN_5, Pull::None),
        Input::new(p.PIN_7, Pull::None),
        Input::new(p.PIN_11, Pull::None),
        Input::new(p.PIN_14, Pull::None),
        Input::new(p.PIN_17, Pull::None),
    ];
    let pd_interrupts = [
        Input::new_async(p.PIN_8, Irqs, Pull::None),
        Input::new_async(p.PIN_10, Irqs, Pull::None),
        Input::new_async(p.PIN_13, Irqs, Pull::None),
        Input::new_async(p.PIN_16, Irqs, Pull::None),
        Input::new_async(p.PIN_19, Irqs, Pull::None),
    ];
    let host_limiter_fault = Input::new(p.PIN_4, Pull::None);
    let mut button_pin = Input::new_async(p.PIN_21, Irqs, Pull::None);
    let pio::Pio {
        mut common, sm0, ..
    } = pio::Pio::new(p.PIO0, Irqs);
    let led_program = PioWs2812Program::new(&mut common);
    let mut leds = PioWs2812::new(&mut common, sm0, p.PIN_20, p.DMA_CH0, Irqs, &led_program);
    let mut adc = Adc::new_blocking(p.ADC, Default::default());
    // Physical ports 1–5, HV bus.
    let mut channels = [
        Channel::new_pin(p.PIN_40, Pull::None),
        Channel::new_pin(p.PIN_41, Pull::None),
        Channel::new_pin(p.PIN_42, Pull::None),
        Channel::new_pin(p.PIN_43, Pull::None),
        Channel::new_pin(p.PIN_45, Pull::None),
        Channel::new_pin(p.PIN_44, Pull::None),
    ];
    let mut die = Channel::new_temp_sensor(p.ADC_TEMP_SENSOR);
    let mut thermistors = [
        Channel::new_pin(p.PIN_47, Pull::None),
        Channel::new_pin(p.PIN_46, Pull::None),
    ];
    let mut bus = bus::Bus::new(p.I2C0, p.PIN_25, p.PIN_24, p.PIN_1).await;

    let serial = embassy_rp::otp::get_chipid().expect("OTP chip ID unavailable");
    let mut serial_text = heapless::String::<16>::new();
    write!(serial_text, "{serial:016X}").unwrap();
    let info = Info {
        protocol: protocol::VERSION,
        firmware: FIRMWARE_VERSION,
        build: board::build(),
        debug_assertions: cfg!(debug_assertions),
        name: protocol::Label::default(),
        hardware: hardware.id,
    };
    let run = Run {
        info,
        reset_reason: handoff.reset_reason,
        watchdog_reason: handoff.watchdog_reason,
        retained: handoff.retained,
        stopped: handoff.stopped,
    };
    run.log(true);
    let initial = Status {
        settings: settings.borrow().settings(),
        presets: settings.borrow().presets(),
        reset_reason: handoff.reset_reason,
        watchdog_reason: handoff.watchdog_reason,
        retained_update: handoff.retained,
        side_power_enabled: controls.side_power_enabled(),
        shift_outputs_enabled: controls.shift_outputs_enabled(),
        thermistors: hardware
            .thermistors
            .map(|location| Thermistor { location, mc: None }),
        ..Status::default()
    };
    let status = Cell::new(initial);
    let update = Cell::new(false);
    let boot = settings.borrow().presets().at_boot();
    if let Some(preset) = boot {
        log!(Info, "starting with preset {}", preset.name.as_str());
    }
    static PORTS: StaticCell<ports::Ports> = StaticCell::new();
    let ports: &ports::Ports = PORTS
        .init_with(|| ports::Ports::new(boot.map(|preset| preset.policies).unwrap_or_default()));
    let wanted = Cell::new(None);
    let session = usb::Session::default();
    let mut management = usb::Management {
        info,
        session: &session,
        status: &status,
        update: &update,
        configured: false,
        suspended: false,
        refused: None,
        settings: &settings,
        ports,
        wanted: &wanted,
    };

    let mut config = Config::new(protocol::DEVELOPMENT_VID, protocol::DEVELOPMENT_PID);
    config.manufacturer = Some("Iasis");
    config.product = Some("Iasis");
    config.serial_number = Some(&serial_text);
    config.device_class = 0; // The management interface declares its vendor class.
    config.device_sub_class = 0;
    config.device_protocol = 0;
    config.composite_with_iads = false;
    config.self_powered = true;
    config.max_power = 0;
    let mut configuration = [0; 128];
    let mut bos = [0; 64];
    let mut msos = [0; 384];
    let mut control = [0; protocol::MAX_PACKET];
    let mut builder = Builder::new(
        Driver::new(p.USB, Irqs),
        config,
        &mut configuration,
        &mut bos,
        &mut msos,
        &mut control,
    );
    builder.msos_descriptor(msos::windows_version::WIN8_1, 0x20);
    let mut function = builder.function(0xff, 0, 0);
    winusb(&mut function, "{3954C94D-65DE-4F31-A925-BA96523A1481}");
    let mut interface = function.interface();
    assert!(u8::from(interface.interface_number()) == protocol::INTERFACE);
    interface.alt_setting(0xff, 0, 0, None);
    drop(function);
    // A listener can claim this interface while another client uses management.
    let mut function = builder.function(0xff, 0, 0);
    winusb(&mut function, "{69024E84-94EF-4E90-ABD0-3C8AB96D372C}");
    let mut interface = function.interface();
    assert!(u8::from(interface.interface_number()) == protocol::EVENT_INTERFACE);
    let mut events = interface
        .alt_setting(0xff, 0, 0, None)
        .endpoint_interrupt_in(
            Some(protocol::EVENT_ENDPOINT.into()),
            protocol::EVENT_SIZE as u16,
            4,
        );
    drop(function);
    builder.handler(&mut management);
    let mut usb = builder.build();

    let mut outputs = outputs::Outputs::new(&mut bus, &mut controls).await;
    // Reset the hub while all target ports are still off.
    let hub_readable = match &mut outputs {
        Ok(outputs) => hublink::start(&mut bus, outputs).await,
        Err(_) => false,
    };
    static IO: StaticCell<bus::SharedIo> = StaticCell::new();
    let io: &bus::SharedIo = IO.init(bus::SharedIo::new(bus::Io {
        bus,
        controls,
        outputs,
        inputs: None,
        input: input::Input::default(),
    }));
    static MEASURED: StaticCell<Cell<Measured>> = StaticCell::new();
    let measured: &Cell<Measured> = MEASURED.init(Cell::new(Measured::default()));

    let upstream = Cell::new(upstream::Reading::default());
    let programmed = Cell::new(None::<HostLimit>);
    let limited = Signal::<NoopRawMutex, ()>::new();
    let program = |tier: Option<HostLimit>| {
        if programmed.replace(tier).is_none() && tier.is_some() {
            limited.signal(());
        }
    };
    let edges = RefCell::new(Edges::default());
    let revised = Signal::<NoopRawMutex, ()>::new();
    // Check allowance expiry independently of I²C so a blocked bus cannot leave the host
    // switches on.
    let guard = async {
        let mut deadline = 0;
        loop {
            let Some(tier) = programmed.get() else {
                deadline = 0;
                limited.wait().await;
                continue;
            };
            let now = Instant::now().as_millis();
            if !upstream
                .get()
                .advertisement
                .check_limit(now, tier, &mut deadline)
                && board::allow_host_requests(false)
            {
                ports.withdraw_host();
            }
            Timer::after_millis(2).await;
        }
    };
    // Sample ADCs and fault pins independently of I²C traffic.
    let measure = async {
        let mut asserted = false;
        let mut assertions = 0u32;
        let mut thermal_due = Instant::MIN;
        let mut last_tick = None;
        let mut thermistors_mc = [None; 2];
        let mut rp_die_mc = None;
        let mut held_us = 0;
        let mut held_due = Instant::MIN;
        // The trip interrupt shares the ADC.
        let mut read = |channel: &mut Channel| trip::quiet(|| adc.blocking_read(channel)).ok();
        loop {
            let now = Instant::now();
            held_us = trip::held_us().max(held_us);
            if held_us >= TRIP_HELD_US && now >= held_due {
                let longest = Milli(held_us as u32);
                log!(
                    Warning,
                    "short-circuit check held off for up to {longest}ms with a port charging"
                );
                held_us = 0;
                held_due = now + Duration::from_secs(10);
            }
            for index in 0..protocol::PORT_COUNT {
                let pins = PortFaults {
                    power: power_faults[index].is_low(),
                    cc: cc_faults[index].is_low(),
                };
                ports.sample(
                    index,
                    read(&mut channels[index]).and_then(power::millivolts),
                    pins,
                );
            }
            // Sample once per interval without accumulating the ADC loop's scheduling delay.
            let ms = Instant::now().as_millis();
            let tick = ms / timeline::INTERVAL_MS;
            if last_tick != Some(tick) {
                last_tick = Some(tick);
                ports.record_timeline(ms);
            }
            let fault = host_limiter_fault.is_low();
            ports.sample_rail(fault);
            if fault && !asserted {
                assertions = assertions.saturating_add(1);
            }
            asserted = fault;
            let bus_mv = read(&mut channels[5]).and_then(power::millivolts);
            ports.sample_input(Instant::now(), bus_mv);
            if Instant::now() >= thermal_due {
                rp_die_mc = read(&mut die).map(thermal::rp_die_mc);
                thermistors_mc = thermistors.each_mut().map(|channel| {
                    read(channel)
                        .and_then(thermal::adc_ohms)
                        .and_then(thermal::thermistor_mc)
                });
                thermal_due = Instant::now() + Duration::from_secs(1);
            }
            measured.set(Measured {
                bus_mv,
                thermistors_mc,
                rp_die_mc,
                host_limiter_fault: fault,
                host_limiter_assertions: assertions,
            });
            Timer::after_millis(1).await;
        }
    };
    // Keep GPIO edges that occur during a screen update.
    let presses = async {
        let mut down = false;
        loop {
            if down {
                button_pin.wait_for_high().await;
            } else {
                button_pin.wait_for_low().await;
            }
            down = !down;
            edges.borrow_mut().record(down, Instant::now().as_millis());
        }
    };
    // Coalesce status changes while the host is between reads.
    let announce = async {
        let mut announced = 0;
        loop {
            revised.wait().await;
            events.wait_enabled().await;
            let revision = status.get().revision;
            if revision != announced
                && events
                    .write_transfer(&revision.to_le_bytes(), false)
                    .await
                    .is_ok()
            {
                announced = revision;
            }
        }
    };
    let policy = async {
        let mut revision = 0u32;
        let mut metadata_due = 0;
        let mut button = Button::default();
        let mut last_led_frame = None;
        let mut lights = iasis_firmware::panel::Lights::default();
        let mut oled = oled::Oled::new();
        let mut links_due = 0;
        let mut reclaim_due = 0;
        let mut state_due = Instant::MIN;
        let mut drops_due = Instant::MIN;
        // The last values logged.
        let (mut inputs_logged, mut pd_status_logged) = (None, None);
        let mut pdos_logged = [0; 7];
        let mut input_attempt = power::InputAttempt::default();
        loop {
            if update.get() {
                log!(Info, "entering the bootloader for an update");
                // Give the control status stage time to complete before disconnecting.
                Timer::after_millis(100).await;
                let mut io = io.lock().await;
                ports::shutdown(&mut io, status.get().supply == Supply::External).await;
                io.controls.enter_bootloader();
            }
            let published = status.get();
            let mut next = published;
            let readings = measured.get();
            next.host_limiter_fault = readings.host_limiter_fault;
            next.host_limiter_assertions = readings.host_limiter_assertions;
            if hub_readable && Instant::now().as_millis() >= links_due {
                ports.links(hublink::links(io).await);
                links_due = Instant::now().as_millis() + 500;
            }
            if Instant::now() >= drops_due {
                log::report_drops();
                drops_due = Instant::now() + Duration::from_millis(500);
            }
            if hub_readable
                && Instant::now() >= state_due
                && let Some(wanted) = wanted.take()
            {
                hublink::log_state(io, wanted).await;
                state_due = Instant::now() + hublink::APART;
            }
            next.bus_mv = readings.bus_mv;
            for (thermistor, mc) in next.thermistors.iter_mut().zip(readings.thermistors_mc) {
                thermistor.mc = mc;
            }
            next.rp_die_mc = readings.rp_die_mc;

            // Release the bus between devices so a waiting port can use it.
            let sampling = Instant::now().as_millis() >= metadata_due;
            if sampling {
                io.lock().await.sample_root(&mut next).await;
            }
            let mut guard = io.lock().await;
            let mut board = &mut *guard;
            next.ports = ports.statuses();
            next.side_power_enabled = board.controls.side_power_enabled();
            if sampling {
                board.sample_input(&mut next, input_attempt).await;
                metadata_due = Instant::now().as_millis() + 50;
            }
            let inputs = board.inputs;
            next.input_fault =
                power::input_fault(inputs.is_some_and(Inputs::input_fault), next.bus_mv);
            let physical = upstream.get();
            next.upstream_cc = physical.cc;
            next.upstream_orientation = physical.orientation;
            next.upstream_error = physical.error;
            let allowance = || physical.advertisement.allowance(Instant::now().as_millis());
            next.host_allowance_ma = allowance();
            let qualified_mv = board.input.voltage_mv(&next, board.bus.faulted());
            let qualified_mw = qualified_mv.map(|mv| {
                iasis_pd::power::power_budget_mw(
                    mv as u16,
                    next.ch224_current_50ma.unwrap_or(0),
                    next.side_power_enabled,
                )
            });
            let isolated = board.controls.shift & outputs::PD_INPUT_OFF != 0;
            let admission = board.input.admission_mw;
            let blocked = next.i2c_root_fault
                || board.bus.faulted()
                || board.outputs.is_err()
                || next.bus_mv.is_none()
                || power::input_overvoltage(next.bus_mv);
            let previous_attempt = input_attempt;
            let sources =
                input_attempt.sources(&next, isolated, inputs, qualified_mw, admission, blocked);
            let input_mv = qualified_mv.unwrap_or(0) as u16;
            let loads = ports.loads(input_mv);
            let mut allocation = power::allocate(
                sources.input_mw,
                input_mv,
                sources.presence,
                programmed.get(),
                loads,
            );
            // On input loss open the converter switches before resetting the stages.
            let stages = allocation.supply() == Supply::External;
            if !stages && board.controls.shift & outputs::PORT_STAGES_OFF == 0 {
                board.controls.cut_stages();
            }
            if let Some(new) = allocation.tier {
                program(Some(power::while_latching(programmed.get(), new)));
            } else {
                board::allow_host_requests(false);
                program(None);
            }
            let latched = match &mut board.outputs {
                Ok(outputs) => {
                    outputs
                        .power_policy(
                            &mut board.bus,
                            &mut board.controls,
                            stages,
                            sources.isolate_input,
                            allocation.tier,
                        )
                        .await
                }
                Err(error) => Err(*error),
            };
            if latched == Ok(outputs::Stages::Starting) {
                // Ports wait for their grants, and PD replies can't wait this long for the
                // bus.
                drop(guard);
                Timer::after_millis(10).await;
                guard = io.lock().await;
                board = &mut *guard;
            }
            if latched.is_err() || board.bus.faulted() {
                board.controls.cut_stages();
                allocation = power::allocate(0, 0, None, None, loads);
            } else if allocation
                .tier
                .is_some_and(|tier| !power::allows(allowance(), tier))
            {
                allocation.tier = None;
                for share in &mut allocation.shares {
                    if *share == iasis_pd::power::Grant::Presence {
                        *share = iasis_pd::power::Grant::Off;
                    }
                }
            }
            program(allocation.tier);
            board::allow_host_requests(allocation.tier.is_some());
            next.i2c_root_fault |= board.bus.faulted();
            next.shift_outputs_enabled = board.controls.shift_outputs_enabled();
            next.supply = allocation.supply();
            next.power_budget_mw = allocation.stage_mw;
            next.available_ports = if allocation.tier.is_some() {
                protocol::PORT_COUNT as u8
            } else {
                iasis_pd::power::capacity(allocation.stage_mw)
            };
            next.host_limit_ma = allocation.tier.map_or(0, |tier| tier.upper_ma);
            ports.grant(allocation, loads, input_mv, board.input.unconstrained);
            let pd_status = board.input.pd_status;
            let asked = board.input.asked.take();
            let input_isolated = board.controls.shift & outputs::PD_INPUT_OFF != 0;
            drop(guard);
            // Ports run ahead of this task whenever it yields.
            yield_now().await;
            // Format entries once the bus is free.
            if inputs != inputs_logged {
                inputs_logged = inputs;
                match inputs {
                    Some(inputs) => log!(Info, "TCA6408A inputs {:#04x}", inputs.0),
                    None => log!(Warning, "TCA6408A inputs unreadable"),
                }
            }
            if pd_status != pd_status_logged {
                pd_status_logged = pd_status;
                if let Some(status) = pd_status {
                    log!(Info, "CH224Q PD status {status:#04x}");
                }
            }
            let pdos = next.input_pdos;
            if pdos != pdos_logged && pdos != [0; 7] {
                pdos_logged = pdos;
                log!(Info, "charger PDOs {}", Pdos(&pdos));
            }
            if let Some((selector, mv)) = asked {
                let volts = Milli(mv);
                log!(Info, "CH224Q request {selector:#04x}, input {volts}V");
            }
            if input_attempt != previous_attempt
                || input_isolated != isolated
                || next.supply != published.supply
            {
                log!(
                    Info,
                    "input {input_attempt:?}: bus {}, pins {}, qualified {}, admission {}, isolated {input_isolated}, host {}mA, limit fault {}",
                    Reading(next.bus_mv, "mV"),
                    Reading(inputs, ""),
                    Reading(qualified_mw, "mW"),
                    Reading(admission, "mW"),
                    next.host_allowance_ma,
                    next.host_limiter_fault,
                );
            }
            if (next.supply, next.host_limit_ma) != (published.supply, published.host_limit_ma) {
                log!(
                    Info,
                    "target supply: {}, {}W for ports, host current limit {}A",
                    next.supply,
                    Milli(next.power_budget_mw),
                    Milli(next.host_limit_ma.into())
                );
            }
            if next.host_allowance_ma != published.host_allowance_ma {
                log!(Info, "host Rp: {}", HostRp(next.host_allowance_ma));
            }
            if next.host_limiter_fault != published.host_limiter_fault {
                log!(
                    Info,
                    "host eFuse fault pin {}, {} assertions since boot",
                    if next.host_limiter_fault {
                        "asserted"
                    } else {
                        "clear"
                    },
                    next.host_limiter_assertions
                );
            }
            if next.input_fault != published.input_fault {
                log!(
                    Warning,
                    "power input fault flag {}",
                    if next.input_fault { "set" } else { "cleared" }
                );
            }
            let lost_input =
                published.supply == Supply::External && next.supply != Supply::External;
            if lost_input || (next.input_fault && !published.input_fault) {
                ports.capture_input();
            }
            next.uptime_ms = Instant::now().as_millis();
            oled.tick(io, &next, &button, next.uptime_ms).await;
            next.i2c_root_fault |= io.lock().await.bus.faulted();
            // Host reports can change the targets during the I²C work above.
            let now = Instant::now().as_millis();
            let host = session.active(now);
            if host.map(|host| host.id) != next.host.map(|host| host.id) {
                match host {
                    Some(_) => {
                        log!(Info, "host session started");
                        run.log(false);
                    }
                    None => log!(Info, "host session ended"),
                }
            }
            next.host = host;
            ports.host(None, next.host.is_some(), now);
            next.ports = ports.statuses();
            next.host_power_short = ports.host_power_short();
            let identified = session.take_identified(now);
            let events =
                button.replay(&next, identified, &mut edges.borrow_mut(), oled.dark(), now);
            for event in events {
                match event {
                    iasis_firmware::button::Event::Confirmed(selection) => {
                        let count = selection.ecids.into_iter().filter(|&id| id != 0).count();
                        log!(Info, "button confirmed restore, selected devices: {count}");
                        next.confirmed_restore = Some(selection);
                    }
                    iasis_firmware::button::Event::Action(event) => {
                        let mask = PortMask(event.ports);
                        log!(Info, "button: {} on {mask}", event.gesture);
                        if let Some(action) = iasis_firmware::button::command(event.gesture) {
                            for port in protocol::Port::ALL {
                                let i = port.index();
                                if event.ports & (1 << i) != 0
                                    && let Some(port) = ports.command(protocol::PortCommand {
                                        port,
                                        generation: event.generations[i],
                                        id: next.ports[i].next_command_id(),
                                        action,
                                    })
                                {
                                    next.ports[i] = port;
                                }
                            }
                        }
                        next.button = Some(event);
                    }
                }
            }
            if now >= reclaim_due
                && button.confirmation().is_none()
                && ports.idle()
                && let Ok(_bus) = io.try_lock()
            {
                let _ = settings.borrow_mut().reclaim();
                reclaim_due = now + 1000;
            }
            // Report the selected switches independently of power reservations.
            for (port, feed) in next.ports.iter_mut().zip(board::target_feeds()) {
                port.supply = feed;
            }
            next.settings = settings.borrow().settings();
            next.presets = settings.borrow().presets();
            if next.state() != published.state() {
                revision = revision.wrapping_add(1);
                revised.signal(());
            }
            next.revision = revision;
            status.set(next);
            yield_now().await;
            let frame = lights.show(&next, &button, now);
            if last_led_frame != Some(frame) {
                let colors = frame.map(|[r, g, b]| smart_leds::RGB8 { r, g, b });
                leds.write_slice(&colors).await;
                // The SK6812SIDE-A needs a reset pulse longer than 200 µs.
                Timer::after_micros(400).await;
                last_led_frame = Some(frame);
            }
            watchdog.feed(Duration::from_secs(2));
            Timer::after_millis(2).await;
        }
    };
    // The ADC and the switches' pins are ready.
    trip::start(
        cortex_m::Peripherals::take()
            .expect("core peripherals already taken")
            .SYST,
    );
    for (index, int) in pd_interrupts.into_iter().enumerate() {
        let task = port(ports, io, measured, index, int).expect("each port has one task");
        task.metadata().set_priority(1);
        spawner.spawn(task);
    }
    join(
        join4(measure, presses, announce, ports.log_captures()),
        join4(guard, upstream::run(io, &upstream), usb.run(), policy),
    )
    .await;
}

/// What started this run. It's repeated for each host session, in case the ring has dropped
/// it, but only its first copy counts as a failure.
struct Run {
    info: Info,
    reset_reason: u32,
    watchdog_reason: u8,
    retained: bool,
    stopped: Option<board::Stopped>,
}

impl Run {
    /// A chip reset clears WATCHDOG_REASON. After any other reset, CHIP_RESET is out of date.
    fn chip_reset(&self) -> Option<embassy_rp::pac::powman::regs::ChipReset> {
        (self.watchdog_reason == 0)
            .then_some(embassy_rp::pac::powman::regs::ChipReset(self.reset_reason))
    }

    fn log(&self, first: bool) {
        let [major, minor, patch] = self.info.firmware;
        let hung = self
            .chip_reset()
            .is_some_and(|reset| reset.had_watchdog_reset_powman_async());
        let cause = match self.chip_reset() {
            _ if self.retained => "update",
            _ if self.stopped.is_some() => "panic or HardFault",
            _ if hung => "watchdog timeout",
            Some(reset) if reset.had_por() => "power on",
            Some(reset) if reset.had_bor() => "brownout",
            // The power-on supervisor also pulls RUN low.
            Some(reset) if reset.had_run_low() => "power on or RESET button",
            _ => "unknown",
        };
        log!(
            Info,
            "IasisOS {major}.{minor}.{patch}+{}{} {}, reset cause: {cause} (CHIP_RESET \
             {:#010x}, WATCHDOG_REASON {})",
            self.info.build,
            if self.info.debug_assertions {
                " debug"
            } else {
                ""
            },
            if first { "started" } else { "running" },
            self.reset_reason,
            self.watchdog_reason,
        );
        let level = if first {
            LogLevel::Error
        } else {
            LogLevel::Info
        };
        if let Some(stopped) = self.stopped {
            log::write(
                level,
                log::HUB,
                format_args!(
                    "previous run of build {:08x} {} after {}s",
                    stopped.build,
                    Cause(stopped.cause),
                    stopped.uptime_s
                ),
            );
        } else if hung {
            log::write(
                level,
                log::HUB,
                format_args!(
                    "previous run hung at an unknown location until the watchdog reset it"
                ),
            );
        }
    }
}

struct Cause(board::Cause);

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            board::Cause::Panic(Some((file, line))) => {
                write!(f, "panicked at {}:{line}", history::source(file))
            }
            board::Cause::Panic(None) => f.write_str("panicked at an unknown line"),
            board::Cause::Fault { pc, cfsr } => {
                write!(f, "hit a HardFault at {pc:#010x}, CFSR {cfsr:#010x}")
            }
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    board::panicked(info.location())
}

#[cortex_m_rt::exception(trampoline = true)]
unsafe fn HardFault(frame: &cortex_m_rt::ExceptionFrame) -> ! {
    board::faulted(frame.pc())
}
