//! The editing rules behind a one-line text field: the text, the cursor and the selection, and
//! how typing, deleting and moving change them.
//!
//! It knows nothing about windows or drawing, so all of it is unit-tested below.
//! [`super::text_input`] puts it on screen.
//!
//! Positions are *byte offsets* into the UTF-8 text and always sit on a character boundary.
//! Desktop input methods (for typing accented or Asian characters) count in UTF-16 units
//! instead, so there are converters for those.

use std::ops::Range;

/// The text, cursor and selection of a one-line field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextEdit {
	text: String,
	/// The selected range; empty means just a cursor at `selection.start`.
	selection: Range<usize>,
	/// True when the cursor is at the selection's start (the user selected leftwards).
	reversed: bool,
	/// Text an input method is still composing (shown underlined), if any.
	marked: Option<Range<usize>>,
}

impl TextEdit {
	/// The whole text.
	pub fn text(&self) -> &str {
		&self.text
	}

	/// Replace the whole text and put the cursor at the end.
	pub fn set_text(&mut self, text: &str) {
		self.text = text.replace('\n', " ");
		self.move_to(self.text.len());
		self.marked = None;
	}

	/// The selected range (empty when nothing is selected).
	pub fn selection(&self) -> Range<usize> {
		self.selection.clone()
	}

	/// Whether the cursor is at the start of the selection.
	pub fn reversed(&self) -> bool {
		self.reversed
	}

	/// The range being composed by an input method, if any.
	pub fn marked(&self) -> Option<Range<usize>> {
		self.marked.clone()
	}

	/// Forget the input method's composing range.
	pub fn unmark(&mut self) {
		self.marked = None;
	}

	/// Where the cursor is.
	pub fn cursor(&self) -> usize {
		if self.reversed {
			self.selection.start
		} else {
			self.selection.end
		}
	}

	/// The selected text.
	pub fn selected_text(&self) -> &str {
		&self.text[self.selection.clone()]
	}

	/// Put the cursor at `offset`, selecting nothing.
	pub fn move_to(&mut self, offset: usize) {
		let offset = offset.min(self.text.len());
		self.selection = offset..offset;
		self.reversed = false;
	}

	/// Extend the selection so the cursor ends at `offset`.
	pub fn select_to(&mut self, offset: usize) {
		let offset = offset.min(self.text.len());
		if self.reversed {
			self.selection.start = offset;
		} else {
			self.selection.end = offset;
		}
		if self.selection.end < self.selection.start {
			self.reversed = !self.reversed;
			self.selection = self.selection.end..self.selection.start;
		}
	}

	/// Select everything.
	pub fn select_all(&mut self) {
		self.selection = 0..self.text.len();
		self.reversed = false;
	}

	/// Left arrow: collapse a selection to its start, or move back one character.
	pub fn left(&mut self) {
		if self.selection.is_empty() {
			self.move_to(self.previous_char(self.cursor()));
		} else {
			self.move_to(self.selection.start);
		}
	}

	/// Right arrow: collapse a selection to its end, or move forward one character.
	pub fn right(&mut self) {
		if self.selection.is_empty() {
			self.move_to(self.next_char(self.cursor()));
		} else {
			self.move_to(self.selection.end);
		}
	}

	/// Ctrl+Left: to the start of the current or previous word.
	pub fn word_left(&mut self) {
		self.move_to(self.previous_word(self.cursor()));
	}

	/// Ctrl+Right: to the end of the current or next word.
	pub fn word_right(&mut self) {
		self.move_to(self.next_word(self.cursor()));
	}

	/// Shift+Left: extend the selection back one character.
	pub fn select_left(&mut self) {
		self.select_to(self.previous_char(self.cursor()));
	}

	/// Shift+Right: extend the selection forward one character.
	pub fn select_right(&mut self) {
		self.select_to(self.next_char(self.cursor()));
	}

	/// Ctrl+Shift+Left: extend the selection back one word.
	pub fn select_word_left(&mut self) {
		self.select_to(self.previous_word(self.cursor()));
	}

	/// Ctrl+Shift+Right: extend the selection forward one word.
	pub fn select_word_right(&mut self) {
		self.select_to(self.next_word(self.cursor()));
	}

	/// Backspace: delete the selection, or the character before the cursor.
	pub fn backspace(&mut self) {
		if self.selection.is_empty() {
			self.select_to(self.previous_char(self.cursor()));
		}
		self.replace(None, "");
	}

	/// Delete: delete the selection, or the character after the cursor.
	pub fn delete(&mut self) {
		if self.selection.is_empty() {
			self.select_to(self.next_char(self.cursor()));
		}
		self.replace(None, "");
	}

	/// Ctrl+Backspace: delete the selection, or back to the start of the word.
	pub fn delete_word_left(&mut self) {
		if self.selection.is_empty() {
			self.select_to(self.previous_word(self.cursor()));
		}
		self.replace(None, "");
	}

	/// Replace `range` (or, if `None`, the composing text or else the selection) with
	/// `new_text`, and put the cursor after it. Line breaks become spaces.
	pub fn replace(&mut self, range: Option<Range<usize>>, new_text: &str) {
		let range = self.target_range(range);
		let new_text = new_text.replace('\n', " ");
		self.text.replace_range(range.clone(), &new_text);
		self.move_to(range.start + new_text.len());
		self.marked = None;
	}

	/// Like [`Self::replace`], but for an input method that is still composing: the new text is
	/// marked, and `selected_in_new` (byte range within `new_text`) becomes the selection.
	pub fn replace_and_mark(
		&mut self,
		range: Option<Range<usize>>,
		new_text: &str,
		selected_in_new: Option<Range<usize>>,
	) {
		let range = self.target_range(range);
		self.text.replace_range(range.clone(), new_text);
		self.marked = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
		let selected = selected_in_new.unwrap_or(new_text.len()..new_text.len());
		let end = self.text.len();
		self.selection =
			(range.start + selected.start).min(end)..(range.start + selected.end).min(end);
		self.reversed = false;
	}

	/// The range an edit applies to when none is given.
	fn target_range(&self, range: Option<Range<usize>>) -> Range<usize> {
		let range = range
			.or_else(|| self.marked.clone())
			.unwrap_or_else(|| self.selection.clone());
		let end = self.text.len();
		range.start.min(end)..range.end.min(end)
	}

	/// The character boundary before `offset`.
	fn previous_char(&self, offset: usize) -> usize {
		self.text[..offset]
			.char_indices()
			.next_back()
			.map_or(0, |(i, _)| i)
	}

	/// The character boundary after `offset`.
	fn next_char(&self, offset: usize) -> usize {
		self.text[offset..]
			.chars()
			.next()
			.map_or(offset, |c| offset + c.len_utf8())
	}

	/// The start of the word before `offset`, skipping any spaces first.
	fn previous_word(&self, offset: usize) -> usize {
		let before = &self.text[..offset];
		let trimmed = before.trim_end_matches(is_word_gap);
		trimmed
			.char_indices()
			.rev()
			.find(|&(_, c)| is_word_gap(c))
			.map_or(0, |(i, c)| i + c.len_utf8())
	}

	/// The end of the word after `offset`, skipping any spaces first.
	fn next_word(&self, offset: usize) -> usize {
		let after = &self.text[offset..];
		let skipped = after.len() - after.trim_start_matches(is_word_gap).len();
		let start = offset + skipped;
		self.text[start..]
			.char_indices()
			.find(|&(_, c)| is_word_gap(c))
			.map_or(self.text.len(), |(i, _)| start + i)
	}

	/// Byte offset to UTF-16 offset (what input methods use).
	pub fn offset_to_utf16(&self, offset: usize) -> usize {
		self.text[..offset.min(self.text.len())]
			.chars()
			.map(char::len_utf16)
			.sum()
	}

	/// UTF-16 offset to byte offset.
	pub fn offset_from_utf16(&self, offset: usize) -> usize {
		let mut utf16 = 0;
		for (i, c) in self.text.char_indices() {
			if utf16 >= offset {
				return i;
			}
			utf16 += c.len_utf16();
		}
		self.text.len()
	}

	/// Byte range to UTF-16 range.
	pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
		self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
	}

	/// UTF-16 range to byte range.
	pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
		self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
	}
}

/// Characters that separate words: spaces and punctuation.
fn is_word_gap(c: char) -> bool {
	c.is_whitespace() || (c.is_ascii_punctuation() && c != '\'' && c != '_')
}

#[cfg(test)]
mod tests {
	use super::*;

	fn with(text: &str, cursor: usize) -> TextEdit {
		let mut edit = TextEdit::default();
		edit.set_text(text);
		edit.move_to(cursor);
		edit
	}

	#[test]
	fn typing_inserts_at_the_cursor() {
		let mut e = with("helo", 3);
		e.replace(None, "l");
		assert_eq!(e.text(), "hello");
		assert_eq!(e.cursor(), 4);
	}

	#[test]
	fn typing_replaces_the_selection() {
		let mut e = with("hello world", 0);
		e.select_to(5);
		e.replace(None, "goodbye");
		assert_eq!(e.text(), "goodbye world");
		assert_eq!(e.selection(), 7..7);
	}

	#[test]
	fn backspace_and_delete_remove_one_character() {
		let mut e = with("abc", 2);
		e.backspace();
		assert_eq!((e.text(), e.cursor()), ("ac", 1));
		e.delete();
		assert_eq!((e.text(), e.cursor()), ("a", 1));
		e.delete();
		assert_eq!(e.text(), "a");
	}

	#[test]
	fn moving_respects_multibyte_characters() {
		// "é" is two bytes, "🎵" is four.
		let mut e = with("é🎵", 0);
		e.right();
		assert_eq!(e.cursor(), 2);
		e.right();
		assert_eq!(e.cursor(), 6);
		e.backspace();
		assert_eq!(e.text(), "é");
	}

	#[test]
	fn arrows_collapse_a_selection() {
		let mut e = with("abcdef", 1);
		e.select_to(4);
		e.left();
		assert_eq!(e.selection(), 1..1);
		e.select_to(4);
		e.right();
		assert_eq!(e.selection(), 4..4);
	}

	#[test]
	fn selecting_leftwards_flips_the_selection() {
		let mut e = with("abcdef", 3);
		e.select_left();
		e.select_left();
		assert_eq!(e.selection(), 1..3);
		assert!(e.reversed());
		assert_eq!(e.cursor(), 1);
		assert_eq!(e.selected_text(), "bc");
	}

	#[test]
	fn word_moves_skip_spaces_and_punctuation() {
		let mut e = with("pink floyd - time", 17);
		e.word_left();
		assert_eq!(e.cursor(), 13);
		e.word_left();
		assert_eq!(e.cursor(), 5);
		e.word_right();
		assert_eq!(e.cursor(), 10);
		e.word_right();
		assert_eq!(e.cursor(), 17);
	}

	#[test]
	fn apostrophes_stay_inside_words() {
		let mut e = with("don't stop", 5);
		e.word_left();
		assert_eq!(e.cursor(), 0);
	}

	#[test]
	fn delete_word_left_removes_the_word() {
		let mut e = with("the wall", 8);
		e.delete_word_left();
		assert_eq!(e.text(), "the ");
	}

	#[test]
	fn set_text_puts_the_cursor_at_the_end_and_flattens_lines() {
		let mut e = TextEdit::default();
		e.set_text("a\nb");
		assert_eq!(e.text(), "a b");
		assert_eq!(e.cursor(), 3);
	}

	#[test]
	fn composing_marks_text_until_committed() {
		let mut e = with("ab", 1);
		e.replace_and_mark(None, "ka", None);
		assert_eq!(e.text(), "akab");
		assert_eq!(e.marked(), Some(1..3));
		// The input method commits: the marked text is replaced.
		e.replace(None, "か");
		assert_eq!(e.text(), "aかb");
		assert_eq!(e.marked(), None);
		assert_eq!(e.cursor(), 4);
	}

	#[test]
	fn utf16_offsets_round_trip() {
		let e = with("a🎵b", 0);
		// "🎵" is 4 bytes in UTF-8 and 2 units in UTF-16.
		assert_eq!(e.offset_to_utf16(5), 3);
		assert_eq!(e.offset_from_utf16(3), 5);
		assert_eq!(e.range_from_utf16(&(1..3)), 1..5);
		assert_eq!(e.range_to_utf16(&(1..5)), 1..3);
	}

	#[test]
	fn out_of_range_positions_are_clamped() {
		let mut e = with("abc", 0);
		e.move_to(99);
		assert_eq!(e.cursor(), 3);
		e.replace(Some(1..99), "z");
		assert_eq!(e.text(), "az");
	}
}
