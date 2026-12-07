//! A shorthand for changing the app state from a view.

use gpui::{App, Entity};

use crate::state::AppState;

/// Change the app state with `f`, then redraw every view that shows it. Returns what `f`
/// returns.
pub fn update_state<R>(
	state: &Entity<AppState>,
	cx: &mut App,
	f: impl FnOnce(&mut AppState) -> R,
) -> R {
	state.update(cx, |s, cx| {
		let result = f(s);
		cx.notify();
		result
	})
}
