//! Shares the unpacked bytes of a file that many movies import. (OpenHero patch.)
//!
//! SWTOR's movies import the same few libraries over and over. Each import must
//! stay a movie of its own, with its own library: sharing whole movies broke
//! multi-frame symbols (FA-17). Their bytes never change, so those are shared.

use crate::shared_art::{ArtStats, SharedArt};
use crate::tag_utils::{SwfMovieData, UnpackedSwf};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use web_time::{Duration, Instant};

/// The most file bytes held to recognise a file by. A host that serves files
/// from memory shares these too, so they cost nothing extra there.
const SOURCE_BUDGET: usize = 64 * 1024 * 1024;

/// What a player's local imports have cost so far.
#[derive(Clone, Copy, Debug, Default)]
pub struct ImportStats {
    pub imports: u32,
    /// How many of `imports` used bytes an earlier one had unpacked.
    pub reused: u32,
    /// The bytes those would have unpacked, and kept, again.
    pub reused_bytes: u64,
    pub reading: Duration,
    pub unpacking: Duration,
    /// How long unpacking took the first time for each of `reused`.
    pub unpacking_saved: Duration,
    /// Everything, with registering the imported symbols.
    pub total: Duration,
}

struct Entry {
    key: String,
    /// The file as it was read: a file that changed is unpacked again.
    source: Arc<Vec<u8>>,
    /// Weak, so the bytes go when the last movie using them does.
    unpacked: UnpackedSwf,
    art: Rc<SharedArt>,
    took: Duration,
}

/// Files imported by a player's movies, the most recently used last.
#[derive(Default)]
pub struct ImportCache {
    entries: Vec<Entry>,
    stats: ImportStats,
    art_stats: Rc<Cell<ArtStats>>,
}

impl ImportCache {
    pub fn stats(&self) -> ImportStats {
        self.stats
    }

    pub fn art_stats(&self) -> ArtStats {
        self.art_stats.get()
    }

    pub(crate) fn stats_mut(&mut self) -> &mut ImportStats {
        &mut self.stats
    }

    /// A new movie from the file `source`, and what it shares with the others
    /// made from it. `key` names the file, and names that
    /// differ only in capitals must give the same key.
    pub(crate) fn movie(
        &mut self,
        key: &str,
        source: Arc<Vec<u8>>,
        url: String,
    ) -> Result<(SwfMovieData, Rc<SharedArt>), swf::error::Error> {
        self.stats.imports += 1;
        let known = self
            .entries
            .iter()
            .position(|e| e.key == key)
            .map(|at| self.entries.remove(at));
        if let Some(entry) = known
            && (Arc::ptr_eq(&entry.source, &source) || entry.source == source)
            && let Some(movie) =
                SwfMovieData::from_unpacked(&entry.unpacked, url.clone(), Some(url.clone()))
        {
            self.stats.reused += 1;
            self.stats.reused_bytes += movie.data().len() as u64;
            self.stats.unpacking_saved += entry.took;
            let art = entry.art.clone();
            self.entries.push(entry);
            return Ok((movie, art));
        }

        let started = Instant::now();
        let movie = SwfMovieData::from_data(&source, url.clone(), Some(url), None);
        let took = started.elapsed();
        self.stats.unpacking += took;
        let movie = movie?;

        let art = Rc::new(SharedArt::new(self.art_stats.clone()));
        self.entries.retain(|e| e.unpacked.is_alive());
        self.entries.push(Entry {
            key: key.to_string(),
            source,
            unpacked: movie.unpacked(),
            art: art.clone(),
            took,
        });
        self.trim(SOURCE_BUDGET);
        Ok((movie, art))
    }

    /// Forgets the least recently used files until the rest fit in `budget`.
    fn trim(&mut self, budget: usize) {
        let mut held: usize = self.entries.iter().map(|e| e.source.len()).sum();
        while held > budget {
            held -= self.entries.remove(0).source.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swf(frames: u16) -> Arc<Vec<u8>> {
        let mut header = swf::Header::default_with_swf_version(8);
        header.num_frames = frames;
        let mut out = Vec::new();
        swf::write_swf(&header, &[swf::Tag::ShowFrame], &mut out).unwrap();
        Arc::new(out)
    }

    fn import(cache: &mut ImportCache, key: &str, source: &Arc<Vec<u8>>) -> SwfMovieData {
        let url = format!("file:///{key}");
        cache.movie(key, source.clone(), url).unwrap().0
    }

    #[test]
    fn a_file_is_unpacked_once_while_a_movie_uses_it() {
        let mut cache = ImportCache::default();
        let file = swf(1);
        let first = import(&mut cache, "a.swf", &file);
        // Read again: equal bytes, somewhere else in memory.
        let second = import(&mut cache, "a.swf", &Arc::new(file.to_vec()));
        assert_eq!(first.data().as_ptr(), second.data().as_ptr());
        assert_eq!(second.header().num_frames(), 1);
        assert_eq!(second.compressed_len(), first.compressed_len());
        assert_eq!(cache.stats().imports, 2);
        assert_eq!(cache.stats().reused, 1);

        // No movie holds the bytes any more, so neither does the cache.
        drop((first, second));
        import(&mut cache, "a.swf", &file);
        assert_eq!(cache.stats().reused, 1);
    }

    #[test]
    fn a_changed_file_is_unpacked_again() {
        let mut cache = ImportCache::default();
        let _old = import(&mut cache, "a.swf", &swf(1));
        let new = import(&mut cache, "a.swf", &swf(2));
        assert_eq!(new.header().num_frames(), 2);
        assert_eq!(cache.stats().reused, 0);
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn the_least_recently_used_files_are_forgotten_first() {
        let mut cache = ImportCache::default();
        let file = swf(1);
        let _held = ["a", "b", "c", "a"].map(|key| import(&mut cache, key, &file));
        cache.trim(file.len() * 2);
        let keys: Vec<_> = cache.entries.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["c", "a"]);
    }
}
