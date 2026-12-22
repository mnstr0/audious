//! Moving a setting smoothly from one value to another.
//!
//! Changing the sound in one jump puts a step in the waveform, which is heard as a click. The
//! effects glide over [`GLIDE_SECONDS`] instead.

/// How long a change of settings takes to glide in, in seconds.
pub(crate) const GLIDE_SECONDS: f64 = 0.04;

/// How far a glide has got when `t` (0 to 1) of its time has passed. It starts and ends gently.
pub(crate) fn ease(t: f32) -> f32 {
	t * t * (3.0 - 2.0 * t)
}

/// A number that glides to each new value it is given, one audio frame at a time.
#[derive(Debug, Clone)]
pub(crate) struct Glide {
	from: f32,
	target: f32,
	/// Frames of the glide already done, out of `frames`. Equal when nothing is moving.
	done: usize,
	frames: usize,
}

impl Glide {
	/// Rests at `value`, on a stream of `sample_rate` frames per second.
	pub(crate) fn new(value: f32, sample_rate: u32) -> Self {
		let frames = (f64::from(sample_rate) * GLIDE_SECONDS).round() as usize;
		Self {
			from: value,
			target: value,
			done: frames,
			frames,
		}
	}

	/// Glide to `target` from wherever the value is now.
	pub(crate) fn set(&mut self, target: f32) {
		if target != self.target {
			self.from = self.value();
			self.target = target;
			self.done = 0;
		}
	}

	/// The value it rests at, or is on its way to.
	pub(crate) fn target(&self) -> f32 {
		self.target
	}

	/// Whether it is still on its way.
	pub(crate) fn is_moving(&self) -> bool {
		self.done < self.frames
	}

	/// Go to the target at once.
	pub(crate) fn finish(&mut self) {
		self.done = self.frames;
	}

	/// The value for the next frame. The last one of a glide is exactly the target.
	pub(crate) fn next_frame(&mut self) -> f32 {
		self.done = (self.done + 1).min(self.frames);
		self.value()
	}

	fn value(&self) -> f32 {
		if self.is_moving() {
			let t = self.done as f32 / self.frames as f32;
			self.from + (self.target - self.from) * ease(t)
		} else {
			self.target
		}
	}
}

/// The sharpest corner in a waveform. A smooth tone has only gentle ones; a click is a sharp
/// one.
#[cfg(test)]
pub(crate) fn sharpest_corner(samples: &[f32]) -> f32 {
	samples
		.windows(3)
		.map(|w| (w[0] - 2.0 * w[1] + w[2]).abs())
		.fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn glides_in_small_steps_and_lands_exactly() {
		let mut glide = Glide::new(1.0, 1_000);
		assert!(!glide.is_moving());
		assert_eq!(glide.next_frame(), 1.0);

		glide.set(0.3);
		let values: Vec<f32> = (0..40).map(|_| glide.next_frame()).collect();
		assert!(values.is_sorted_by(|a, b| a > b), "{values:?}");
		assert!(values.windows(2).all(|w| w[0] - w[1] < 0.03));
		assert_eq!(values[39], 0.3);
		assert!(!glide.is_moving());
	}

	#[test]
	fn a_new_target_part_way_starts_from_where_it_is() {
		let mut glide = Glide::new(0.0, 1_000);
		glide.set(1.0);
		let mut last = 0.0;
		for _ in 0..20 {
			last = glide.next_frame();
		}
		glide.set(0.0);
		assert!((glide.next_frame() - last).abs() < 0.03);

		glide.finish();
		assert_eq!(glide.next_frame(), 0.0);
	}
}
