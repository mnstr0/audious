//! The globe the Earth visualizer draws: the camera that looks at it, and the map's outlines
//! cut to the side the camera can see.
//!
//! **The Earth's shape.** The Earth isn't quite a ball: its spin makes it bulge at the equator
//! and flattens it at the poles, a shape called an *oblate spheroid*, about 43 km less from
//! pole to pole than across (see [`FLATTENING`]). That shape is a ball squashed along one
//! line, which keeps the sums simple: everything on the ground is kept on a round ball one
//! unit in radius, and [`project`] squashes it on its way to the screen. To tell what the
//! camera sees, the same trick is turned round: the ball stays round and the camera's place is
//! stretched to match (see [`Camera::round_at`]).
//!
//! **The far side.** The camera only sees the part of the globe facing it, a cap that ends at
//! the globe's visible edge (its *limb*). Outlines that wrap round the back are cut at that
//! edge, and their visible stretches joined along it (see [`outline_points`]).

use std::f32::consts::TAU;

use gpui::{FillOptions, FillRule, Path, PathBuilder, PathStyle, Pixels, Point, point, px};

/// How much shorter the Earth is from pole to pole than across the equator, as a share of its
/// width there (its *oblateness*): the real Earth's, one part in 298.257.
pub const FLATTENING: f32 = 1.0 / 298.257;

/// Where a hidden stretch of coastline runs along the globe's edge, points are added at least
/// this often (radians round the edge), so it follows the circle rather than cutting a chord.
const ARC_STEP: f32 = 0.03;
/// How many points the outline of the filled globe has (see [`disc_outline`]).
const DISC_POINTS: usize = 720;

/// A point or direction in 3D: `x` towards longitude 90 degrees east, `y` towards the north
/// pole, `z` towards longitude 0 (all on the equator for `x` and `z`).
pub type Vector = (f32, f32, f32);

pub fn dot(a: Vector, b: Vector) -> f32 {
	a.0 * b.0 + a.1 * b.1 + a.2 * b.2
}

pub fn cross(a: Vector, b: Vector) -> Vector {
	(
		a.1 * b.2 - a.2 * b.1,
		a.2 * b.0 - a.0 * b.2,
		a.0 * b.1 - a.1 * b.0,
	)
}

pub fn scaled(a: Vector, by: f32) -> Vector {
	(a.0 * by, a.1 * by, a.2 * by)
}

pub fn plus(a: Vector, b: Vector) -> Vector {
	(a.0 + b.0, a.1 + b.1, a.2 + b.2)
}

pub fn length(a: Vector) -> f32 {
	dot(a, a).sqrt()
}

/// `a` scaled to one unit long (or left alone if it has no length).
pub fn normalised(a: Vector) -> Vector {
	let l = length(a);
	if l > f32::EPSILON {
		scaled(a, 1.0 / l)
	} else {
		a
	}
}

/// The point on the globe's surface at `longitude` and `latitude` (radians).
pub fn surface(longitude: f32, latitude: f32) -> Vector {
	let (sin_lat, cos_lat) = latitude.sin_cos();
	let (sin_lon, cos_lon) = longitude.sin_cos();
	(cos_lat * sin_lon, sin_lat, cos_lat * cos_lon)
}

/// The point on the round globe (see [`FLATTENING`]) for the place at `longitude` and `latitude`
/// (radians) on a map.
///
/// A map's latitude is the angle the ground there faces, not the angle from the Earth's middle.
/// On a ball the two are the same, but the Earth's flattened poles make them differ by up to a
/// tenth of a degree, so the latitude is adjusted to land in the right place once squashed.
pub fn map_place(longitude: f32, latitude: f32) -> Vector {
	squashed_unit(surface(longitude, latitude))
}

/// `p` squashed from pole to pole like the Earth (see [`FLATTENING`]).
pub fn squashed(p: Vector) -> Vector {
	(p.0, p.1 * (1.0 - FLATTENING), p.2)
}

/// `p` stretched from pole to pole: the opposite of [`squashed`].
pub fn stretched(p: Vector) -> Vector {
	(p.0, p.1 / (1.0 - FLATTENING), p.2)
}

/// The direction of [`stretched`] `p` (one unit long).
///
/// For the sun's direction, this is where it is as the round globe sees it (see [`RoundView`]).
/// The flattened ground faces a slightly different way from the round globe's, and stretching the
/// sun's direction allows for that: the line where the sun is exactly on the horizon comes out
/// just right, and anywhere else how much the sun faces the ground is right to within 0.4%.
pub fn stretched_unit(p: Vector) -> Vector {
	normalised(stretched(p))
}

/// The direction of [`squashed`] `p` (one unit long).
fn squashed_unit(p: Vector) -> Vector {
	normalised(squashed(p))
}

/// The latitude (radians) of the point on the globe in direction `p`.
pub fn latitude_of(p: Vector) -> f32 {
	p.1.clamp(-1.0, 1.0).asin()
}

/// The longitude (radians) of the point on the globe in direction `p`.
pub fn longitude_of(p: Vector) -> f32 {
	p.0.atan2(p.2)
}

/// A stored place (whole hundredths of a degree, see [`crate::earth_land`]) in degrees.
pub fn degrees(hundredths: i16) -> f32 {
	f32::from(hundredths) / 100.0
}

/// Where the camera is and which way it looks (see [`crate::earth_shots`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aim {
	/// The camera's place, in Earth radii from the Earth's middle.
	pub at: Vector,
	/// Which way it looks, and which way is up in the picture (one unit long each, at right
	/// angles).
	pub forward: Vector,
	pub up: Vector,
	/// How much it zooms in: how many times further away something as wide as half the
	/// picture's shorter side is than it is wide.
	pub zoom: f32,
}

/// The camera: where it is, which way it looks, and how it turns 3D points into screen
/// positions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
	/// The camera's place, and the same as the round globe sees it.
	pub at: Vector,
	pub round_at: Vector,
	/// Which way is ahead, right and up in the picture (one unit long each).
	pub forward: Vector,
	pub right: Vector,
	pub up: Vector,
	/// How strongly points are enlarged (pixels per unit, one unit in front of the camera).
	pub focal: f32,
	/// The middle of the picture (pixels).
	pub centre_x: f32,
	pub centre_y: f32,
	/// How far the picture reaches from its middle, across and up (pixels).
	half_width: f32,
	half_height: f32,
	/// How the round globe sees the camera, for telling which side it sees.
	round: RoundView,
}

/// The cap of the round globe the camera sees.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RoundView {
	/// The direction from the globe's middle to the stretched camera (one unit long), and two
	/// more at right angles to it, for measuring angles round the globe's edge.
	eye: Vector,
	right: Vector,
	up: Vector,
	/// How far towards the camera a point must be (its [`dot`] with `eye`) to be on the visible
	/// side. It isn't 0, because from close by a camera sees a bit less than half a ball.
	horizon: f32,
}

/// How much longer than it is high (or the other way) a picture is before it counts as long,
/// and how strongly a long one zooms in: a thin strip would otherwise show a tiny globe.
const LONG_PICTURE: f32 = 2.0;
const LONG_ZOOM: f32 = 0.45;

impl Camera {
	/// The camera looking along `aim`, for a picture of the given place and size (pixels).
	pub fn new(aim: Aim, left: f32, top: f32, width: f32, height: f32) -> Self {
		let right = cross(aim.forward, aim.up);
		let round_at = stretched(aim.at);
		let eye = normalised(round_at);
		let round_right = normalised(plus(right, scaled(eye, -dot(right, eye))));
		let (short, long) = (width.min(height), width.max(height));
		let widened = (long / short / LONG_PICTURE).max(1.0).powf(LONG_ZOOM);
		Camera {
			at: aim.at,
			round_at,
			forward: aim.forward,
			right,
			up: aim.up,
			focal: aim.zoom * widened * short / 2.0,
			centre_x: left + width / 2.0,
			centre_y: top + height / 2.0,
			half_width: width / 2.0,
			half_height: height / 2.0,
			round: RoundView {
				eye,
				right: round_right,
				up: cross(eye, round_right),
				horizon: 1.0 / length(round_at),
			},
		}
	}

	/// How far `p`, a place on the round globe, is on the camera's side of its edge: below 0
	/// is hidden behind the globe, and it grows towards the point right under the camera.
	pub fn facing(&self, p: Vector) -> f32 {
		dot(p, self.round.eye) - self.round.horizon
	}

	/// The direction the camera sees at `(x, y)` on screen, for the round globe (not one unit
	/// long).
	pub fn ray(&self, x: f32, y: f32) -> Vector {
		stretched(self.true_ray(x, y))
	}

	/// The same in the real sky, before the round globe's stretch.
	pub fn true_ray(&self, x: f32, y: f32) -> Vector {
		let across = scaled(self.right, (x - self.centre_x) / self.focal);
		let upwards = scaled(self.up, (self.centre_y - y) / self.focal);
		plus(self.forward, plus(across, upwards))
	}

	/// How close a line of sight in `direction` comes to the middle of the round globe (Earth
	/// radii): below 1 it hits the globe. Looking away from the Earth, it is how far away the
	/// camera is.
	pub fn clearance(&self, direction: Vector) -> f32 {
		let direction = stretched_unit(direction);
		let along = dot(self.round_at, direction);
		if along >= 0.0 {
			return length(self.round_at);
		}
		(dot(self.round_at, self.round_at) - along * along)
			.max(0.0)
			.sqrt()
	}

	/// How far outside the picture `(x, y)` on screen is (pixels; 0 inside it).
	pub fn outside(&self, x: f32, y: f32) -> f32 {
		let across = ((x - self.centre_x).abs() - self.half_width).max(0.0);
		let up = ((y - self.centre_y).abs() - self.half_height).max(0.0);
		across.hypot(up)
	}

	/// How many pixels an angle of 1 (a radian) on the ground at `p` is, seen straight on.
	pub fn ground_scale(&self, p: Vector) -> f32 {
		let away = plus(squashed(p), scaled(self.at, -1.0));
		self.focal / dot(away, self.forward).max(0.01)
	}
}

/// Where the point `p` (on the round globe) appears on screen (pixels), once squashed to the
/// Earth's shape (see [`FLATTENING`]). Every place the camera can see is in front of it (see
/// `the_whole_visible_globe_is_ahead` in [`crate::earth_shots`]).
pub fn project(camera: Camera, p: Vector) -> (f32, f32) {
	let away = plus(squashed(p), scaled(camera.at, -1.0));
	let depth = dot(away, camera.forward).max(0.01);
	let x = camera.centre_x + camera.focal * dot(away, camera.right) / depth;
	let y = camera.centre_y - camera.focal * dot(away, camera.up) / depth;
	(x, y)
}

/// Where something infinitely far away in `direction` (a star, the sun, the Moon) appears on
/// screen (pixels), or `None` if it is behind the camera.
pub fn project_far(camera: Camera, direction: Vector) -> Option<(f32, f32)> {
	let ahead = dot(direction, camera.forward);
	if ahead <= 1e-3 {
		return None;
	}
	let x = camera.centre_x + camera.focal * dot(direction, camera.right) / ahead;
	let y = camera.centre_y - camera.focal * dot(direction, camera.up) / ahead;
	Some((x, y))
}

/// The point on the globe's visible edge in the same direction as `p`, seen from the camera:
/// where a hidden point is slid to, so hidden coastline runs along the edge.
pub fn limb_point(camera: Camera, p: Vector) -> Vector {
	// The part of `p` that is across the view, at right angles to the camera's direction.
	let view = camera.round;
	let across = plus(p, scaled(view.eye, -dot(p, view.eye)));
	let direction = if length(across) > 1e-4 {
		normalised(across)
	} else {
		view.right // straight behind the middle: any direction will do
	};
	let h = view.horizon;
	plus(scaled(view.eye, h), scaled(direction, (1.0 - h * h).sqrt()))
}

/// The angle of a point on the globe's edge round the picture (radians), for following the
/// edge between two hidden points.
fn limb_angle(camera: Camera, p: Vector) -> f32 {
	dot(p, camera.round.up).atan2(dot(p, camera.round.right))
}

/// The point on the globe's edge at `angle` round the picture (see [`limb_angle`]).
pub fn limb_at(camera: Camera, angle: f32) -> Vector {
	let view = camera.round;
	let h = view.horizon;
	let direction = plus(
		scaled(view.right, angle.cos()),
		scaled(view.up, angle.sin()),
	);
	plus(scaled(view.eye, h), scaled(direction, (1.0 - h * h).sqrt()))
}

/// A visible stretch of an outline: from where it comes into view over the globe's edge
/// (`enters`, an angle round the edge, see [`limb_angle`]) to where it goes out of view again
/// (`leaves`). `points` starts and ends with those two crossing points.
struct Stretch {
	points: Vec<Vector>,
	enters: f32,
	leaves: f32,
}

/// One outline of the map, placed on the globe. The camera moves round it, but the outline
/// itself never changes, so this is worked out once and kept (see `globe_map` in [`crate::earth`]).
pub struct Outline {
	/// Its points, on the globe's surface (one unit from the Earth's middle).
	points: Vec<Vector>,
	/// Which way round it goes (see [`goes_anticlockwise`]).
	anticlockwise: bool,
}

impl Outline {
	/// The outline `lon_lat` (flat longitude, latitude pairs in hundredths of a degree, see
	/// [`crate::earth_land`]), or `None` if it encloses nothing.
	///
	/// An outline that only runs out and back along a line (the map has a few such slivers)
	/// encloses nothing, and has no way round to keep its inside on the inside, so it is
	/// skipped: where the globe's edge cut it, it could otherwise be joined the long way round
	/// the edge and cover the whole globe for a moment.
	pub fn new(lon_lat: &[i16]) -> Option<Self> {
		let pairs = lon_lat.as_chunks::<2>().0;
		if signed_area(pairs) == 0.0 {
			return None;
		}
		Some(Self {
			points: pairs
				.iter()
				.map(|&[lon, lat]| map_place(degrees(lon).to_radians(), degrees(lat).to_radians()))
				.collect(),
			anticlockwise: goes_anticlockwise(pairs),
		})
	}
}

/// `outline` as seen by `camera`, cut to the side of the globe facing it, as one or more
/// shapes to fill. `None` if none of it is visible.
///
/// An outline that goes behind the globe is cut into visible stretches, joined along the
/// globe's edge. Two rules make the joins right:
/// - They go round the edge the same way round as the outline goes round its land (see
///   [`goes_anticlockwise`]), which keeps the land on the inside. The hidden part of an
///   outline can wrap right round the back of the globe (from East Asia, the Americas do), so
///   where it slides along the edge is no guide.
/// - Where a stretch leaves, the join runs to the nearest place round the edge (that way
///   round) where a stretch enters, which isn't always the next stretch along the outline. So
///   one outline can make several separate shapes: the visible bits of a continent whose coast
///   dips behind the globe here and there.
pub fn outline_points(camera: Camera, outline: &Outline) -> Option<Vec<Vec<Point<Pixels>>>> {
	let points = &outline.points;
	let anticlockwise = outline.anticlockwise;
	let h = camera.round.horizon;
	let eye = camera.round.eye;
	let shows = |p: Vector| dot(p, eye) >= h;
	if !points.iter().any(|&p| shows(p)) {
		return None;
	}
	let count = points.len();
	// Start just before the outline comes into view, so every stretch is walked whole. An
	// outline that never goes out of view is drawn as it is.
	let Some(start) = (0..count).find(|&i| !shows(points[i]) && shows(points[(i + 1) % count]))
	else {
		return Some(vec![projected(camera, points)]);
	};
	let mut stretches: Vec<Stretch> = Vec::new();
	let mut current: Option<Stretch> = None;
	for step in 0..count {
		let p = points[(start + step) % count];
		let next = points[(start + step + 1) % count];
		if shows(p)
			&& let Some(stretch) = current.as_mut()
		{
			stretch.points.push(p);
		}
		if shows(p) == shows(next) {
			continue;
		}
		// The outline crosses the edge between these two points: find where.
		let (here, there) = (dot(p, eye), dot(next, eye));
		let t = (h - here) / (there - here);
		let crossing = limb_point(camera, plus(scaled(p, 1.0 - t), scaled(next, t)));
		let angle = limb_angle(camera, crossing);
		if shows(p) {
			if let Some(mut stretch) = current.take() {
				stretch.points.push(crossing);
				stretch.leaves = angle;
				stretches.push(stretch);
			}
		} else {
			current = Some(Stretch {
				points: vec![crossing],
				enters: angle,
				leaves: angle,
			});
		}
	}
	// For each stretch, the one whose start is nearest round the edge from its end.
	let joins: Vec<usize> = stretches
		.iter()
		.map(|stretch| {
			(0..stretches.len())
				.min_by(|&a, &b| {
					let to_a = edge_turn(stretch.leaves, stretches[a].enters, anticlockwise);
					let to_b = edge_turn(stretch.leaves, stretches[b].enters, anticlockwise);
					to_a.abs().total_cmp(&to_b.abs())
				})
				.expect("an outline that goes out of view comes back into view")
		})
		.collect();
	let mut used = vec![false; stretches.len()];
	let mut shapes = Vec::new();
	for first in 0..stretches.len() {
		let mut shape: Vec<Vector> = Vec::new();
		let mut at = first;
		while !used[at] {
			used[at] = true;
			let stretch = &stretches[at];
			shape.extend(&stretch.points);
			let to = joins[at];
			along_edge(
				camera,
				stretch.leaves,
				stretches[to].enters,
				anticlockwise,
				&mut shape,
			);
			at = to;
		}
		if !shape.is_empty() {
			shapes.push(projected(camera, &shape));
		}
	}
	Some(shapes)
}

/// Where the points `points` on the globe appear on screen.
fn projected(camera: Camera, points: &[Vector]) -> Vec<Point<Pixels>> {
	points
		.iter()
		.map(|&p| {
			let (x, y) = project(camera, p);
			point(px(x), px(y))
		})
		.collect()
}

/// How far round the globe's edge (radians) it is from angle `from` to angle `to` (see
/// [`limb_angle`]), going anticlockwise on screen (a positive turn) or clockwise (negative).
fn edge_turn(from: f32, to: f32, anticlockwise: bool) -> f32 {
	if anticlockwise {
		(to - from).rem_euclid(TAU)
	} else {
		-(from - to).rem_euclid(TAU)
	}
}

/// Add points (to `seen`) along the globe's edge from angle `from` to angle `to` (see
/// [`limb_angle`]), about [`ARC_STEP`] apart, going anticlockwise on screen or clockwise.
fn along_edge(camera: Camera, from: f32, to: f32, anticlockwise: bool, seen: &mut Vec<Vector>) {
	let turn = edge_turn(from, to, anticlockwise);
	let steps = (turn.abs() / ARC_STEP) as usize;
	for step in 1..=steps {
		let angle = from + turn * step as f32 / (steps + 1) as f32;
		seen.push(limb_at(camera, angle));
	}
}

/// Whether the outline `pairs` (longitude, latitude) goes anticlockwise round the shape it
/// encloses on the flat map, with east to the right and north up (the same way round as it
/// looks on the globe from outside): its [`signed_area`] is positive.
fn goes_anticlockwise(pairs: &[[i16; 2]]) -> bool {
	signed_area(pairs) > 0.0
}

/// Twice the area the outline `pairs` (longitude, latitude) encloses on the flat map, by the
/// "shoelace" sum: positive if it goes anticlockwise, negative if clockwise, and exactly 0 for
/// an outline that only runs out and back along a line (whole numbers, so no rounding).
fn signed_area(pairs: &[[i16; 2]]) -> f64 {
	let mut twice_area = 0.0_f64;
	for (i, &[x1, y1]) in pairs.iter().enumerate() {
		let [x2, y2] = pairs[(i + 1) % pairs.len()];
		twice_area += f64::from(x1) * f64::from(y2) - f64::from(x2) * f64::from(y1);
	}
	twice_area
}

/// The whole globe's outline on screen.
pub fn disc_outline(camera: Camera) -> Vec<Point<Pixels>> {
	let edge: Vec<Vector> = (0..DISC_POINTS)
		.map(|k| limb_at(camera, TAU * k as f32 / DISC_POINTS as f32))
		.collect();
	projected(camera, &edge)
}

/// The visible shapes of all the `outlines` (see [`outline_points`]).
pub fn layer_shapes(camera: Camera, outlines: &[Outline]) -> Vec<Vec<Point<Pixels>>> {
	outlines
		.iter()
		.filter_map(|outline| outline_points(camera, outline))
		.flatten()
		.collect()
}

/// The filled shape inside `outlines` (several outlines make one shape, where an outline
/// inside another cuts a hole), or `None` if there is nothing to draw.
pub fn fill_path(outlines: &[&[Point<Pixels>]]) -> Option<Path> {
	fill_path_by(outlines, FillRule::EvenOdd)
}

/// Like [`fill_path`], with `fill_rule` saying which parts of overlapping outlines are filled.
pub fn fill_path_by(outlines: &[&[Point<Pixels>]], fill_rule: FillRule) -> Option<Path> {
	let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule }));
	let mut any = false;
	for outline in outlines {
		let Some((first, rest)) = outline.split_first() else {
			continue;
		};
		if rest.len() < 2 {
			continue;
		}
		path.move_to(*first);
		for p in rest {
			path.line_to(*p);
		}
		path.close();
		any = true;
	}
	if !any {
		return None;
	}
	path.build().ok()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::earth_land::{LAND, WATER};
	use crate::earth_shots::compass;

	/// A camera three Earth radii out over `longitude`, looking straight down.
	fn camera_at(longitude: f32) -> Camera {
		camera_over(surface(longitude, 0.3))
	}

	fn camera_over(place: Vector) -> Camera {
		let aim = Aim {
			at: scaled(place, 3.0),
			forward: scaled(place, -1.0),
			up: compass(place).1,
			zoom: 2.0,
		};
		Camera::new(aim, 0.0, 0.0, 800.0, 400.0)
	}

	fn close(a: Vector, b: Vector) -> bool {
		length(plus(a, scaled(b, -1.0))) < 1e-5
	}

	#[test]
	fn surface_points_lie_where_expected() {
		assert!(close(surface(0.0, 0.0), (0.0, 0.0, 1.0)));
		assert!(close(surface(TAU / 4.0, 0.0), (1.0, 0.0, 0.0)));
		assert!(close(surface(0.3, TAU / 4.0), (0.0, 1.0, 0.0)));
	}

	#[test]
	fn the_ground_under_the_camera_is_in_the_middle_with_north_up() {
		let c = camera_at(0.5);
		let (x, y) = project(c, c.round.eye);
		assert!((x - 400.0).abs() < 1e-2 && (y - 200.0).abs() < 1e-2);
		assert!(project(c, surface(0.7, 0.3)).0 > 400.0, "east is right");
		assert!(project(c, surface(0.5, 0.5)).1 < 200.0, "north is up");
	}

	#[test]
	fn a_place_on_screen_looks_back_at_the_same_ground() {
		let c = camera_at(-1.0);
		for (longitude, latitude) in [(-1.0, 0.3), (-0.6, 0.0), (-1.7, 0.8)] {
			let place = surface(longitude, latitude);
			assert!(c.facing(place) > 0.0);
			let (x, y) = project(c, place);
			let along = normalised(c.ray(x, y));
			let to_place = normalised(plus(place, scaled(c.round_at, -1.0)));
			assert!(length(plus(along, scaled(to_place, -1.0))) < 1e-4);
		}
	}

	#[test]
	fn the_globe_is_flattened_from_pole_to_pole_like_the_earth() {
		// From the side, far away: narrower from pole to pole by the Earth's own share.
		let far = |place: Vector, up: Vector| {
			let aim = Aim {
				at: scaled(place, 20.0),
				forward: scaled(place, -1.0),
				up,
				zoom: 18.0,
			};
			Camera::new(aim, 0.0, 0.0, 20_000.0, 20_000.0)
		};
		let radius_at = |c: Camera, angle: f32| {
			let (x, y) = project(c, limb_at(c, angle));
			(x - c.centre_x).hypot(y - c.centre_y)
		};
		for longitude in [0.0, 1.0, -2.0] {
			let c = far(surface(longitude, 0.0), (0.0, 1.0, 0.0));
			let (equator, pole) = (radius_at(c, 0.0), radius_at(c, TAU / 4.0));
			let flattening = (equator - pole) / equator;
			assert!((1.0 / flattening - 298.257).abs() < 1.0, "{flattening}");
		}
		// From over a pole it is a true circle.
		let c = far((0.0, 1.0, 0.0), (0.0, 0.0, -1.0));
		let first = radius_at(c, 0.0);
		for step in 1..8 {
			let radius = radius_at(c, step as f32 * TAU / 8.0);
			assert!((radius / first - 1.0).abs() < 1e-5, "{radius} and {first}");
		}
	}

	#[test]
	fn map_places_face_the_way_their_latitude_says() {
		for latitude in [-1.4, -0.8, 0.0, 0.3, 0.8, 1.2] {
			let p = map_place(0.7, latitude);
			assert!((length(p) - 1.0).abs() < 1e-6, "on the round globe");
			// The squashed globe's ground there points along the round globe's, stretched.
			let up = stretched_unit(p);
			assert!(close(up, surface(0.7, latitude)), "{latitude}");
		}
	}

	#[test]
	fn the_sun_lights_the_flattened_ground_the_right_way() {
		// The sun at midsummer, midwinter, an equinox and in between.
		for declination in [23.44_f32, -23.44, 0.0, 10.0] {
			let sun = surface(0.4, declination.to_radians());
			let sunlight = stretched_unit(sun);
			for i in 0..72 {
				for j in -17..=17 {
					let p = surface(i as f32 * TAU / 72.0, j as f32 * TAU / 72.0);
					let actual = dot(stretched_unit(p), sun);
					let used = dot(p, sunlight);
					assert!((used - actual).abs() <= 0.004 * actual.abs() + 1e-6);
				}
			}
			// Where the sun is exactly on the horizon, there is no error at all.
			let along = normalised(cross(sunlight, (0.0, 1.0, 0.0)));
			let across = cross(sunlight, along);
			for step in 0..36 {
				let (sin, cos) = (step as f32 * TAU / 36.0).sin_cos();
				let p = plus(scaled(along, cos), scaled(across, sin));
				assert!(dot(stretched_unit(p), sun).abs() < 1e-6);
			}
		}
	}

	#[test]
	fn the_edge_is_where_the_camera_just_grazes_the_ground() {
		// From every view, the line from the camera to an edge point runs along the ground
		// there: at right angles to the way the squashed ground faces.
		for (longitude, latitude) in [(0.0, 0.0), (0.8, 1.2), (-2.0, -0.7)] {
			let c = camera_over(surface(longitude, latitude));
			for step in 0..36 {
				let p = limb_at(c, step as f32 * TAU / 36.0);
				let up = stretched_unit(p);
				let to_camera = plus(c.at, scaled(squashed(p), -1.0));
				assert!(dot(up, to_camera).abs() < 1e-5);
			}
		}
	}

	#[test]
	fn edge_points_land_on_the_globes_edge() {
		let c = camera_at(1.0);
		for step in 0..36 {
			let p = limb_at(c, step as f32 * TAU / 36.0);
			assert!((length(p) - 1.0).abs() < 1e-5, "on the surface");
			assert!(c.facing(p).abs() < 1e-5, "on the visible edge");
			let (x, y) = project(c, p);
			let clearance = c.clearance(c.true_ray(x, y));
			assert!((clearance - 1.0).abs() < 1e-4, "{clearance}");
		}
	}

	#[test]
	fn hidden_points_slide_onto_the_edge() {
		let c = camera_at(0.0);
		let behind = surface(2.5, -0.4);
		assert!(dot(behind, c.round.eye) < c.round.horizon);
		let slid = limb_point(c, behind);
		assert!((dot(slid, c.round.eye) - c.round.horizon).abs() < 1e-5);
		assert!((length(slid) - 1.0).abs() < 1e-5);
		// Straight behind the middle still gives a point on the edge.
		let opposite = scaled(c.round.eye, -1.0);
		let slid = limb_point(c, opposite);
		assert!((dot(slid, c.round.eye) - c.round.horizon).abs() < 1e-5);
	}

	/// How `camera` sees the flat outline `lon_lat`: `None` if it encloses nothing or is hidden.
	fn seen(camera: Camera, lon_lat: &[i16]) -> Option<Vec<Vec<Point<Pixels>>>> {
		outline_points(camera, &Outline::new(lon_lat)?)
	}

	#[test]
	fn outlines_never_leave_the_globe() {
		for longitude in [0.0, 1.3, 2.9, -2.0] {
			let c = camera_at(longitude);
			let mut drawn = 0;
			for outline in LAND {
				let Some(points) = seen(c, outline) else {
					continue;
				};
				drawn += 1;
				for p in points.into_iter().flatten() {
					let (x, y) = (f32::from(p.x), f32::from(p.y));
					let share = c.clearance(c.true_ray(x, y));
					assert!(share <= 1.0 + 1e-4, "{share}");
				}
			}
			assert!(drawn > 0, "something is visible from {longitude}");
		}
	}

	/// Whether `(x, y)` is inside the filled outline `points` on screen, filled the way GPUI
	/// fills paths (a point is inside if a line from it crosses the outline an odd number of
	/// times).
	fn filled_at(points: &[Point<Pixels>], x: f32, y: f32) -> bool {
		let mut inside = false;
		for (i, a) in points.iter().enumerate() {
			let b = points[(i + 1) % points.len()];
			let (x1, y1, x2, y2) = (
				f32::from(a.x),
				f32::from(a.y),
				f32::from(b.x),
				f32::from(b.y),
			);
			if (y1 > y) != (y2 > y) && x < x1 + (y - y1) / (y2 - y1) * (x2 - x1) {
				inside = !inside;
			}
		}
		inside
	}

	/// Whether `(lon, lat)` (degrees) is inside the flat outline `lon_lat` (see
	/// [`crate::earth_land`]), treating longitude and latitude as a flat map, the way the map
	/// data is drawn. (Counts how many outline edges a line due east from the point crosses: an
	/// odd number means inside.)
	fn inside(lon_lat: &[i16], lon: f32, lat: f32) -> bool {
		let points = lon_lat.as_chunks::<2>().0;
		let mut inside = false;
		for (i, &[x1, y1]) in points.iter().enumerate() {
			let [x2, y2] = points[(i + 1) % points.len()];
			let (x1, y1, x2, y2) = (degrees(x1), degrees(y1), degrees(x2), degrees(y2));
			if (y1 > lat) != (y2 > lat) && lon < x1 + (lat - y1) / (y2 - y1) * (x2 - x1) {
				inside = !inside;
			}
		}
		inside
	}

	/// Whether the place at `(lon, lat)` (degrees) is land rather than sea.
	fn on_land(lon: f32, lat: f32) -> bool {
		LAND.iter().any(|o| inside(o, lon, lat)) && !WATER.iter().any(|o| inside(o, lon, lat))
	}

	#[test]
	fn land_is_drawn_where_the_map_has_land_from_every_side() {
		// Turn the camera right round. From each side, check places across the visible globe
		// are drawn as land exactly where the map says land is (allowing a few near coasts,
		// where the map's straight edges and the drawing's straight edges differ slightly).
		for turn in 0..180 {
			let c = camera_at(turn as f32 * TAU / 180.0);
			let outlines: Vec<Vec<Point<Pixels>>> =
				LAND.iter().filter_map(|o| seen(c, o)).flatten().collect();
			let (mut checked, mut wrong) = (0, 0);
			for lat in (-80..=80).step_by(8) {
				for lon in (-180..180).step_by(8) {
					let (lon, lat) = (lon as f32, lat as f32);
					let place = map_place(lon.to_radians(), lat.to_radians());
					if c.facing(place) < 0.15 || WATER.iter().any(|w| inside(w, lon, lat)) {
						continue;
					}
					let (x, y) = project(c, place);
					let drawn = outlines.iter().any(|o| filled_at(o, x, y));
					checked += 1;
					wrong += usize::from(drawn != on_land(lon, lat));
				}
			}
			assert!(
				wrong * 10 < checked,
				"from camera turn {turn}: {wrong} of {checked} places drawn wrongly"
			);
		}
	}

	#[test]
	fn outlines_know_which_way_round_they_go() {
		// A square walked east, north, west, south is anticlockwise; backwards, clockwise.
		let square = [[0, 0], [1000, 0], [1000, 1000], [0, 1000]];
		assert!(goes_anticlockwise(&square));
		let backwards: Vec<[i16; 2]> = square.iter().rev().copied().collect();
		assert!(!goes_anticlockwise(&backwards));
	}

	#[test]
	fn an_outline_entirely_behind_is_skipped() {
		// A small square around longitude 180 on the equator, seen from longitude 0.
		let square = [17900, -100, 17900, 100, -17900, 100, -17900, -100];
		assert!(seen(camera_at(0.0), &square).is_none());
		assert!(seen(camera_at(TAU / 2.0), &square).is_some());
	}

	#[test]
	fn an_outline_with_no_area_never_covers_the_globe() {
		// A snow "patch" that only runs out and back along 73.25° N. Seen from here, the
		// globe's edge cuts it where it turns back; it used to be joined the long way round
		// the edge and flash the whole globe white.
		let sliver: &[i16] = &[-7750, 7325, -7875, 7325, -8000, 7325, -7875, 7325];
		assert_eq!(signed_area(sliver.as_chunks::<2>().0), 0.0);
		let c = camera_at(-90f32.to_radians());
		assert!(sliver.as_chunks::<2>().0.iter().any(|&[lon, lat]| {
			let p = map_place(degrees(lon).to_radians(), degrees(lat).to_radians());
			dot(p, c.round.eye) >= c.round.horizon
		}));
		assert_eq!(seen(c, sliver), None);
	}

	#[test]
	fn hidden_stretches_follow_the_edge() {
		// A band of latitude half hidden: its hidden part is drawn along the edge, with no gap
		// between neighbouring points much bigger than one arc step.
		let c = camera_at(0.0);
		// Every 10 degrees round the world, along 5 degrees north, then back along 5 south.
		let longitudes: Vec<i16> = (-18000..=18000).step_by(1000).collect();
		let mut band = Vec::new();
		for &lon in &longitudes {
			band.extend([lon, 500]);
		}
		for &lon in longitudes.iter().rev() {
			band.extend([lon, -500]);
		}
		let shapes = seen(c, &band).expect("half of it faces the camera");
		assert_eq!(shapes.len(), 1, "one visible stretch makes one shape");
		let longest = shapes[0]
			.windows(2)
			.map(|w| {
				let (dx, dy) = (f32::from(w[1].x - w[0].x), f32::from(w[1].y - w[0].y));
				(dx * dx + dy * dy).sqrt()
			})
			.fold(0.0, f32::max);
		assert!(longest < 0.3 * c.focal / 3.0, "longest step {longest}");
	}

	#[test]
	fn far_things_ahead_are_drawn_and_behind_are_not() {
		let c = camera_at(0.0);
		// Straight past the globe, away from the camera: drawn in the middle.
		let (x, y) = project_far(c, c.forward).expect("ahead of the camera");
		assert!((x - c.centre_x).abs() < 1e-3 && (y - c.centre_y).abs() < 1e-3);
		assert!(c.clearance(c.forward) < 1.0, "hidden behind the globe");
		// Behind the camera: not drawn.
		assert!(project_far(c, scaled(c.forward, -1.0)).is_none());
	}
}
