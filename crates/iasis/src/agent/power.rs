//! Restore and Revive share the host supply with devices already in recovery.

use anyhow::{Result, bail};
use iasis_api::{Operation, Target};
use iasis_protocol::{AppleMode, Port, RestoreAccess, Status, Supply};
use restorekit::device;

use super::{Attendance, Models, Snapshot};

/// Lightning devices can trip the shared limiter in recovery alone. Check the
/// actual feeds since busy ports can stay on host power after a supply arrives.
pub(super) fn check<'a>(
    hub: &Attendance,
    status: &Status,
    snapshot: &Snapshot,
    models: &Models,
    operation: Operation,
    targets: impl IntoIterator<Item = &'a Target>,
) -> Result<()> {
    let selected = targets
        .into_iter()
        .fold(0u8, |mask, t| mask | (1 << t.port.index()));
    if selected == 0 {
        return Ok(());
    }
    let mut mobile_ports = 0u8;
    let mut lightning = 0;
    let slots = hub.work.ports.lock().unwrap();
    for port in Port::ALL {
        let i = port.index();
        let state = &status.ports[i];
        let active = slots[i].run.as_ref().and_then(|run| run.restoring_ecid());
        match state.supply {
            Supply::HostPresence => {}
            // A running device can detach briefly between restore stages.
            Supply::Off if active.is_some() && status.supply == Supply::HostPresence => {}
            _ => continue,
        }
        let live = snapshot.target(port);
        let apple = live.and_then(|d| d.apple.as_ref());
        let in_recovery = matches!(
            apple.map(|a| a.mode),
            Some(AppleMode::Dfu | AppleMode::KisDfu | AppleMode::Recovery | AppleMode::Restore)
        );
        if selected & (1 << i) == 0 && active.is_none() && !in_recovery {
            continue;
        }

        let ecid = apple
            .and_then(|a| a.target_ecid())
            .or(active)
            .or(state.ecid);
        let known = ecid.and_then(|id| models.model(id));
        let model = apple
            .and_then(|a| a.hardware)
            .and_then(|(chip, board)| device::lookup(chip, board))
            .map(|m| m.identifier)
            .or_else(|| known.as_ref()?.identifier())
            .or_else(|| apple?.model.as_deref());
        let family = model.map(device::kind).or_else(|| live?.product_name());
        if !matches!(family, Some("iPhone" | "iPad" | "iPod")) {
            continue;
        }
        mobile_ports |= 1 << i;
        // Explicit DFU entry rules out Lightning before we know the board.
        if model.map_or(
            state.restore_access != RestoreAccess::EnterDfu,
            uses_lightning,
        ) {
            lightning += 1;
        }
    }
    if selected & mobile_ports == 0 || lightning == 0 {
        return Ok(());
    }
    // A 9th gen iPad draws about 460 mA in recovery. On the 550 mA tier
    // one USB-C iPad restored alongside it, but two tripped the shared limiter.
    let limit = status.host_limit_ma / 460;
    if lightning <= limit && (limit != 1 || mobile_ports.count_ones() <= 2) {
        return Ok(());
    }
    let hub = match status.settings.name.as_str() {
        "" => format!("Iasis ({:016X})", hub.work.hub),
        name => name.to_owned(),
    };
    if status.supply == Supply::External {
        bail!(
            "Some ports on {hub} are still using host power. Wait for them to switch to external power or disconnect unused devices."
        );
    }
    if selected.count_ones() == 1 {
        bail!(
            "{hub} needs more power to {operation} this device. Connect external power and try again."
        );
    }
    bail!(
        "{hub} needs more power to {operation} these devices. Connect external power or try a smaller batch."
    )
}

fn uses_lightning(model: &str) -> bool {
    let Some((series, variant)) = model.split_once(',') else {
        return false;
    };
    let family = device::kind(model);
    let number = series
        .strip_prefix(family)
        .and_then(|n| n.parse::<u8>().ok());
    // iPhone15,2 and 15,3 are the 14 Pro models. iPad8 is the USB-C Pro line.
    matches!(
        (family, number, variant),
        ("iPhone", Some(5..=14), _)
            | ("iPhone", Some(15), "2" | "3")
            | ("iPad", Some(2), "5" | "6" | "7")
            | ("iPad", Some(3), "4" | "5" | "6")
            | ("iPad", Some(4..=7 | 11 | 12), _)
            | ("iPod", Some(5 | 7 | 9), _)
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use iasis_api::Operation::{Restore, Revive};

    use super::*;
    use crate::{
        agent::submit_confirmed,
        dfu::tests::{apple, snapshot, status},
        identity::TargetTracker,
        job::{PortSlot, Run},
    };

    const IPAD: &str = "iPad12,1";
    const USB_C: &str = "iPad13,18";
    const MAC: &str = "Mac14,2";

    fn devices(ids: [&str; 5]) -> (Arc<Attendance>, Status, Snapshot, [Target; 5]) {
        let mut status = status();
        status.supply = Supply::HostPresence;
        status.host_allowance_ma = 3000;
        status.host_limit_ma = 1890;
        status.ports[0].supply = Supply::HostPresence;
        status.ports = [status.ports[0]; 5];
        let mut usb = snapshot();
        let targets = Port::ALL.map(|port| {
            let i = port.index();
            let ecid = Some(u64::from(port.number()));
            let slot = &mut usb.ports[i];
            let mut device = apple(AppleMode::Booted, 0x12ab, ecid);
            device.topology = slot.usb2.clone();
            device.apple.as_mut().unwrap().model = Some(ids[i].into());
            slot.devices.push(device);
            Target {
                port,
                generation: status.ports[i].generation,
                ecid,
            }
        });
        (
            Arc::new(Attendance::new(1, Arc::default())),
            status,
            usb,
            targets,
        )
    }

    #[test]
    fn a_three_amp_host_allows_four_lightning_devices() {
        for (ids, refused) in [
            ([IPAD; 5], true),
            (["iPhone14,6"; 5], true),
            ([IPAD, IPAD, IPAD, IPAD, USB_C], false),
            (
                [IPAD, "iPhone15,2", "iPad11,6", "iPhone15,3", "iPhone14,6"],
                true,
            ),
            (["iPhone15,4", IPAD, IPAD, IPAD, IPAD], false),
            ([IPAD, IPAD, IPAD, "iPad8,1", IPAD], false),
            ([IPAD, IPAD, IPAD, IPAD, MAC], false),
            ([MAC; 5], false),
            ([USB_C; 5], false),
        ] {
            let (hub, mut status, usb, targets) = devices(ids);
            let restore =
                |s: &Status, t: &[Target]| check(&hub, s, &usb, &Models::default(), Restore, t);
            assert!(restore(&status, &targets[..4]).is_ok());
            assert_eq!(restore(&status, &targets).is_err(), refused, "{ids:?}");
            // A new supply can leave jobs on the host feed.
            status.supply = Supply::External;
            assert_eq!(restore(&status, &targets).is_err(), refused);
            status.ports[4].supply = Supply::External;
            assert!(restore(&status, &targets).is_ok());
        }
    }

    #[test]
    fn a_lightning_device_can_share_the_550_ma_tier_with_one_usb_c_ipad() {
        let (hub, mut status, mut usb, targets) = devices([MAC, IPAD, USB_C, "iPad15,7", IPAD]);
        status.settings.name = iasis_protocol::Label::new("Display Hub").unwrap();
        status.host_allowance_ma = 1500;
        status.host_limit_ma = 550;
        let models = Models::default();
        let restore =
            |s: &Status, usb: &Snapshot, t: &[Target]| check(&hub, s, usb, &models, Restore, t);
        assert!(restore(&status, &usb, &targets[..3]).is_ok());
        assert!(restore(&status, &usb, &targets[2..4]).is_ok());
        let error = restore(&status, &usb, &targets[1..4]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Display Hub needs more power to restore these devices. Connect external power or try a smaller batch."
        );
        assert!(restore(&status, &usb, &[targets[1], targets[4]]).is_err());
        usb.ports[1].devices[0].apple.as_mut().unwrap().mode = AppleMode::Recovery;
        let error = check(&hub, &status, &usb, &models, Revive, &targets[4..]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Display Hub needs more power to revive this device. Connect external power and try again."
        );
        assert!(restore(&status, &usb, &targets[2..3]).is_ok());
        assert!(restore(&status, &usb, &targets[2..4]).is_err());
        usb.ports[2].devices[0].apple.as_mut().unwrap().mode = AppleMode::Dfu;
        assert!(restore(&status, &usb, &targets[3..4]).is_err());
        assert!(restore(&status, &usb, &targets[..1]).is_ok());
        status.supply = Supply::External;
        let error = restore(&status, &usb, &targets[4..]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Some ports on Display Hub are still using host power. Wait for them to switch to external power or disconnect unused devices."
        );
        status.ports[3].supply = Supply::External;
        status.ports[4].supply = Supply::External;
        assert!(restore(&status, &usb, &targets).is_ok());
    }

    #[test]
    fn adding_a_usb_c_ipad_counts_a_lightning_job_between_restore_stages() {
        let (hub, mut status, mut usb, targets) = devices([IPAD, USB_C, "iPad15,7", MAC, MAC]);
        status.host_allowance_ma = 1500;
        status.host_limit_ma = 550;
        let models = Models::default();
        models.remember(1, &usb.ports[0].devices[0]);
        let tracker = TargetTracker::pin(hub.work.hub, &usb, targets[0].port).unwrap();
        usb.ports[0].devices.clear();
        status.ports[0].supply = Supply::Off;
        let run = Run::restore(
            &tracker,
            targets[0].generation,
            Restore,
            None,
            Arc::default(),
        );
        hub.work.ports.lock().unwrap()[0] = PortSlot::new(run.clone());
        run.start();
        assert!(check(&hub, &status, &usb, &models, Restore, &targets[1..2]).is_ok());
        usb.ports[1].devices[0].apple.as_mut().unwrap().mode = AppleMode::Restore;
        assert!(check(&hub, &status, &usb, &models, Restore, &targets[2..3]).is_err());
        run.complete();
        assert!(check(&hub, &status, &usb, &models, Restore, &targets[2..3]).is_ok());
    }

    #[test]
    fn retained_host_ports_use_the_programmed_tier_when_a_supply_arrives() {
        let (hub, mut status, usb, targets) = devices([IPAD; 5]);
        status.supply = Supply::External;
        let models = Models::default();
        for (tier, allowed) in [(0, 0), (170, 0), (550, 1), (1450, 3), (1890, 4)] {
            status.host_limit_ma = tier;
            assert!(check(&hub, &status, &usb, &models, Restore, &targets[..allowed]).is_ok());
            assert!(check(&hub, &status, &usb, &models, Restore, &targets[..=allowed]).is_err());
        }
    }

    #[test]
    fn a_family_only_usb_name_uses_the_entry_route_until_the_model_is_known() {
        let (hub, mut status, mut usb, targets) = devices([IPAD; 5]);
        let models = Models::default();
        for slot in &mut usb.ports {
            let device = &mut slot.devices[0];
            device.apple.as_mut().unwrap().model = None;
            device.product = Some("iPad".into());
        }
        for port in &mut status.ports {
            port.restore_access = RestoreAccess::EnterRecovery;
        }
        assert!(check(&hub, &status, &usb, &models, Restore, &targets).is_err());
        status.ports[4].restore_access = RestoreAccess::EnterDfu;
        assert!(check(&hub, &status, &usb, &models, Restore, &targets).is_ok());
        for slot in &usb.ports {
            models.remember_board(&slot.devices[0], 0x8030, 0x18);
        }
        assert!(check(&hub, &status, &usb, &models, Restore, &targets).is_err());
    }

    #[test]
    fn existing_modes_and_admitted_jobs_count_once_even_during_a_usb_restart() {
        let (hub, mut status, mut usb, targets) = devices([IPAD; 5]);
        let models = Models::default();
        for (slot, mode) in
            usb.ports
                .iter_mut()
                .zip([AppleMode::Recovery, AppleMode::Dfu, AppleMode::Restore])
        {
            slot.devices[0].apple.as_mut().unwrap().mode = mode;
        }
        let tracker = TargetTracker::pin(hub.work.hub, &usb, targets[3].port).unwrap();
        let fourth = &mut usb.ports[3].devices;
        models.remember(4, &fourth[0]);
        fourth.clear();
        status.ports[3].supply = Supply::Off;
        for operation in [Restore, Revive] {
            let run = Run::restore(
                &tracker,
                targets[3].generation,
                operation,
                None,
                Arc::default(),
            );
            hub.work.ports.lock().unwrap()[3] = PortSlot::new(run.clone());
            assert!(check(&hub, &status, &usb, &models, operation, &targets[..1]).is_ok());
            let fifth = || check(&hub, &status, &usb, &models, operation, &targets[4..]);
            assert!(fifth().is_err());
            run.start();
            assert!(fifth().is_err());
            run.complete();
            assert!(fifth().is_ok());
        }
    }

    #[test]
    fn only_eligible_devices_and_existing_recovery_draw_count_at_confirmation() {
        let (hub, mut status, mut usb, _) = devices([IPAD; 5]);
        status.host_allowance_ma = 1500;
        status.host_limit_ma = 550;
        let _busy = hub.work.reserve_command(Port::ALL[2]).unwrap();
        let mut other = snapshot();
        other.ports[0] = usb.ports[0].clone();
        for mode in [AppleMode::Booted, AppleMode::Recovery] {
            usb.ports[0].devices[0].apple.as_mut().unwrap().mode = mode;
            let result = submit_confirmed(
                &[1, 2, 3],
                [
                    (hub.clone(), status, usb.clone()),
                    (
                        Arc::new(Attendance::new(2, Arc::default())),
                        status,
                        other.clone(),
                    ),
                ]
                .into_iter(),
                &Models::default(),
                &Default::default(),
                |_| None,
                |_, target| Ok(target.ecid.unwrap()),
            )
            .unwrap();
            assert!(result.skipped["0000000000000001"].contains("multiple ports"));
            assert!(result.skipped["0000000000000003"].contains("busy"));
            if mode == AppleMode::Booted {
                assert_eq!(result.jobs["0000000000000002"], 2);
            } else {
                assert!(result.skipped["0000000000000002"].contains("power"));
            }
        }
    }

    #[test]
    fn confirmation_refuses_the_entire_overloaded_hub_before_starting_any_job() {
        let (hub, status, mut usb, _) = devices([IPAD; 5]);
        for slot in &mut usb.ports {
            slot.devices[0].apple.as_mut().unwrap().mode = AppleMode::Dfu;
        }
        let mut other = snapshot();
        other.ports[0]
            .devices
            .push(apple(AppleMode::Dfu, 0x1227, Some(6)));
        let samples = [
            (hub, status, usb),
            (Arc::new(Attendance::new(2, Arc::default())), status, other),
        ];
        let result = submit_confirmed(
            &[1, 2, 3, 4, 5, 6],
            samples.into_iter(),
            &Models::default(),
            &Default::default(),
            |_| None,
            |hub, target| {
                assert_eq!(hub.work.hub, 2);
                Ok(target.ecid.unwrap())
            },
        )
        .unwrap();
        assert_eq!(result.jobs, [("0000000000000006".into(), 6)].into());
        assert_eq!(result.skipped.len(), 5);
        assert!(
            result
                .skipped
                .values()
                .all(|s| s.starts_with("Iasis (0000000000000001) needs more power"))
        );
    }
}
