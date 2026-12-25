//! PD engine behaviour used by the firmware when a sink never answers.

use std::{
    cell::Cell,
    future::pending,
    pin::pin,
    task::{Context, Poll, Waker},
};

use usbpd::{
    protocol_layer::message::{data::request::PowerSource, header::SpecificationRevision},
    source::{
        device_policy_manager::{
            DevicePolicyManager, DrpDevicePolicyManager, EprDevicePolicyManager, SourceDpm,
        },
        policy_engine::Source,
    },
    timers::Timer,
};
use usbpd_traits::{Driver, DriverRxError, DriverTxError};

struct NoDelay;

impl Timer for NoDelay {
    async fn after_millis(_: u64) {}
}

/// A line where nothing answers. It blocks the engine after 200 offers.
struct Line<'a> {
    offers: &'a Cell<u32>,
}

impl Driver for Line<'_> {
    const HAS_AUTO_GOOD_CRC: bool = true;
    const HAS_AUTO_RETRY: bool = true;

    async fn wait_for_vbus(&mut self) {}

    async fn receive(&mut self, _: &mut [u8]) -> Result<usize, DriverRxError> {
        pending().await
    }

    async fn transmit(&mut self, packet: &[u8]) -> Result<(), DriverTxError> {
        // Source_Capabilities, DFP, Revision 2.0, Source.
        assert_eq!(packet[0], 0x61);
        assert_eq!(packet[1] & 1, 1);
        if self.offers.get() == 200 {
            pending::<()>().await;
        }
        self.offers.set(self.offers.get() + 1);
        Err(DriverTxError::Discarded)
    }

    async fn transmit_hard_reset(&mut self) -> Result<(), DriverTxError> {
        panic!("sent a Hard Reset");
    }
}

struct Policy;

impl DevicePolicyManager for Policy {
    const CONTINUE_DISCOVERY: bool = true;

    async fn transition_power(&mut self, _: &PowerSource) -> Result<(), ()> {
        panic!("changed power without a Request");
    }

    async fn hard_reset(&mut self) -> Result<(), ()> {
        panic!("cycled power");
    }
}

impl EprDevicePolicyManager for Policy {}
impl DrpDevicePolicyManager for Policy {}
impl SourceDpm for Policy {}

#[test]
fn a_slow_sink_can_wake_up_after_200_unanswered_offers() {
    let offers = Cell::new(0);
    let line = Line { offers: &offers };
    let mut source = Source::<_, NoDelay, _>::new(line, Policy, false)
        .with_revision(SpecificationRevision::R2_0);
    let polled = pin!(source.run()).poll(&mut Context::from_waker(Waker::noop()));
    assert!(matches!(polled, Poll::Pending));
    assert_eq!(offers.get(), 200);
}
