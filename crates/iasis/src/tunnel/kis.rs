//! KIS requests for the Linux RSM tunnel. RestoreKit probes DFU and releases the
//! interface before the tunnel takes it. Only the tunnel sends ring traffic.

use std::time::Duration;

use anyhow::{Context, Result, ensure};
use nusb::{
    DeviceInfo, Endpoint, MaybeFuture,
    transfer::{Buffer, Bulk, In, Out},
};

const TIMEOUT: Duration = Duration::from_secs(2);
const CONFIG: u8 = 0x01;
const RSM: u8 = 0x10;
const HEADER: usize = 12;
const TRAILER: usize = 8;
const RING_MEMORY: u32 = 0x0d;
pub(super) const MAX_DATA: usize = 0x10000;

type Portal = (Endpoint<Bulk, Out>, Endpoint<Bulk, In>);

pub(super) struct Kis {
    config: Portal,
    rsm: Portal,
    seq: u16,
}

struct Reply {
    data: Vec<u8>,
    moved: u32,
    status: u32,
}

fn reply(bytes: &[u8], seq: u16, portal: u8) -> Option<Reply> {
    let n = bytes.len();
    if n < HEADER + TRAILER || bytes[3] != portal || bytes[..2] != seq.to_le_bytes() {
        return None;
    }
    Some(Reply {
        data: bytes[HEADER..n - TRAILER].to_vec(),
        moved: u32::from_le_bytes(bytes[n - 8..n - 4].try_into().unwrap()),
        status: u32::from_le_bytes(bytes[n - 4..].try_into().unwrap()),
    })
}

fn registers(index: u16, count: usize) -> u32 {
    u32::from(index) << 8 | (count as u32) << 18
}

impl Kis {
    pub(super) fn open(info: &DeviceInfo) -> Result<Self> {
        let device = info.open().wait()?;
        let interface = device
            .claim_interface(0)
            .wait()
            .context("claim Debug USB")?;
        let pair = |number| -> Result<Portal> {
            Ok((
                interface.endpoint(number)?,
                interface.endpoint(number | 0x80)?,
            ))
        };
        let mut kis = Self {
            config: pair(0x01)?,
            rsm: pair(0x03)?,
            seq: 0,
        };
        // RestoreKit has enabled KIS for GET_INFO. Set Apple's RSM timeout and enable the portal.
        kis.write_register(RSM, 0x0a, 288_000)?;
        kis.write_register(CONFIG, 0x16, 0x30000)?;
        Ok(kis)
    }

    fn request(&mut self, portal: u8, command: u32, args: &[u8], capacity: usize) -> Result<Reply> {
        self.seq = self.seq.wrapping_add(1);
        let mut message = Vec::with_capacity(HEADER + args.len());
        message.extend_from_slice(&self.seq.to_le_bytes());
        message.extend_from_slice(&[0xa0, portal]);
        message.extend_from_slice(&command.to_le_bytes());
        message.extend_from_slice(&u32::try_from(args.len())?.to_le_bytes());
        message.extend_from_slice(args);

        let (out, input) = if portal == CONFIG {
            &mut self.config
        } else {
            &mut self.rsm
        };
        let length = message.len();
        let sent = out.transfer_blocking(message.into(), TIMEOUT);
        sent.status?;
        ensure!(
            sent.actual_len == length,
            "Debug USB took part of a request"
        );
        // A short packet terminates the request, even when its data filled the last packet.
        if length.is_multiple_of(out.max_packet_size()) {
            out.transfer_blocking(Buffer::new(0), TIMEOUT).status?;
        }
        let want = (HEADER + capacity + TRAILER).next_multiple_of(input.max_packet_size());
        loop {
            let bytes = input
                .transfer_blocking(Buffer::new(want), TIMEOUT)
                .into_result()?;
            // An earlier request may have timed out with a reply still on the endpoint.
            if let Some(reply) = reply(&bytes, self.seq, portal) {
                return Ok(reply);
            }
        }
    }

    fn write_register(&mut self, portal: u8, index: u16, value: u32) -> Result<u32> {
        let reply = self.request(portal, 1 | registers(index, 1), &value.to_le_bytes(), 0)?;
        Ok(reply.moved)
    }

    pub(super) fn ring_bell(&mut self, index: u16, value: u32) -> Result<()> {
        let moved = self.write_register(RSM, index, value)?;
        ensure!(moved == 4, "Debug USB refused a doorbell");
        Ok(())
    }

    pub(super) fn read_registers(&mut self, index: u16, count: usize) -> Result<Vec<u32>> {
        let reply = self.request(RSM, registers(index, count), &[], 4 * count)?;
        Ok(reply
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .take(count)
            .map(|word| u32::from_le_bytes(*word))
            .collect())
    }

    fn memory(&mut self, address: u64, len: usize, data: &[u8]) -> Result<Vec<u8>> {
        let mut args = Vec::with_capacity(12 + data.len());
        args.extend_from_slice(&address.to_le_bytes());
        args.extend_from_slice(&u32::try_from(len)?.to_le_bytes());
        args.extend_from_slice(data);
        let read = data.is_empty();
        let command = if read { 2 } else { 3 };
        let reply = self.request(
            RSM,
            command | RING_MEMORY << 8,
            &args,
            if read { len } else { 0 },
        )?;
        ensure!(
            reply.moved as usize == len && (!read || reply.data.len() >= len),
            "Debug USB moved {} of {len} bytes at {address:#x} (status {:#x})",
            reply.moved,
            reply.status
        );
        Ok(reply.data)
    }

    pub(super) fn read_memory(&mut self, address: u64, len: usize) -> Result<Vec<u8>> {
        let mut data = self.memory(address, len, &[])?;
        data.truncate(len);
        Ok(data)
    }

    pub(super) fn write_memory(&mut self, address: u64, data: &[u8]) -> Result<()> {
        for (offset, chunk) in (0..).step_by(MAX_DATA).zip(data.chunks(MAX_DATA)) {
            self.memory(address + offset, chunk.len(), chunk)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_replies_to_the_request_and_keeps_the_transfer_count_separate() {
        let bytes = [
            0x34, 0x12, 0xa0, RSM, 0, 0, 1, 4, 0, 0, 0, 0, 1, 2, 3, 4, 4, 0, 0, 0, 5, 0, 0, 0,
        ];
        assert!(reply(&bytes[..19], 0x1234, RSM).is_none());
        assert!(reply(&bytes, 0x1235, RSM).is_none());
        assert!(reply(&bytes, 0x1234, CONFIG).is_none());
        let read = reply(&bytes, 0x1234, RSM).unwrap();
        assert_eq!(read.data, [1, 2, 3, 4]);
        assert_eq!((read.moved, read.status), (4, 5));
    }
}
