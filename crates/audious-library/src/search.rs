//! Fuzzy search over the library (the Ctrl+F track finder).

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::index::{Index, Release};

/// A search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
	/// Index into [`Index::tracks`].
	pub track: usize,
	pub score: u32,
	/// Matched character positions in [`Searcher::haystack`], for highlighting.
	pub indices: Vec<u32>,
}

/// Fuzzy matcher over every track's "title — artist — album".
///
/// Space-separated words must all match (in any order), so `chaos alanis` finds tracks from
/// *So-Called Chaos* by Alanis Morissette. Case-insensitive unless the query has capitals.
pub struct Searcher {
	matcher: Matcher,
	haystacks: Vec<String>,
	buf: Vec<char>,
}

/// Separator between fields in a haystack.
pub const FIELD_SEPARATOR: &str = " — ";

impl Searcher {
	pub fn new(index: &Index) -> Self {
		let haystacks = index
			.tracks
			.iter()
			.map(|t| {
				[
					t.display_title().as_str(),
					t.display_artist(),
					t.display_album(),
				]
				.join(FIELD_SEPARATOR)
			})
			.collect();
		Self::from_haystacks(haystacks)
	}

	/// A searcher over releases instead of tracks, matching each one's "album — artist" (for
	/// the release finder, Ctrl+Shift+F). A hit's `track` is then an index into `releases`.
	pub fn for_releases(releases: &[Release]) -> Self {
		let haystacks = releases
			.iter()
			.map(|r| [r.title.as_str(), r.artist.as_str()].join(FIELD_SEPARATOR))
			.collect();
		Self::from_haystacks(haystacks)
	}

	fn from_haystacks(haystacks: Vec<String>) -> Self {
		Self {
			matcher: Matcher::new(Config::DEFAULT),
			haystacks,
			buf: Vec::new(),
		}
	}

	/// The text a track (or release) is matched against.
	pub fn haystack(&self, track: usize) -> &str {
		&self.haystacks[track]
	}

	/// Best `limit` matches for `query`, highest score first. An empty query matches nothing.
	pub fn search(&mut self, query: &str, limit: usize) -> Vec<SearchHit> {
		if query.trim().is_empty() {
			return Vec::new();
		}
		let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
		let mut hits: Vec<SearchHit> = self
			.haystacks
			.iter()
			.enumerate()
			.filter_map(|(i, h)| {
				let score = pattern.score(Utf32Str::new(h, &mut self.buf), &mut self.matcher)?;
				Some(SearchHit {
					track: i,
					score,
					indices: Vec::new(),
				})
			})
			.collect();
		// Higher score first; ties go to the shorter (more specific) text.
		let haystacks = &self.haystacks;
		let order = |a: &SearchHit, b: &SearchHit| {
			b.score
				.cmp(&a.score)
				.then_with(|| haystacks[a.track].len().cmp(&haystacks[b.track].len()))
		};
		// Only the best `limit` hits are shown, so there's no need to sort all of them: first move
		// the best `limit` to the front (fast, no full sort), drop the rest, then sort just those.
		if limit < hits.len() {
			if limit == 0 {
				return Vec::new();
			}
			hits.select_nth_unstable_by(limit - 1, order);
			hits.truncate(limit);
		}
		hits.sort_by(order);
		// Highlight positions only for the results that will be shown.
		for hit in &mut hits {
			let h = &self.haystacks[hit.track];
			pattern.indices(
				Utf32Str::new(h, &mut self.buf),
				&mut self.matcher,
				&mut hit.indices,
			);
			hit.indices.sort_unstable();
			hit.indices.dedup();
		}
		hits
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::index::tests::track;

	fn index() -> Index {
		Index::new(
			vec![],
			vec![
				track(
					"/m/1.flac",
					"Alanis Morissette",
					"So-Called Chaos",
					"Eight Easy Steps",
				),
				track(
					"/m/2.flac",
					"Alanis Morissette",
					"So-Called Chaos",
					"Out Is Through",
				),
				track(
					"/m/3.flac",
					"Kendrick Lamar",
					"Mr. Morale & the Big Steppers",
					"N95",
				),
				track(
					"/m/4.flac",
					"Kendrick Lamar",
					"Mr. Morale & the Big Steppers",
					"Count Me Out",
				),
				track(
					"/m/5.flac",
					"Easy Star All-Stars",
					"Dub Side of the Moon",
					"Eclipse",
				),
			],
		)
	}

	fn titles(index: &Index, hits: &[SearchHit]) -> Vec<String> {
		hits.iter()
			.map(|h| index.tracks[h.track].display_title())
			.collect()
	}

	#[test]
	fn ranks_title_matches_first() {
		let index = index();
		let mut s = Searcher::new(&index);
		let hits = s.search("eight easy", 10);
		assert_eq!(titles(&index, &hits)[0], "Eight Easy Steps");
	}

	#[test]
	fn words_match_across_fields_in_any_order() {
		let index = index();
		let mut s = Searcher::new(&index);
		let hits = s.search("chaos alanis", 10);
		let mut found = titles(&index, &hits);
		found.sort();
		assert_eq!(found, ["Eight Easy Steps", "Out Is Through"]);

		let hits = s.search("kendrick out", 10);
		assert_eq!(titles(&index, &hits), ["Count Me Out"]);
	}

	#[test]
	fn fuzzy_and_highlight_indices() {
		let index = index();
		let mut s = Searcher::new(&index);
		let hits = s.search("n95", 10);
		assert_eq!(titles(&index, &hits)[0], "N95");
		// Highlights point at the matched characters.
		let hay: Vec<char> = s.haystack(hits[0].track).chars().collect();
		let matched: String = hits[0].indices.iter().map(|&i| hay[i as usize]).collect();
		assert_eq!(matched.to_lowercase(), "n95");
	}

	/// Keeping only the best few must give the same results, in the same order, as ranking
	/// everything and taking the first few.
	#[test]
	fn limited_results_match_the_top_of_the_full_ranking() {
		let index = index();
		let mut s = Searcher::new(&index);
		let all = s.search("e", usize::MAX);
		for limit in 0..=all.len() {
			let top: Vec<usize> = s.search("e", limit).iter().map(|h| h.track).collect();
			let expected: Vec<usize> = all.iter().take(limit).map(|h| h.track).collect();
			assert_eq!(top, expected, "limit {limit}");
		}
	}

	#[test]
	fn releases_match_by_album_and_artist() {
		let releases = index().releases();
		let mut s = Searcher::for_releases(&releases);
		let hits = s.search("moon", 10);
		assert_eq!(hits.len(), 1);
		assert_eq!(releases[hits[0].track].title, "Dub Side of the Moon");
		assert_eq!(
			s.haystack(hits[0].track),
			"Dub Side of the Moon — Easy Star All-Stars"
		);

		// Words match across the album and the artist, in any order.
		let hits = s.search("chaos alanis", 10);
		assert_eq!(hits.len(), 1);
		assert_eq!(releases[hits[0].track].title, "So-Called Chaos");
	}

	#[test]
	fn empty_query_and_limit() {
		let index = index();
		let mut s = Searcher::new(&index);
		assert!(s.search("   ", 10).is_empty());
		assert_eq!(s.search("e", 2).len(), 2);
	}
}
