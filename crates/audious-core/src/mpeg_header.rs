//! Playing MP3s whose length header is wrong.
//!
//! An MP3 can start with a "Xing" header (called "Info" in some files): a silent frame that says
//! how many frames of audio follow. A few encoders leave that number at zero. Symphonia believes
//! it, so the whole track counts as padding after the end, and nothing is heard.
//!
//! [`hide_empty_header`] blanks out the name of such a header, so it reads as an ordinary silent
//! frame. Symphonia then estimates the length from the bitrate, as for any MP3 without a header,
//! which also lets the track be seeked in.

use std::io::{self, Read, Seek, SeekFrom};

use symphonia::core::io::{MediaSource, MediaSourceStream};

/// The names the header goes by.
const NAMES: [&[u8; 4]; 2] = [b"Xing", b"Info"];

/// How far into the audio to look for the header. It belongs in the very first frame, but some
/// files have a little padding before it.
const SEARCH_BYTES: u64 = 8 * 1024;

/// The same file from its start, with its header hidden if that says there are zero frames.
pub(crate) fn hide_empty_header(
	mut source: MediaSourceStream<'static>,
) -> io::Result<MediaSourceStream<'static>> {
	let start = audio_start(&mut source)?;
	source.seek(SeekFrom::Start(start))?;
	let mut head = Vec::new();
	source.by_ref().take(SEARCH_BYTES).read_to_end(&mut head)?;
	source.seek(SeekFrom::Start(0))?;
	let Some(at) = find_empty_header(&head) else {
		return Ok(source);
	};
	let hidden = HiddenName {
		source,
		pos: 0,
		name_at: start + at as u64,
	};
	Ok(MediaSourceStream::new(Box::new(hidden), Default::default()))
}

/// Where the audio starts: after any ID3v2 tags, which hold the title, the cover and so on.
fn audio_start(source: &mut (impl Read + Seek)) -> io::Result<u64> {
	let mut start = 0;
	loop {
		source.seek(SeekFrom::Start(start))?;
		let mut head = Vec::new();
		source.by_ref().take(10).read_to_end(&mut head)?;
		let [b'I', b'D', b'3', _, _, flags, size @ ..] = head.as_slice() else {
			return Ok(start);
		};
		// The size is stored 7 bits to a byte. It leaves out this 10-byte head, and a footer of
		// the same length if there is one.
		let size = size
			.iter()
			.fold(0, |size, &byte| size << 7 | u64::from(byte & 0x7F));
		let footer = if flags & 0x10 != 0 { 10 } else { 0 };
		start += 10 + size + footer;
	}
}

/// Where in `head` the name of a header starts that says there are zero frames of audio.
fn find_empty_header(head: &[u8]) -> Option<usize> {
	head.windows(12).position(|bytes| {
		// The name, then 32 on/off flags, then the number of frames if the last flag is on.
		let has_name = NAMES.iter().any(|name| bytes.starts_with(*name));
		has_name && bytes[7] & 1 != 0 && bytes[8..] == [0; 4]
	})
}

/// A file with the four bytes at `name_at` read as zeros.
struct HiddenName {
	source: MediaSourceStream<'static>,
	/// Where in the file the next read starts.
	pos: u64,
	name_at: u64,
}

impl Read for HiddenName {
	fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
		let n = self.source.read(buf)?;
		for (at, byte) in (self.pos..).zip(&mut buf[..n]) {
			if (self.name_at..self.name_at + 4).contains(&at) {
				*byte = 0;
			}
		}
		self.pos += n as u64;
		Ok(n)
	}
}

impl Seek for HiddenName {
	fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
		self.pos = self.source.seek(to)?;
		Ok(self.pos)
	}
}

impl MediaSource for HiddenName {
	fn is_seekable(&self) -> bool {
		self.source.is_seekable()
	}

	fn byte_len(&self) -> Option<u64> {
		self.source.byte_len()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Cursor;

	/// An ID3v2 tag with 200 bytes in it, then a frame holding a header that says `frames`.
	fn file(frames: u32) -> Vec<u8> {
		let mut bytes = b"ID3\x04\0\0\0\0\x01\x48".to_vec();
		bytes.extend([1; 200]);
		bytes.extend([0xFF, 0xFB, 0x90, 0x64, 0, 0]);
		bytes.extend(b"Xing\0\0\0\x01");
		bytes.extend(frames.to_be_bytes());
		bytes.extend([7; 50]);
		bytes
	}

	/// What `bytes` read as after [`hide_empty_header`], a few at a time.
	fn read_back(bytes: &[u8]) -> Vec<u8> {
		let source = Box::new(Cursor::new(bytes.to_vec()));
		let source = MediaSourceStream::new(source, Default::default());
		let mut source = hide_empty_header(source).expect("read");
		let mut out = Vec::new();
		let mut piece = [0; 7];
		loop {
			let n = source.read(&mut piece).expect("read");
			if n == 0 {
				return out;
			}
			out.extend(&piece[..n]);
		}
	}

	#[test]
	fn only_the_name_of_an_empty_header_is_hidden() {
		let bytes = file(0);
		let mut expected = bytes.clone();
		expected[216..220].fill(0);
		assert_eq!(read_back(&bytes), expected);
	}

	#[test]
	fn other_files_are_left_alone() {
		for bytes in [file(1000), b"ID3".to_vec(), Vec::new()] {
			assert_eq!(read_back(&bytes), bytes);
		}
	}

	#[test]
	fn the_name_stays_hidden_after_seeking_into_it() {
		let source = MediaSourceStream::new(Box::new(Cursor::new(file(0))), Default::default());
		let mut source = hide_empty_header(source).expect("read");
		source.seek(SeekFrom::Start(218)).expect("seek");
		let mut bytes = [9; 4];
		source.read_exact(&mut bytes).expect("read");
		assert_eq!(bytes, [0; 4], "two hidden bytes, then two of the flags");
	}
}
