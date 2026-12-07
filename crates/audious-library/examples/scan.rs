//! Scan a music folder and try the library features.
//!
//! `cargo run --release -p audious-library --example scan -- [FOLDER] [CACHE] [QUERY...]`

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use audious_library::{Index, Searcher, scan};

fn main() {
	let mut args = std::env::args().skip(1);
	let root = args
		.next()
		.map(PathBuf::from)
		.unwrap_or_else(|| dirs::home_dir().unwrap().join("Music"));
	let cache = args
		.next()
		.map(PathBuf::from)
		.unwrap_or_else(|| std::env::temp_dir().join("audious-library-example.json"));
	let queries: Vec<String> = args.collect();

	let previous = Index::load(&cache).unwrap_or_default();
	let t = Instant::now();
	let (index, stats) = scan(
		std::slice::from_ref(&root),
		&previous,
		&AtomicBool::new(false),
		|p| {
			eprint!("\r{:?} {}/{}      ", p.phase, p.done, p.total);
		},
	)
	.expect("not cancelled");
	eprintln!();
	println!(
		"scanned {} tracks in {:.2?}: {} added, {} updated, {} removed, {} unchanged, {} failed",
		index.tracks.len(),
		t.elapsed(),
		stats.added,
		stats.updated,
		stats.removed,
		stats.unchanged,
		stats.failed.len()
	);
	for (path, err) in stats.failed.iter().take(5) {
		println!("  failed: {}: {err}", path.display());
	}

	let t = Instant::now();
	index.save(&cache).unwrap();
	println!(
		"cache: {} ({} KiB, saved in {:.2?})",
		cache.display(),
		std::fs::metadata(&cache).unwrap().len() / 1024,
		t.elapsed()
	);

	let t = Instant::now();
	let tree = index.tree();
	let albums: usize = tree.iter().map(|a| a.albums.len()).sum();
	println!(
		"tree: {} artists, {albums} albums ({:.2?})",
		tree.len(),
		t.elapsed()
	);
	for artist in tree.iter().take(8) {
		let list: Vec<String> = artist
			.albums
			.iter()
			.map(|a| match a.year {
				Some(y) => format!("{} ({y}, {} tracks)", a.title, a.tracks.len()),
				None => format!("{} ({} tracks)", a.title, a.tracks.len()),
			})
			.collect();
		println!("  {}: {}", artist.name, list.join("; "));
	}

	let mut searcher = Searcher::new(&index);
	for q in &queries {
		let t = Instant::now();
		let hits = searcher.search(q, 5);
		println!("search {q:?} ({:.2?}):", t.elapsed());
		for h in hits {
			println!("  {:>4}  {}", h.score, searcher.haystack(h.track));
		}
	}
}
