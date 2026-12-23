//! The guesses Monkey's Audio makes about the next sample. What is stored is only how far off
//! they were, so making the same guesses gives the samples back.

/// The opposite of the sign: a guess that was too low makes the weights go the other way.
fn against(number: i64) -> i64 {
	-number.signum()
}

/// A guess from many samples (up to 1280), each with its own weight. After every guess all
/// weights move a little in the direction that would have been better.
#[derive(Clone)]
pub(super) struct LearningFilter {
	len: usize,
	/// How many bits of the weights are after the point.
	precision: u32,
	/// Before version 3.98 the weights moved differently.
	is_old: bool,
	weights: Vec<i16>,
	/// Earlier samples, and how far to move the weight of each. The last `len` before `position`
	/// count; there is room for more so that they rarely have to be moved to the front.
	samples: Vec<i16>,
	steps: Vec<i16>,
	position: usize,
	/// The recent average of how loud the samples are.
	average: i32,
}

/// How many samples fit before they have to be moved to the front.
const ROOM: usize = 4096;

impl LearningFilter {
	pub(super) fn new(len: usize, precision: u32, version: u16) -> Self {
		Self {
			len,
			precision,
			is_old: version < 3980,
			weights: vec![0; len],
			samples: vec![0; len + ROOM],
			steps: vec![0; len + ROOM],
			position: len,
			average: 0,
		}
	}

	pub(super) fn undo(&mut self, error: i32, calculator: &mut Calculator) -> i32 {
		if self.position == self.samples.len() {
			let last = self.position - self.len..self.position;
			self.samples.copy_within(last.clone(), 0);
			self.steps.copy_within(last, 0);
			self.position = self.len;
		}
		let window = self.position - self.len..self.position;
		let sum = weighted_sum(&self.weights, &self.samples[window.clone()]);
		move_weights(&mut self.weights, &self.steps[window], error);

		let sample = error.wrapping_add(calculator.round(sum, self.precision));
		self.samples[self.position] = sample.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
		let step = self.step_for(sample);
		self.steps[self.position] = step;
		// Older samples count less.
		let fading: &[usize] = if self.is_old { &[4, 8] } else { &[1, 2, 8] };
		for age in fading {
			self.steps[self.position - age] >>= 1;
		}
		self.position += 1;
		sample
	}

	/// How far to move the weight of `sample`: further if it is louder than most.
	fn step_for(&mut self, sample: i32) -> i16 {
		let size = if self.is_old {
			4
		} else {
			let loudness = i64::from(sample.unsigned_abs());
			let average = i64::from(self.average);
			self.average += ((loudness - average) as i32) / 16;
			8 << (u32::from(loudness > average * 3) + u32::from(loudness > average + average / 3))
		};
		against(sample.into()) as i16 * size
	}
}

/// Move the weights after a guess that was off by `error`.
fn move_weights(weights: &mut [i16], steps: &[i16], error: i32) {
	let pairs = weights.iter_mut().zip(steps);
	match error.signum() {
		1 => pairs.for_each(|(weight, step)| *weight = weight.wrapping_sub(*step)),
		-1 => pairs.for_each(|(weight, step)| *weight = weight.wrapping_add(*step)),
		_ => {}
	}
}

/// Some versions made a guess wrap around when it needed more than 32 bits, and others didn't.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Arithmetic {
	Wrapping,
	Exact,
}

/// Does the sums that depend on the [`Arithmetic`] a file was made with.
#[derive(Clone)]
pub(super) struct Calculator {
	pub(super) arithmetic: Arithmetic,
	/// Whether the two kinds of arithmetic gave different results at any point.
	pub(super) matters: bool,
}

impl Calculator {
	/// The guess from the weighted sum of a filter, which has `precision` bits after the point.
	fn round(&mut self, sum: i32, precision: u32) -> i32 {
		let half = 1 << (precision - 1);
		let exact = (i64::from(sum) + i64::from(half)) >> precision;
		let wrapping = sum.wrapping_add(half) >> precision;
		self.choose(exact, wrapping) as i32
	}

	/// The guess from the weighted sums of both channels.
	fn combine(&mut self, own: i64, other: i64) -> i64 {
		let exact = own.wrapping_add(other >> 1) >> 10;
		let wrapping = (own as i32).wrapping_add(other as i32 >> 1) >> 10;
		self.choose(exact, wrapping)
	}

	fn choose(&mut self, exact: i64, wrapping: i32) -> i64 {
		self.matters |= exact != i64::from(wrapping);
		match self.arithmetic {
			Arithmetic::Wrapping => wrapping.into(),
			Arithmetic::Exact => exact,
		}
	}
}

/// The sum of all samples, each times its weight. Always wraps around at 32 bits.
fn weighted_sum(weights: &[i16], samples: &[i16]) -> i32 {
	let products = weights.iter().zip(samples);
	products.fold(0, |sum: i32, (&weight, &sample)| {
		sum.wrapping_add(i32::from(weight) * i32::from(sample))
	})
}

/// The last step: a guess from the last few samples of the channel, and of the other one.
#[derive(Clone)]
pub(super) struct Predictor {
	/// Before version 3.95 only the channel itself was looked at.
	is_old: bool,
	channels: [ChannelPredictor; 2],
}

#[derive(Clone)]
struct ChannelPredictor {
	/// The last sample before and after the final smoothing.
	last: i64,
	smoothed: i64,
	/// The last sample of the other channel that was used here.
	last_other: i64,
	/// The last sample, and how it changed at the last three.
	own: [i64; 4],
	own_weights: [i64; 4],
	/// The same for the other channel, with one more.
	other: [i64; 5],
	other_weights: [i64; 5],
}

/// Add `newest` to a list of how the samples changed. The first entry is the last sample itself.
fn remember<const N: usize>(changes: &mut [i64; N], newest: i64) {
	let change = newest.wrapping_sub(changes[0]);
	changes.copy_within(1..N - 1, 2);
	changes[1] = change;
	changes[0] = newest;
}

fn sum_of_products(a: &[i64], b: &[i64]) -> i64 {
	let products = a.iter().zip(b);
	products.fold(0, |sum, (&a, &b)| sum.wrapping_add(a.wrapping_mul(b)))
}

/// 31/32 of `number`, rounded down.
fn most_of(number: i64) -> i64 {
	number.wrapping_mul(31) >> 5
}

impl Predictor {
	pub(super) fn new(version: u16) -> Self {
		let channel = ChannelPredictor {
			last: 0,
			smoothed: 0,
			last_other: 0,
			own: [0; 4],
			own_weights: [360, 317, -109, 98],
			other: [0; 5],
			other_weights: [0; 5],
		};
		Self {
			is_old: version < 3950,
			channels: [channel.clone(), channel],
		}
	}

	pub(super) fn undo_mono(&mut self, error: i32, calculator: &mut Calculator) -> i32 {
		if self.is_old {
			self.channels[0].undo_old(error)
		} else {
			self.undo(0, error, 0, calculator)
		}
	}

	pub(super) fn undo_stereo(
		&mut self,
		[first, second]: [i32; 2],
		calculator: &mut Calculator,
	) -> [i32; 2] {
		if self.is_old {
			return [
				self.channels[0].undo_old(second),
				self.channels[1].undo_old(first),
			];
		}
		let first = self.undo(0, first, self.channels[1].smoothed, calculator);
		let second = self.undo(1, second, self.channels[0].smoothed, calculator);
		[first, second]
	}

	/// `other` is the last sample of the other channel, or 0 if there is none.
	fn undo(&mut self, channel: usize, error: i32, other: i64, calculator: &mut Calculator) -> i32 {
		let channel = &mut self.channels[channel];
		remember(&mut channel.own, channel.last);
		let new_other = other.wrapping_sub(most_of(channel.last_other));
		remember(&mut channel.other, new_other);
		channel.last_other = other;

		let own = sum_of_products(&channel.own, &channel.own_weights);
		let other = sum_of_products(&channel.other, &channel.other_weights);
		channel.last = i64::from(error).wrapping_add(calculator.combine(own, other));

		let direction = against(error.into());
		let own = channel.own_weights.iter_mut().zip(&channel.own);
		let other = channel.other_weights.iter_mut().zip(&channel.other);
		for (weight, &value) in own.chain(other) {
			*weight += against(value) * direction;
		}
		channel.smooth()
	}
}

impl ChannelPredictor {
	fn smooth(&mut self) -> i32 {
		self.smoothed = self.last.wrapping_add(most_of(self.smoothed));
		self.smoothed as i32
	}

	/// The simpler guess of versions before 3.95.
	fn undo_old(&mut self, error: i32) -> i32 {
		remember(&mut self.own, self.last);
		let guess = sum_of_products(&self.own, &self.own_weights) as i32 >> 9;
		self.last = i64::from(error.wrapping_add(guess));
		let direction = against(error.into());
		for (weight, &value) in self.own_weights.iter_mut().zip(&self.own) {
			*weight += if value < 0 { direction } else { -direction };
		}
		self.smooth()
	}
}
