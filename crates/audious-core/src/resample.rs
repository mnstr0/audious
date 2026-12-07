//! Fixed-ratio resampling, used only when the device can't run at the file's native rate.

use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler as _};

use crate::error::{Error, Result};

/// Streaming interleaved `f32` resampler built on rubato's FFT resampler.
pub struct Resampler {
	inner: Fft<f32>,
	channels: usize,
	/// Input waiting for a full chunk.
	input: Vec<f32>,
	scratch: Vec<f32>,
	/// Output frames still to drop to compensate for the filter delay.
	skip_frames: usize,
	/// Real input frames received and output frames emitted, used to size the flush.
	frames_in: u64,
	frames_out: u64,
	pub from_rate: u32,
	pub to_rate: u32,
}

impl Resampler {
	pub fn new(from_rate: u32, to_rate: u32, channels: usize) -> Result<Self> {
		let inner = Fft::<f32>::new(
			from_rate as usize,
			to_rate as usize,
			1024,
			channels,
			FixedSync::Input,
		)
		.map_err(|e| Error::Resample(e.to_string()))?;
		let scratch = vec![0.0; inner.output_frames_max() * channels];
		let skip_frames = inner.output_delay();
		Ok(Self {
			inner,
			channels,
			input: Vec::new(),
			scratch,
			skip_frames,
			frames_in: 0,
			frames_out: 0,
			from_rate,
			to_rate,
		})
	}

	/// Feed interleaved input; append any produced output to `out`.
	pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<()> {
		self.input.extend_from_slice(input);
		let ch = self.channels;
		self.frames_in += (input.len() / ch) as u64;
		let mut consumed = 0;
		loop {
			let need = self.inner.input_frames_next();
			let available = (self.input.len() - consumed) / ch;
			if available < need {
				break;
			}
			let slice = &self.input[consumed..consumed + need * ch];
			let (n_in, n_out) = run(&mut self.inner, &mut self.scratch, ch, slice, need)?;
			consumed += n_in * ch;
			self.emit(n_out, out);
		}
		self.input.drain(..consumed);
		Ok(())
	}

	/// Push out everything still buffered, including the filter tail (end of stream).
	pub fn flush(&mut self, out: &mut Vec<f32>) -> Result<()> {
		let ch = self.channels;
		let ratio = self.to_rate as f64 / self.from_rate as f64;
		let expected = (self.frames_in as f64 * ratio).round() as u64;
		// Feed silence until the real signal has fully come out of the filter.
		let mut guard = 0;
		while self.frames_out < expected && guard < 64 {
			let need = self.inner.input_frames_next();
			let have = self.input.len() / ch;
			self.input.resize(have.max(need) * ch, 0.0);
			let input = std::mem::take(&mut self.input);
			let (n_in, n_out) = run(&mut self.inner, &mut self.scratch, ch, &input, need)?;
			self.input = input[n_in * ch..].to_vec();
			let keep = n_out.min((expected - self.frames_out) as usize + self.skip_frames);
			self.emit(keep, out);
			guard += 1;
		}
		self.input.clear();
		Ok(())
	}

	/// Output frames still inside the resampler: audio fed in that hasn't come out yet. When
	/// one track flows into the next without a flush, this much of the old track is still to
	/// play before the new one starts.
	pub fn pending_output_frames(&self) -> u64 {
		let ratio = self.to_rate as f64 / self.from_rate as f64;
		let expected = (self.frames_in as f64 * ratio).round() as u64;
		expected.saturating_sub(self.frames_out)
	}

	/// Drop buffered state (after a seek).
	pub fn reset(&mut self) {
		self.inner.reset();
		self.input.clear();
		self.skip_frames = self.inner.output_delay();
		self.frames_in = 0;
		self.frames_out = 0;
	}

	fn emit(&mut self, n_out: usize, out: &mut Vec<f32>) {
		let skip = self.skip_frames.min(n_out);
		self.skip_frames -= skip;
		self.frames_out += (n_out - skip) as u64;
		out.extend_from_slice(&self.scratch[skip * self.channels..n_out * self.channels]);
	}
}

fn run(
	inner: &mut Fft<f32>,
	scratch: &mut [f32],
	ch: usize,
	input: &[f32],
	frames: usize,
) -> Result<(usize, usize)> {
	let in_adapter =
		InterleavedSlice::new(input, ch, frames).map_err(|e| Error::Resample(e.to_string()))?;
	let out_frames = scratch.len() / ch;
	let mut out_adapter = InterleavedSlice::new_mut(scratch, ch, out_frames)
		.map_err(|e| Error::Resample(e.to_string()))?;
	inner
		.process_into_buffer(&in_adapter, &mut out_adapter, Some(&Indexing::new()))
		.map_err(|e| Error::Resample(e.to_string()))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn output_length_matches_ratio() {
		let channels = 2;
		let frames_in = 44_100;
		let input: Vec<f32> = (0..frames_in * channels)
			.map(|i| ((i / channels) as f32 * 0.01).sin() * 0.5)
			.collect();
		let mut r = Resampler::new(44_100, 48_000, channels).unwrap();
		let mut out = Vec::new();
		for chunk in input.chunks(4096) {
			r.process(chunk, &mut out).unwrap();
		}
		r.flush(&mut out).unwrap();
		let frames_out = out.len() / channels;
		let expected = 48_000;
		assert!(
			frames_out.abs_diff(expected) <= 1,
			"got {frames_out} frames, expected ~{expected}"
		);
	}
	/// A 440 Hz sine at 44.1 kHz, `frames` long, starting at frame `start` (mono).
	fn sine(start: usize, frames: usize) -> Vec<f32> {
		(start..start + frames)
			.map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * 0.5)
			.collect()
	}

	/// The largest jump between neighbouring output samples, skipping the start-up ramp.
	fn largest_jump(out: &[f32]) -> f32 {
		out.windows(2)
			.skip(4096)
			.map(|w| (w[1] - w[0]).abs())
			.fold(0.0, f32::max)
	}

	#[test]
	fn running_straight_through_two_tracks_has_no_click() {
		// Two "tracks" that continue one waveform, as gapless albums do.
		let (a, b) = (sine(0, 30_000), sine(30_000, 30_000));
		let mut r = Resampler::new(44_100, 48_000, 1).unwrap();
		let mut out = Vec::new();
		r.process(&a, &mut out).unwrap();
		r.process(&b, &mut out).unwrap();
		// A 440 Hz sine at 0.5 amplitude never moves more than ~0.03 per 48 kHz sample.
		assert!(largest_jump(&out) < 0.05, "jump {}", largest_jump(&out));
	}

	#[test]
	fn flushing_and_resetting_between_tracks_clicks() {
		// What the engine used to do at every track change: the join breaks the waveform.
		let (a, b) = (sine(0, 30_000), sine(30_000, 30_000));
		let mut r = Resampler::new(44_100, 48_000, 1).unwrap();
		let mut out = Vec::new();
		r.process(&a, &mut out).unwrap();
		r.flush(&mut out).unwrap();
		r.reset();
		r.process(&b, &mut out).unwrap();
		assert!(largest_jump(&out) > 0.05, "jump {}", largest_jump(&out));
	}

	#[test]
	fn pending_output_counts_audio_still_inside() {
		let mut r = Resampler::new(44_100, 48_000, 1).unwrap();
		let mut out = Vec::new();
		r.process(&sine(0, 10_000), &mut out).unwrap();
		assert!(
			r.pending_output_frames() > 0,
			"some audio is still in the filter"
		);
		r.flush(&mut out).unwrap();
		assert_eq!(r.pending_output_frames(), 0);
		let expected = (10_000.0f64 * 48_000.0 / 44_100.0).round() as u64;
		assert!((out.len() as u64).abs_diff(expected) <= 1);
	}
}
