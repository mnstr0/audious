//! `audious-library`: music library scanning, tags, search, playlists and settings.
//!
//! Nothing here touches audio output; it's the data layer the GUI builds on.

pub mod cover_cache;
pub mod error;
pub mod export;
pub mod history;
pub mod import;
pub mod index;
pub mod loudness;
pub mod lyrics;
pub mod measured;
pub mod paths;
pub mod playlist;
pub mod scan;
pub mod search;
pub mod settings;
pub mod tags;

pub use cover_cache::CoverCache;
pub use error::{Error, Result};
pub use index::{AlbumNode, ArtistNode, Index, Release, is_one_release};
pub use playlist::{LastPlayed, Playlist, PlaylistStore, Session};
pub use scan::{ScanPhase, ScanProgress, ScanStats, collect_audio_files, scan};
pub use search::{SearchHit, Searcher};
pub use settings::Settings;

pub use tags::{CoverArt, Track, cover_art, is_audio_file, read_track};
