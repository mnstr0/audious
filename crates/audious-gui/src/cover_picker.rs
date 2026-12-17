//! The eyedropper popup: the playing track's cover, shown large, with a magnifying circle that
//! follows the mouse so a single pixel can be picked. Clicking hands that pixel's colour to the
//! caller (the now-playing panel builds the Dynamic themes around it) and closes the popup.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
	App, AppContext, BorderStyle, Bounds, Context, CursorStyle, Hsla, ImageSource,
	InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
	Pixels, Point, Render, RenderImage, StatefulInteractiveElement, Styled, Window, canvas, div,
	fill, img, point, prelude::FluentBuilder, px, quad, size, transparent_black,
};

use crate::cover;
use crate::ui::overlay::CloseDialog;
use crate::ui::{ActiveTheme, BASE_REM_PX, WindowExt, h_flex, rems_from_px, scaled_px, v_flex};

/// How many of the cover's pixels the magnifier shows across (odd, so one sits in the middle).
const LOUPE_PIXELS: u32 = 15;
/// How wide each magnified pixel is drawn, in pixels at normal interface size.
const LOUPE_CELL: f32 = 8.0;
/// The magnified pixels are drawn in strips this tall (in pixels at normal size), each cut to
/// the circle, so the circle's edge is smooth. GPUI can only cut drawing to rectangles.
const LOUPE_STRIP: f32 = 2.0;
/// The longest side the cover is shown at in the popup, in pixels at normal size, when the
/// window has room (see [`fitted_side`]).
const PICKER_COVER: f32 = 880.0;
/// The cover is never shown smaller than this, however small the window (the popup scrolls).
const PICKER_SMALLEST_COVER: f32 = 240.0;
/// The window height the popup needs besides the cover (title, colour line under the cover,
/// padding, and a gap to the window's edges), in pixels at normal size.
const PICKER_HEIGHT_ROOM: f32 = 180.0;
/// The share of the window's width a popup may take (as in `ui/overlay.rs`).
const PICKER_WIDTH_SHARE: f32 = 0.95;
/// The popup's width beyond the cover's: its padding on both sides.
const PICKER_MARGIN: f32 = 48.0;
/// The popup is never narrower than this (for very tall, thin covers), so the line under the
/// cover fits.
const PICKER_MIN_WIDTH: f32 = 360.0;

/// What runs when a colour is picked, with the colour as `0xRRGGBB`.
type PickHandler = Rc<dyn Fn(u32, &mut Window, &mut App)>;

/// The popup's contents (see [`open`]).
struct CoverPicker {
	/// The cover, largest copy first (see [`cover::with_smaller_copies`]). The largest is
	/// the one whose pixels are picked; a copy close to the shown size is drawn.
	copies: Vec<Arc<RenderImage>>,
	/// Where the cover is on screen, measured as it is drawn.
	bounds: Bounds<Pixels>,
	/// The mouse position (in window coordinates) and the cover pixel under it, while the
	/// mouse is over the cover.
	pointer: Option<(Point<Pixels>, (u32, u32))>,
	on_pick: PickHandler,
}

/// Open the eyedropper popup on the cover `copies` (largest first). Clicking a pixel runs
/// `on_pick` with its colour (`0xRRGGBB`) and closes the popup; Esc or a click outside closes
/// it without picking.
pub fn open(
	copies: Vec<Arc<RenderImage>>,
	on_pick: impl Fn(u32, &mut Window, &mut App) + 'static,
	window: &mut Window,
	cx: &mut App,
) {
	let Some(cover_size) = copies.first().map(|full| image_size(full)) else {
		return;
	};
	let picker = cx.new(|_| CoverPicker {
		copies,
		bounds: Bounds::default(),
		pointer: None,
		on_pick: Rc::new(on_pick),
	});
	// Worked out each time the popup is drawn, so it follows the window being resized.
	window.open_dialog(cx, move |dialog, window, _| {
		let (width, _) = shown_size(cover_size, cover_side(window));
		let dialog_width = (width + PICKER_MARGIN).max(PICKER_MIN_WIDTH);
		dialog
			.title("Pick a colour from the cover")
			.w(scaled_px(dialog_width, window))
			.child(picker.clone())
	});
}

/// The width and height of `image` in pixels.
fn image_size(image: &RenderImage) -> (u32, u32) {
	let size = image.size(0);
	(u32::from(size.width), u32::from(size.height))
}

/// The longest side the cover is shown at in `window`, in pixels at normal interface size
/// (see [`fitted_side`]).
fn cover_side(window: &Window) -> f32 {
	// How many screen pixels one pixel at normal size is, at the interface's magnification.
	let magnified = f32::from(window.rem_size()) / BASE_REM_PX;
	let viewport = window.viewport_size();
	fitted_side(
		f32::from(viewport.width) / magnified,
		f32::from(viewport.height) / magnified,
	)
}

/// The longest side the cover is shown at in a window `width` × `height` pixels (both at
/// normal interface size): [`PICKER_COVER`], or less if the popup wouldn't fit, but never
/// below [`PICKER_SMALLEST_COVER`].
fn fitted_side(width: f32, height: f32) -> f32 {
	let by_width = width * PICKER_WIDTH_SHARE - PICKER_MARGIN;
	let by_height = height - PICKER_HEIGHT_ROOM;
	PICKER_COVER
		.min(by_width)
		.min(by_height)
		.max(PICKER_SMALLEST_COVER)
}

/// How big a cover of `(width, height)` pixels is shown in the popup (at normal interface
/// size): its shape kept, its longer side `side`. Small covers are enlarged too, so their
/// pixels are easier to aim at.
fn shown_size((width, height): (u32, u32), side: f32) -> (f32, f32) {
	let longest = width.max(height).max(1) as f32;
	let scale = side / longest;
	(width as f32 * scale, height as f32 * scale)
}

/// The pixel of an `image_size` image under `position`, when the image is drawn filling
/// `bounds`. Positions on the edge or just outside are moved to the nearest pixel.
fn pixel_at(position: Point<Pixels>, bounds: Bounds<Pixels>, image_size: (u32, u32)) -> (u32, u32) {
	let along = |offset: Pixels, length: Pixels, pixels: u32| {
		let fraction = f32::from(offset) / f32::from(length).max(1.0);
		let pixel = (fraction * pixels as f32).floor().max(0.0) as u32;
		pixel.min(pixels.saturating_sub(1))
	};
	(
		along(
			position.x - bounds.origin.x,
			bounds.size.width,
			image_size.0,
		),
		along(
			position.y - bounds.origin.y,
			bounds.size.height,
			image_size.1,
		),
	)
}

/// How far from the middle of a circle of `radius` its edge is, at `offset` above or below
/// the middle (0 beyond the circle).
fn circle_half_width(radius: f32, offset: f32) -> f32 {
	(radius * radius - offset * offset).max(0.0).sqrt()
}

impl CoverPicker {
	/// The mouse moved over the cover: magnify around the pixel now under it.
	fn hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
		let Some(full) = self.copies.first() else {
			return;
		};
		let pixel = pixel_at(position, self.bounds, image_size(full));
		self.pointer = Some((position, pixel));
		cx.notify();
	}

	/// The mouse left the cover: hide the magnifier.
	fn leave(&mut self, cx: &mut Context<Self>) {
		if self.pointer.take().is_some() {
			cx.notify();
		}
	}

	/// The cover was clicked at `position`: use that pixel's colour and close the popup.
	fn pick(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
		let Some(full) = self.copies.first() else {
			return;
		};
		let (x, y) = pixel_at(position, self.bounds, image_size(full));
		let Some(rgb) = cover::pixel_rgb(full, x, y) else {
			return;
		};
		(self.on_pick)(rgb, window, cx);
		window.dispatch_action(Box::new(CloseDialog), cx);
	}
}

impl Render for CoverPicker {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let Some(full) = self.copies.first().cloned() else {
			return div().into_any_element();
		};
		let (width, height) = shown_size(image_size(&full), cover_side(window));
		let box_pixels = scaled_px(width.max(height), window) * window.scale_factor();
		let shown = cover::for_box(&self.copies, f32::from(box_pixels)).cloned();
		let hovered = self
			.pointer
			.and_then(|(_, (x, y))| cover::pixel_rgb(&full, x, y));

		// An invisible layer over the cover: it records where the cover is on screen (so the
		// mouse position can be turned into a pixel) and draws the magnifier.
		let measure = cx.entity();
		let pointer = self.pointer;
		let empty = theme.background;
		let cell = f32::from(scaled_px(LOUPE_CELL, window));
		let strip = f32::from(scaled_px(LOUPE_STRIP, window));
		let layer = canvas(
			move |bounds, _, cx| measure.update(cx, |picker, _| picker.bounds = bounds),
			move |_, _, window, _| {
				if let Some((position, pixel)) = pointer {
					let loupe = Loupe {
						image: &full,
						pixel,
						cell,
						strip,
						empty,
					};
					loupe.paint(position, window);
				}
			},
		)
		// Pinned to the top-left corner: an absolute element without a position is put where
		// it would otherwise go, which here is below the cover.
		.absolute()
		.top_0()
		.left_0()
		.size_full();

		let readout = match hovered {
			Some(rgb) => h_flex()
				.gap_2()
				.child(
					div()
						.size(rems_from_px(16.))
						.rounded_sm()
						.border_1()
						.border_color(theme.border)
						.bg(gpui::rgb(rgb)),
				)
				.child(
					div()
						.font_family(theme.mono_font_family.clone())
						.child(format!("#{rgb:06X}")),
				)
				.child(
					div()
						.text_color(theme.muted_foreground)
						.child("Click to use this colour"),
				),
			None => h_flex().child(
				div()
					.text_color(theme.muted_foreground)
					.child("Point at the colour the Dynamic theme should be built around"),
			),
		};

		v_flex()
			.items_center()
			.gap_3()
			.child(
				div()
					.id("cover-picker-image")
					.relative()
					.w(rems_from_px(width))
					.h(rems_from_px(height))
					.cursor(CursorStyle::Crosshair)
					.when_some(shown, |d, image| {
						d.child(img(ImageSource::Render(image)).size_full())
					})
					.child(layer)
					.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
						this.hover(event.position, cx)
					}))
					.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
						if !hovered {
							this.leave(cx);
						}
					}))
					.on_mouse_down(
						MouseButton::Left,
						cx.listener(|this, event: &MouseDownEvent, window, cx| {
							this.pick(event.position, window, cx)
						}),
					),
			)
			.child(readout.text_sm().h(rems_from_px(20.)))
			.into_any_element()
	}
}

/// The magnifying circle: the cover's pixels around `pixel`, each drawn as a `cell`-wide
/// square, with the middle one (the one a click picks) outlined.
struct Loupe<'a> {
	/// The cover in full size.
	image: &'a RenderImage,
	/// The pixel in the middle.
	pixel: (u32, u32),
	/// How wide each magnified pixel is drawn, in pixels.
	cell: f32,
	/// The height of the strips the pixels are drawn in (see [`LOUPE_STRIP`]).
	strip: f32,
	/// The colour for spots beyond the cover's edge.
	empty: Hsla,
}

impl Loupe<'_> {
	/// Draw the magnifier centred on `centre` (the mouse position).
	fn paint(&self, centre: Point<Pixels>, window: &mut Window) {
		let side = LOUPE_PIXELS as f32 * self.cell;
		let radius = side / 2.0;
		let origin = centre - point(px(radius), px(radius));
		let middle = LOUPE_PIXELS / 2;

		// Strip by strip from the top, each cut to the circle's width at its height.
		let mut top = 0.0;
		while top < side {
			let height = self.strip.min(side - top);
			let half = circle_half_width(radius, top + height / 2.0 - radius);
			let (left, right) = (radius - half, radius + half);
			let row = ((top / self.cell) as u32).min(LOUPE_PIXELS - 1);
			for column in 0..LOUPE_PIXELS {
				let x0 = (column as f32 * self.cell).max(left);
				let x1 = ((column + 1) as f32 * self.cell).min(right);
				if x1 <= x0 {
					continue;
				}
				let colour = self.colour_at(column, row, middle);
				let bounds = Bounds::new(
					origin + point(px(x0), px(top)),
					size(px(x1 - x0), px(height)),
				);
				window.paint_quad(fill(bounds, colour));
			}
			top += height;
		}

		// The middle pixel's outline, black on light colours and white on dark ones.
		let picked = self.colour_at(middle, middle, middle);
		let mark = if picked.l > 0.5 {
			gpui::black()
		} else {
			gpui::white()
		};
		let middle_at =
			origin + point(px(middle as f32 * self.cell), px(middle as f32 * self.cell));
		window.paint_quad(quad(
			Bounds::new(middle_at, size(px(self.cell), px(self.cell))),
			px(0.),
			transparent_black(),
			px(1.5),
			mark,
			BorderStyle::Solid,
		));

		// A white ring with a thin dark edge, so it shows on any cover.
		let ring = Bounds::new(origin, size(px(side), px(side)));
		window.paint_quad(quad(
			ring,
			px(radius),
			transparent_black(),
			px(3.),
			gpui::white(),
			BorderStyle::Solid,
		));
		window.paint_quad(quad(
			ring.dilate(px(1.)),
			px(radius + 1.),
			transparent_black(),
			px(1.),
			gpui::black().opacity(0.5),
			BorderStyle::Solid,
		));
	}

	/// The colour of the magnifier's square at `column`, `row` (`middle` being the picked
	/// pixel's), or [`Self::empty`] past the cover's edge.
	fn colour_at(&self, column: u32, row: u32, middle: u32) -> Hsla {
		let x = (self.pixel.0 + column).checked_sub(middle);
		let y = (self.pixel.1 + row).checked_sub(middle);
		x.zip(y)
			.and_then(|(x, y)| cover::pixel_rgb(self.image, x, y))
			.map_or(self.empty, |rgb| gpui::rgb(rgb).into())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
		Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
	}

	#[test]
	fn the_cover_is_shown_at_one_size_keeping_its_shape() {
		let side = 500.0;
		assert_eq!(shown_size((1200, 1200), side), (500.0, 500.0));
		assert_eq!(shown_size((800, 400), side), (500.0, 250.0));
		assert_eq!(shown_size((100, 200), side), (250.0, 500.0));
		assert_eq!(
			shown_size((0, 0), side),
			(0.0, 0.0),
			"an empty image doesn't divide by zero"
		);
	}

	#[test]
	fn the_cover_is_big_but_fits_the_window() {
		assert_eq!(fitted_side(2560.0, 1440.0), PICKER_COVER, "room to spare");
		assert_eq!(
			fitted_side(1920.0, 900.0),
			900.0 - PICKER_HEIGHT_ROOM,
			"a short window"
		);
		assert_eq!(
			fitted_side(700.0, 1400.0),
			700.0 * PICKER_WIDTH_SHARE - PICKER_MARGIN,
			"a narrow window"
		);
		assert_eq!(
			fitted_side(200.0, 200.0),
			PICKER_SMALLEST_COVER,
			"a tiny window"
		);
	}

	#[test]
	fn the_mouse_position_picks_the_pixel_under_it() {
		// A 10 × 5 image drawn 100 × 50 pixels big at (20, 30): each image pixel is 10 wide.
		let at =
			|x: f32, y: f32| pixel_at(point(px(x), px(y)), bounds(20., 30., 100., 50.), (10, 5));
		assert_eq!(at(20., 30.), (0, 0), "top-left corner");
		assert_eq!(at(29.9, 39.9), (0, 0), "still the first pixel");
		assert_eq!(at(30., 40.), (1, 1));
		assert_eq!(at(119.9, 79.9), (9, 4), "bottom-right pixel");
		assert_eq!(at(125., 90.), (9, 4), "past the edge: the nearest pixel");
		assert_eq!(at(10., 10.), (0, 0), "before the edge: the nearest pixel");
	}

	#[test]
	fn the_circle_is_widest_in_the_middle() {
		assert_eq!(circle_half_width(10.0, 0.0), 10.0);
		assert_eq!(circle_half_width(10.0, 6.0), 8.0);
		assert_eq!(circle_half_width(10.0, -6.0), 8.0);
		assert_eq!(circle_half_width(10.0, 10.0), 0.0);
		assert_eq!(circle_half_width(10.0, 12.0), 0.0, "beyond the circle");
	}
}
