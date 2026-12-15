//! System USB inventory shared by all hub sessions.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, Thread},
    time::{Duration, Instant},
};

use futures_core::Stream;
use nusb::{
    DeviceId, DeviceInfo, MaybeFuture,
    hotplug::{HotplugEvent, HotplugWatch},
};

use crate::watch::Watch;

/// Periodic scans recover events lost during sleep or a USB service restart.
const RECONCILE: Duration = Duration::from_secs(10);

pub struct Inventory {
    devices: Mutex<Listing>,
    version: AtomicU64,
    changes: Arc<Watch>,
}

struct Listing {
    available: HashMap<DeviceId, DeviceInfo>,
    #[cfg(windows)]
    pnp: crate::topology::windows::PnpPorts,
}

fn enumerate() -> Result<Listing, nusb::Error> {
    let devices = nusb::list_devices().wait()?;
    #[cfg(windows)]
    let devices = devices.filter(crate::topology::windows::has_interface);
    let available: HashMap<_, _> = devices.map(|device| (device.id(), device)).collect();
    Ok(Listing {
        #[cfg(windows)]
        pnp: crate::topology::windows::pnp_ports(available.values()),
        available,
    })
}

/// A device that re-enumerates returns under a new id.
fn same(a: &HashMap<DeviceId, DeviceInfo>, b: &HashMap<DeviceId, DeviceInfo>) -> bool {
    a.len() == b.len() && a.keys().all(|id| b.contains_key(id))
}

impl Inventory {
    pub fn follow(changes: Arc<Watch>) -> anyhow::Result<Arc<Self>> {
        // Subscribe before enumerating to catch arrivals during the initial scan.
        let events = nusb::watch_devices()?;
        let inventory = Arc::new(Self {
            devices: Mutex::new(enumerate()?),
            version: AtomicU64::new(0),
            changes,
        });
        let follower = Arc::downgrade(&inventory);
        thread::Builder::new()
            .name("usb-devices".into())
            .spawn(move || follow(events, &follower))?;
        Ok(inventory)
    }

    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.devices
            .lock()
            .unwrap()
            .available
            .values()
            .cloned()
            .collect()
    }

    pub(crate) fn locate(
        &self,
        management: &crate::Topology,
    ) -> Result<crate::topology::Snapshot, crate::topology::Error> {
        let listed = self.devices.lock().unwrap();
        let devices = listed.available.values().cloned().collect();
        #[cfg(windows)]
        let pnp = listed.pnp.get(management).copied().unwrap_or_default();
        drop(listed);
        crate::topology::locate_listed(
            management,
            devices,
            #[cfg(windows)]
            pnp,
        )
    }

    pub(crate) fn lists(&self, id: &DeviceId) -> bool {
        self.devices.lock().unwrap().available.contains_key(id)
    }

    /// Refresh immediately when the hub detects a change before the OS delivers its event.
    pub fn reconcile(&self) {
        let listed = match enumerate() {
            Ok(listed) => listed,
            Err(error) => return log::error!("USB enumeration: {error}"),
        };
        let mut devices = self.devices.lock().unwrap();
        let changed = !same(&devices.available, &listed.available);
        #[cfg(windows)]
        let changed = changed || devices.pnp != listed.pnp;
        *devices = listed;
        if changed {
            self.changed(&devices.available);
        }
    }

    /// Invalidate cached identification when the enumeration disappears.
    fn changed(&self, devices: &HashMap<DeviceId, DeviceInfo>) {
        let present: Vec<DeviceId> = devices.keys().cloned().collect();
        restorekit::device::forget_absent(&present);
        self.version.fetch_add(1, Ordering::Relaxed);
        self.changes.changed();
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    pub fn changes(&self) -> &Arc<Watch> {
        &self.changes
    }
}

fn follow(mut events: HotplugWatch, inventory: &Weak<Inventory>) {
    let mut rescan_at = Instant::now() + RECONCILE;
    loop {
        let event = next(&mut events, rescan_at);
        let Some(inventory) = inventory.upgrade() else {
            return;
        };
        let mut devices = inventory.devices.lock().unwrap();
        let changed = match event {
            #[cfg(windows)]
            Some(HotplugEvent::Connected(device))
                if !crate::topology::windows::has_interface(&device) =>
            {
                devices.available.remove(&device.id()).is_some()
            }
            Some(HotplugEvent::Connected(device)) => {
                // Windows can reuse the device instance on the next arrival.
                devices.available.insert(device.id(), device).is_none() || cfg!(windows)
            }
            Some(HotplugEvent::Disconnected(id)) => devices.available.remove(&id).is_some(),
            None => {
                drop(devices);
                inventory.reconcile();
                rescan_at = Instant::now() + RECONCILE;
                continue;
            }
        };
        if changed {
            inventory.changed(&devices.available);
        }
    }
}

fn next<S: Stream + Unpin>(events: &mut S, deadline: Instant) -> Option<S::Item> {
    struct Unpark(Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut context = Context::from_waker(&waker);
    while Instant::now() < deadline {
        if let Poll::Ready(event) = Pin::new(&mut *events).poll_next(&mut context) {
            return event;
        }
        thread::park_timeout(deadline.saturating_duration_since(Instant::now()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_due_rescan_leaves_queued_usb_events_for_the_next_poll() {
        struct Events(u32);
        impl Stream for Events {
            type Item = u32;

            fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<u32>> {
                self.0 += 1;
                Poll::Ready(Some(self.0))
            }
        }

        let mut events = Events(0);
        assert_eq!(next(&mut events, Instant::now()), None);
        assert_eq!(next(&mut events, Instant::now() + RECONCILE), Some(1));
    }
}
