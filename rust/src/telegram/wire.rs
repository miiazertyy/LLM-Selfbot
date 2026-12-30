//! How what goes to Telegram is wrapped: the library's own way, and what Telegram answers with when it won't read it. That is a
//! number and nothing else, which the library would take for a message that broke off.
use grammers_mtproto::DequeBuffer;
use grammers_mtproto::transport::{Error, Full, Transport, UnpackedOffset};

pub(super) struct Wire(Full);

pub(super) fn wire() -> Box<dyn Transport + Send> { Box::new(Wire(Full::new())) }

impl Transport for Wire {
    fn pack(&mut self, buffer: &mut DequeBuffer<u8>) { self.0.pack(buffer) }
    fn unpack(&mut self, buffer: &mut [u8]) -> Result<UnpackedOffset, Error> {
        let got = self.0.unpack(buffer)?;
        match buffer[got.data_range.clone()].try_into().map(i32::from_le_bytes) { Ok(n) if n < 0 => Err(Error::BadStatus { status: n.unsigned_abs() }), _ => Ok(got) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sent(body: &[u8]) -> Vec<u8> { let mut b = DequeBuffer::with_capacity(body.len(), 32); b.extend_back(body); Full::new().pack(&mut b); b.as_ref().to_vec() }
    #[test]
    fn a_number_is_no_message() {
        assert_eq!(wire().unpack(&mut sent(&(-404i32).to_le_bytes())), Err(Error::BadStatus { status: 404 }));
        assert_eq!(wire().unpack(&mut (-429i32).to_le_bytes().repeat(3)), Err(Error::BadStatus { status: 429 }));
        assert_eq!(wire().unpack(&mut sent(&[255; 24])).unwrap().data_range, 8..32);
    }
}
