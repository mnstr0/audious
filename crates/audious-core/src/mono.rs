//! Mono: plays the same sound on both channels by replacing each stereo frame with the average
//! of its left and right samples.
//!
//! The engine runs it on the output stream, after resampling, like the other effects. It only
//! works on stereo streams; any other channel count passes through untouched.

/// Replace each left/right pair in interleaved `samples` with the pair's average. Does nothing
/// unless `channels` is 2.
pub(crate) fn downmix(samples: &mut [f32], channels: usize) {
	if channels != 2 {
		return;
	}
	let (frames, _) = samples.as_chunks_mut::<2>();
	for [left, right] in frames {
		let middle = (*left + *right) / 2.0;
		*left = middle;
		*right = middle;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn both_channels_become_their_average() {
		let mut samples = [0.75, 0.25, -0.5, 0.5];
		downmix(&mut samples, 2);
		assert_eq!(samples, [0.5, 0.5, 0.0, 0.0]);
	}

	#[test]
	fn only_stereo_streams_are_touched() {
		for channels in [1, 6] {
			let mut samples = [0.8, 0.2, 0.4, 0.6, 0.1, 0.9];
			downmix(&mut samples, channels);
			assert_eq!(samples, [0.8, 0.2, 0.4, 0.6, 0.1, 0.9]);
		}
	}
}
