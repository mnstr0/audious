//! Reading numbers that are a few bits long, lowest bit of each byte first (WavPack, True Audio).

use symphonia::core::errors::{Error, Result};

/// Reads bits from a piece of a file that is already in memory.
#[derive(Default)]
pub(super) struct BitReader<'a> {
	bytes: &'a [u8],
	/// Bits taken from `bytes` but not handed out yet, the next one lowest.
	waiting: u64,
	/// How many bits `waiting` holds.
	count: u32,
}

impl<'a> BitReader<'a> {
	pub(super) fn new(bytes: &'a [u8]) -> Self {
		Self {
			bytes,
			waiting: 0,
			count: 0,
		}
	}

	/// Take in bytes until at least 32 bits are waiting, or the bytes run out.
	fn refill(&mut self) {
		while self.count <= 32 {
			let Some((&byte, rest)) = self.bytes.split_first() else {
				return;
			};
			self.waiting |= u64::from(byte) << self.count;
			self.count += 8;
			self.bytes = rest;
		}
	}

	fn drop_bits(&mut self, count: u32) {
		self.waiting >>= count;
		self.count -= count;
	}

	/// The next `count` bits (at most 32) as a number.
	pub(super) fn bits(&mut self, count: u32) -> Result<u32> {
		self.refill();
		if count > self.count.min(32) {
			return Err(OUT_OF_DATA);
		}
		let value = self.waiting & ((1 << count) - 1);
		self.drop_bits(count);
		Ok(value as u32)
	}

	pub(super) fn bit(&mut self) -> Result<bool> {
		Ok(self.bits(1)? != 0)
	}

	/// Count the 1 bits before the next 0, and go past that 0. Stops at `limit` ones, in which
	/// case there is no 0 to go past.
	pub(super) fn ones(&mut self, limit: u32) -> Result<u32> {
		let mut total = 0;
		loop {
			self.refill();
			if self.count == 0 {
				return Err(OUT_OF_DATA);
			}
			// Above `count` the bits of `waiting` are 0, so this never counts too many.
			let ones = self.waiting.trailing_ones();
			if total + ones >= limit {
				self.drop_bits(limit - total);
				return Ok(limit);
			}
			total += ones;
			if ones < self.count {
				self.drop_bits(ones + 1);
				return Ok(total);
			}
			self.drop_bits(ones);
		}
	}
}

const OUT_OF_DATA: Error = Error::DecodeError("the audio data ends too early");

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn takes_the_lowest_bits_first() {
		let mut bits = BitReader::new(&[0b1010_0110, 0xFF, 0x01]);
		assert_eq!(bits.bits(3).expect("bits"), 0b110);
		assert_eq!(bits.bits(5).expect("bits"), 0b10100);
		assert_eq!(bits.bits(12).expect("bits"), 0x1FF);
		assert!(bits.bits(5).is_err());
		assert_eq!(bits.bits(4).expect("bits"), 0);
	}

	#[test]
	fn counts_ones_across_bytes() {
		let mut bits = BitReader::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x07, 0x07]);
		assert_eq!(bits.ones(100).expect("ones"), 51);
		assert_eq!(bits.bits(4).expect("bits"), 0);
		assert_eq!(bits.ones(2).expect("ones"), 2);
		assert_eq!(bits.ones(2).expect("ones"), 1);
		assert_eq!(bits.ones(9).expect("ones"), 0);
	}
}
