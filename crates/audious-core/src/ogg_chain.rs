//! Chained Ogg files: several complete recordings joined end to end in one file, as some radio
//! recorders and live streams make them.
//!
//! Each recording (a "link" of the chain) has its own headers and starts its clock afresh, so
//! symphonia stops at the end of the first. [`find_links`] works out where each one starts, and
//! [`SharedSource::section`] makes one look like a file of its own. The decoder then plays them
//! one after the other.

use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use symphonia::core::io::MediaSource;

/// The largest an Ogg page (the blocks an Ogg file is made of) can be.
const MAX_PAGE: u64 = 65_307;
/// The largest the header of a page can be.
const MAX_PAGE_HEADER: u64 = 282;

/// The header of an Ogg page.
struct Page {
	/// Where in the file it starts.
	at: u64,
	/// Length in bytes, header included.
	len: u64,
	/// Which stream the page belongs to. Every link has numbers of its own.
	serial: u32,
	/// Whether this is the first page of its stream.
	is_first: bool,
}

impl Page {
	/// Read the header that `bytes` start with, if they do. `at` is where they are in the file.
	fn parse(bytes: &[u8], at: u64) -> Option<Self> {
		// "OggS", a version that is always 0, then three on/off flags.
		if !bytes.starts_with(b"OggS\0") || *bytes.get(5)? > 0b111 {
			return None;
		}
		let serial = bytes.get(14..18)?.try_into().ok()?;
		let pieces = usize::from(*bytes.get(26)?);
		let piece_lengths = bytes.get(27..27 + pieces)?;
		let content: u64 = piece_lengths.iter().map(|&len| u64::from(len)).sum();
		Some(Self {
			at,
			len: 27 + pieces as u64 + content,
			serial: u32::from_le_bytes(serial),
			is_first: bytes[5] & 0b10 != 0,
		})
	}
}

/// Where each link of the chained Ogg file `source` is, in bytes. Empty if it is an ordinary
/// file: not Ogg at all, or a single recording. That is quick to tell, from the start and the
/// end of the file. Leaves `source` at its start.
pub(crate) fn find_links(source: &mut dyn MediaSource) -> io::Result<Vec<Range<u64>>> {
	let links = match source.byte_len() {
		Some(len) if source.is_seekable() => split(source, len)?,
		_ => Vec::new(),
	};
	if source.is_seekable() {
		source.seek(SeekFrom::Start(0))?;
	}
	Ok(links)
}

fn split(source: &mut dyn MediaSource, len: u64) -> io::Result<Vec<Range<u64>>> {
	let mut links = Vec::new();
	if page_at(source, 0)?.is_none() {
		return Ok(links);
	}
	let Some(last_page) = last_page(source, len)? else {
		return Ok(links);
	};
	let mut start = 0;
	loop {
		let serials = first_serials(source, start)?;
		if serials.contains(&last_page.serial) {
			break;
		}
		match end_of_link(source, start, &serials, last_page.at)? {
			Some(end) => {
				links.push(start..end);
				start = end;
			}
			// Stray pages rather than a new recording. Leave the rest in one piece.
			None => break,
		}
	}
	if !links.is_empty() {
		links.push(start..len);
	}
	Ok(links)
}

/// The numbers of the streams in the link that starts at `start`. There is more than one if it
/// has video or subtitles too; the first pages of all of them come before anything else.
fn first_serials(source: &mut dyn MediaSource, start: u64) -> io::Result<Vec<u32>> {
	let mut serials = Vec::new();
	let mut at = start;
	while let Some(page) = page_at(source, at)?.filter(|page| page.is_first) {
		serials.push(page.serial);
		at += page.len;
	}
	Ok(serials)
}

/// Where the link at `start`, made up of the streams `serials`, ends and the next one starts.
/// The page at `beyond` is known to belong to a later link. Halves the distance until it is
/// close, so that a long file isn't read from start to end.
fn end_of_link(
	source: &mut dyn MediaSource,
	start: u64,
	serials: &[u32],
	beyond: u64,
) -> io::Result<Option<u64>> {
	// The page at `inside` is in the link, and no page at or after `outside` is.
	let (mut inside, mut outside) = (start, beyond);
	while outside - inside > 2 * MAX_PAGE {
		let middle = inside + (outside - inside) / 2;
		match next_page(source, middle)? {
			Some(page) if page.at < outside && serials.contains(&page.serial) => inside = page.at,
			_ => outside = middle,
		}
	}
	// Then go page by page.
	let mut at = inside;
	while at <= beyond {
		// If a page is damaged, carry on from the next good one.
		let page = match page_at(source, at)? {
			Some(page) => page,
			None => match next_page(source, at + 1)? {
				Some(page) => page,
				None => return Ok(None),
			},
		};
		if !serials.contains(&page.serial) {
			return Ok(page.is_first.then_some(page.at));
		}
		at = page.at + page.len;
	}
	Ok(None)
}

/// The page that starts exactly at `at`.
fn page_at(source: &mut dyn MediaSource, at: u64) -> io::Result<Option<Page>> {
	Ok(Page::parse(&read_at(source, at, MAX_PAGE_HEADER)?, at))
}

/// The first page that starts at `from` or after it.
fn next_page(source: &mut dyn MediaSource, from: u64) -> io::Result<Option<Page>> {
	let bytes = read_at(source, from, MAX_PAGE + MAX_PAGE_HEADER)?;
	Ok((0..bytes.len()).find_map(|i| Page::parse(&bytes[i..], from + i as u64)))
}

/// The last page of a file `len` bytes long.
fn last_page(source: &mut dyn MediaSource, len: u64) -> io::Result<Option<Page>> {
	let from = len.saturating_sub(MAX_PAGE);
	let bytes = read_at(source, from, MAX_PAGE)?;
	let mut starts = (0..bytes.len()).rev();
	Ok(starts.find_map(|i| Page::parse(&bytes[i..], from + i as u64)))
}

/// Up to `len` bytes from `at`; fewer at the end of the file.
fn read_at(source: &mut dyn MediaSource, at: u64, len: u64) -> io::Result<Vec<u8>> {
	source.seek(SeekFrom::Start(at))?;
	let mut bytes = Vec::new();
	source.take(len).read_to_end(&mut bytes)?;
	Ok(bytes)
}

/// A file that several [`Section`]s read from. `Arc` lets them share it, and `Mutex` lets only
/// one use it at a time.
#[derive(Clone)]
pub(crate) struct SharedSource(Arc<Mutex<Box<dyn MediaSource>>>);

impl SharedSource {
	pub(crate) fn new(source: Box<dyn MediaSource>) -> Self {
		Self(Arc::new(Mutex::new(source)))
	}

	/// The bytes in `range`, as if they were a file of their own.
	pub(crate) fn section(&self, range: Range<u64>) -> Section {
		Section {
			source: self.clone(),
			range,
			pos: 0,
		}
	}
}

/// Part of a file, read as if it were a whole one.
pub(crate) struct Section {
	source: SharedSource,
	range: Range<u64>,
	/// Where the next read starts, counted from the start of the section.
	pos: u64,
}

impl Section {
	fn len(&self) -> u64 {
		self.range.end - self.range.start
	}
}

impl Read for Section {
	fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
		let left = self.len().saturating_sub(self.pos);
		let wanted = usize::try_from(left).map_or(buf.len(), |left| left.min(buf.len()));
		if wanted == 0 {
			return Ok(0);
		}
		// A lock is "poisoned" if a thread crashed while holding it. There is nothing here that
		// could be left half done: every read starts with a seek.
		let mut source = self.source.0.lock().unwrap_or_else(PoisonError::into_inner);
		source.seek(SeekFrom::Start(self.range.start + self.pos))?;
		let n = source.read(&mut buf[..wanted])?;
		self.pos += n as u64;
		Ok(n)
	}
}

impl Seek for Section {
	fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
		let pos = match to {
			SeekFrom::Start(pos) => Some(pos),
			SeekFrom::Current(by) => self.pos.checked_add_signed(by),
			SeekFrom::End(by) => self.len().checked_add_signed(by),
		};
		self.pos = pos.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
		Ok(self.pos)
	}
}

impl MediaSource for Section {
	fn is_seekable(&self) -> bool {
		true
	}

	fn byte_len(&self) -> Option<u64> {
		Some(self.len())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Cursor;

	const FIRST: u8 = 0b10;

	/// A page with `content` bytes in it.
	fn page(serial: u32, flags: u8, content: usize) -> Vec<u8> {
		let mut page = b"OggS\0".to_vec();
		page.push(flags);
		page.extend([0; 8]);
		page.extend(serial.to_le_bytes());
		page.extend([0; 8]);
		page.push((content / 255 + 1) as u8);
		page.extend(vec![255; content / 255]);
		page.push((content % 255) as u8);
		page.extend(vec![7; content]);
		page
	}

	/// A recording of `pages` pages, with a stream for each of `serials`.
	fn recording(serials: &[u32], pages: usize) -> Vec<u8> {
		let mut bytes: Vec<u8> = serials.iter().flat_map(|&s| page(s, FIRST, 30)).collect();
		for (i, &serial) in (0..pages).zip(serials.iter().cycle()) {
			bytes.extend(page(serial, 0, 1 + i * 997 % 9_000));
		}
		bytes
	}

	fn links_of(bytes: &[u8]) -> Vec<Range<u64>> {
		let mut source = Cursor::new(bytes.to_vec());
		let links = find_links(&mut source).expect("read");
		assert_eq!(source.position(), 0, "back at the start");
		links
	}

	#[test]
	fn finds_every_link_of_any_length() {
		// Longer than the last page can be found in, and too short to be halved.
		let parts = [
			recording(&[1], 300),
			recording(&[2, 3], 2),
			recording(&[4], 1),
			recording(&[5, 6], 200),
			recording(&[7], 1),
		];
		let mut expected = Vec::new();
		let mut start = 0;
		for part in &parts {
			let end = start + part.len() as u64;
			expected.push(start..end);
			start = end;
		}
		assert_eq!(links_of(&parts.concat()), expected);
	}

	#[test]
	fn ordinary_files_have_no_links() {
		assert_eq!(links_of(b"RIFF, or anything else"), []);
		assert_eq!(links_of(b""), []);
		assert_eq!(links_of(&recording(&[1], 300)), []);
		assert_eq!(links_of(&recording(&[1, 2], 300)), []);
	}

	#[test]
	fn damage_does_not_look_like_a_new_recording() {
		// A page that belongs to nothing, at the end.
		let mut stray = recording(&[1], 100);
		stray.extend(page(9, 0, 50));
		assert_eq!(links_of(&stray), []);

		// A broken page just before the second recording.
		let mut first = recording(&[1], 100);
		first.extend(b"OggX and some rubbish");
		let second = recording(&[2], 100);
		let split = first.len() as u64;
		let end = split + second.len() as u64;
		assert_eq!(links_of(&[first, second].concat()), [0..split, split..end]);
	}

	#[test]
	fn a_section_reads_like_a_file_of_its_own() {
		let source = SharedSource::new(Box::new(Cursor::new(b"0123456789".to_vec())));
		let (mut a, mut b) = (source.section(0..4), source.section(4..9));
		assert_eq!(b.byte_len(), Some(5));
		let mut text = String::new();
		b.seek(SeekFrom::End(-2)).expect("seek");
		a.read_to_string(&mut text).expect("read");
		assert_eq!(text, "0123", "not moved by the seek in the other");
		b.read_to_string(&mut text).expect("read");
		assert_eq!(text, "012378");
		assert!(b.seek(SeekFrom::Current(-9)).is_err(), "before the start");
	}
}
