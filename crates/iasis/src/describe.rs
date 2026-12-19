//! A hub's diagnostics as plain text, for `iasis diagnostics` and the diagnostic report.

use std::fmt::{self, Display, Write};

use iasis_api::{Companion, Diagnostics, HubView, PortView, UsbDevice};
use iasis_protocol::{FaultContract, HostRp, Milli, PortFaults, PortStatus};

use crate::{identity, view};

pub(crate) fn known(value: Option<impl Display>, unit: &str) -> String {
    value.map_or("unknown".into(), |value| format!("{value}{unit}"))
}

fn volts(millivolts: Option<u16>) -> String {
    known(millivolts.map(|mv| Milli(mv.into())), " V")
}

fn seconds(milliseconds: u64) -> String {
    format!("{}.{:03} s", milliseconds / 1000, milliseconds % 1000)
}

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn fault_pins(pins: Option<PortFaults>) -> String {
    pins.map_or("fault pins unknown".into(), |pins| pins.to_string())
}

/// Everything after the hub's name and firmware: power, temperatures, then each port with its
/// USB devices and what the host can do with them.
pub fn hub(out: &mut String, view: &HubView, diagnostics: &Diagnostics) -> fmt::Result {
    let status = &diagnostics.status;
    if let Some(hardware) = &view.hardware {
        writeln!(out, "  hardware: {hardware}")?;
    }
    writeln!(
        out,
        "  uptime: {}, CHIP_RESET {:#x}, WATCHDOG_REASON {}, started by an update: {}",
        seconds(status.uptime_ms),
        status.reset_reason,
        status.watchdog_reason,
        yes(status.retained_update)
    )?;
    writeln!(
        out,
        "  supply: {}, {} of {} W allocated, input {} ({} V requested), input fault: {}",
        status.supply,
        Milli(status.allocated_mw()),
        Milli(status.charging_budget_mw),
        volts(status.bus_mv),
        Milli(status.brick_requested_mv.into()),
        yes(status.brick_input_fault)
    )?;
    writeln!(
        out,
        "  host: Rp {}, current limit {} A, eFuse fault pin {} ({} assertions since boot), \
         power short: {}",
        HostRp(status.host_allowance_ma),
        Milli(status.host_limit_ma.into()),
        if status.host_limiter_fault {
            "asserted"
        } else {
            "clear"
        },
        status.host_limiter_assertions,
        yes(status.host_power_short)
    )?;
    writeln!(
        out,
        "  host USB: upstream {}, session: {}, USB 2 hub {}",
        known(diagnostics.upstream_mbps, " Mb/s"),
        yes(status.host.is_some()),
        path(&diagnostics.hub)
    )?;
    writeln!(
        out,
        "  I2C: {} timeouts, {} recoveries, isolated channels {:#x}, root fault: {}",
        status.i2c_timeouts,
        status.i2c_recoveries,
        status.i2c_isolated,
        yes(status.i2c_root_fault)
    )?;
    let [a, b] = status.thermistor_ratio_ppm.map(|ratio| {
        known(
            ratio.and_then(view::temperature).map(|c| c.round() as i32),
            " °C",
        )
    });
    writeln!(out, "  temperature: A {a}, B {b}")?;
    writeln!(
        out,
        "  RP2354 die: {}",
        view::die_temperature(status.rp_die_mc)
    )?;
    if let Some(reason) = &diagnostics.unmapped {
        writeln!(out, "  USB devices can't be matched to ports: {reason}")?;
    }
    for (usb, row) in diagnostics.ports.iter().zip(&view.ports) {
        port(out, &status.ports[usb.number.index()], row)?;
        let superspeed = match &usb.superspeed {
            Companion::Mapped { topology } => path(topology),
            Companion::Unavailable => "unavailable".into(),
            Companion::Ambiguous => "ambiguous".into(),
        };
        writeln!(
            out,
            "    USB paths: USB 2 {}, SuperSpeed {superspeed}",
            path(&usb.usb2)
        )?;
        if usb.devices.is_empty() && diagnostics.unmapped.is_none() {
            writeln!(out, "    no matching USB device")?;
        }
        for device in &usb.devices {
            writeln!(out, "    USB device {}", usb_device(device))?;
        }
        if let Some(assessment) = &usb.assessment {
            writeln!(out, "    host: {assessment}")?;
        }
    }
    Ok(())
}

fn port(out: &mut String, state: &PortStatus, row: &PortView) -> fmt::Result {
    write!(out, "  port {}: {}", row.number.number(), state.state)?;
    match state.orientation {
        Some(orientation) => writeln!(out, ", {orientation}, attachment {}", state.generation)?,
        None => writeln!(out)?,
    }
    if let Some(device) = device(row) {
        writeln!(out, "    device: {device}")?;
    }
    let contract_now = match state.contract_mv {
        0 if state.type_c_ma > 0 => format!(
            "no contract, {} A allowed at 5 V",
            Milli(state.type_c_ma.into())
        ),
        0 => "no contract".into(),
        mv => format!(
            "contract {} V {} A",
            Milli(mv.into()),
            Milli(state.contract_ma.into())
        ),
    };
    writeln!(
        out,
        "    supply: {}, {contract_now}, VBUS {}, {} W allocated",
        state.supply,
        volts(state.vbus_mv),
        Milli(state.allocated_mw)
    )?;
    writeln!(
        out,
        "    USB link: {}, Apple debug actions: {}, {}",
        known(state.link, ""),
        state.debug_actions,
        fault_pins(state.faults)
    )?;
    writeln!(
        out,
        "    counters: {} hard resets initiated, {} received, {} requests rejected, {} PD writes \
         repeated, {} faults",
        state.hard_resets_sent,
        state.hard_resets_received,
        state.requests_rejected,
        state.pd_write_retries,
        state.recoveries
    )?;
    if let Some(error) = state.error {
        writeln!(out, "    error: {error}")?;
    }
    if let Some(sample) = state.fault_sample {
        writeln!(
            out,
            "    latest fault: {} after start, {}, VBUS {}, {}, contract {}, pending contract {}",
            seconds(sample.uptime_ms),
            sample.state,
            volts(sample.vbus_mv),
            fault_pins(sample.faults),
            contract(sample.contract),
            contract(sample.target)
        )?;
    }
    Ok(())
}

/// What the app shows for a port's device. It stays through the restarts Iasis starts.
fn device(row: &PortView) -> Option<String> {
    let system = row.system.as_ref();
    let parts = [
        row.device.clone(),
        row.model.clone(),
        row.serial.as_ref().map(|serial| format!("serial {serial}")),
        row.ecid.as_ref().map(|ecid| format!("ECID {ecid}")),
        system.map(|system| format!("{} {} ({})", system.os, system.version, system.build)),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn usb_device(device: &UsbDevice) -> String {
    let mut text = format!("{:04x}:{:04x}", device.vendor_id, device.product_id);
    if let Some(product) = &device.product {
        text.push_str(&format!(" {product}"));
    }
    if let Some(apple) = &device.apple {
        match apple.mode {
            // A booted iPad can use the restore OS's product ID.
            iasis_api::AppleMode::Restore => text.push_str(", restore or booted"),
            mode => text.push_str(&format!(", {}", identity::mode_name(mode))),
        }
        let ecid = apple.ecid.as_ref().map(|ecid| format!("ECID {ecid}"));
        for detail in [&apple.model, &ecid].into_iter().flatten() {
            text.push_str(&format!(", {detail}"));
        }
    }
    text.push_str(&format!(", {}", device.speed));
    if let Some(serial) = &device.serial_number {
        text.push_str(&format!(", serial {serial}"));
    }
    text
}

/// A bus and port chain as `bus-1.2.3`.
fn path(topology: &iasis_api::Topology) -> String {
    let chain: Vec<_> = topology.port_chain.iter().map(u8::to_string).collect();
    format!("{}-{}", topology.bus, chain.join("."))
}

fn contract(contract: Option<FaultContract>) -> String {
    contract.map_or("none".into(), |contract| {
        format!(
            "{} V {} A (limit {} A)",
            Milli(contract.millivolts.into()),
            Milli(contract.operating_ma.into()),
            Milli(contract.limit_ma.into())
        )
    })
}
