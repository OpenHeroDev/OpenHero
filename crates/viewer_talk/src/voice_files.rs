//! The voice files of an open talk.
//!
//! One file holds all the lines of a conversation, or all the lines that a
//! class says in every conversation. Workers read them, because the game stood
//! still for that long before.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::tasks::futures_lite::future::poll_once;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};

/// A voice file, and where each sound in it is.
pub(crate) struct VoiceFile {
    bytes: Vec<u8>,
    sounds: HashMap<String, (usize, usize)>,
    /// The first names in it, for the log.
    pub(crate) first: Vec<String>,
}

impl VoiceFile {
    /// `None` when `bytes` are no voice file.
    fn new(bytes: Vec<u8>) -> Option<Self> {
        let sounds = fmt_swtor::acb::read(&bytes).ok()?;
        let start = bytes.as_ptr() as usize;
        let first = sounds.iter().take(2).map(|s| s.name.to_string());
        let first = first.collect();
        let sounds = sounds
            .iter()
            .map(|s| {
                let offset = s.bytes.as_ptr() as usize - start;
                (s.name.to_string(), (offset, s.bytes.len()))
            })
            .collect();
        Some(Self {
            bytes,
            sounds,
            first,
        })
    }

    /// The sound `name`.
    pub(crate) fn sound(&self, name: &str) -> Option<&[u8]> {
        let &(offset, length) = self.sounds.get(name)?;
        self.bytes.get(offset..offset + length)
    }
}

/// A voice file that was asked for. It is `None` when the install lacks it or
/// it can't be read.
enum Asked {
    Reading(Task<Option<VoiceFile>>),
    Read(Option<VoiceFile>),
}

/// The voice files of the talk that is open, by their paths.
#[derive(Default)]
pub(crate) struct VoiceFiles {
    talk: String,
    files: HashMap<String, Asked>,
}

impl VoiceFiles {
    /// Forgets the files of every talk but `talk`.
    pub(crate) fn only_of(&mut self, talk: &str) {
        if self.talk != talk {
            self.talk = talk.to_string();
            self.files.clear();
        }
    }

    /// Has a worker read the file at `path`, unless it was asked for before.
    pub(crate) fn ask(&mut self, path: &str, install: &Arc<tor_vfs::Install>) {
        if self.files.contains_key(path) {
            return;
        }
        let (install, at) = (install.clone(), path.to_string());
        let reading = AsyncComputeTaskPool::get().spawn(async move {
            let bytes = install.read(&at)?.ok()?.into_owned();
            VoiceFile::new(bytes)
        });
        self.files.insert(path.to_string(), Asked::Reading(reading));
    }

    /// The file at `path`. The outer `None` says that it is not here yet.
    pub(crate) fn get(&mut self, path: &str) -> Option<Option<&VoiceFile>> {
        let asked = self.files.get_mut(path)?;
        if let Asked::Reading(reading) = asked {
            *asked = Asked::Read(block_on(poll_once(reading))?);
        }
        match asked {
            Asked::Reading(_) => None,
            Asked::Read(file) => Some(file.as_ref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::tasks::TaskPool;

    #[test]
    fn a_worker_reads_each_voice_file_of_a_talk_once() {
        AsyncComputeTaskPool::get_or_init(TaskPool::new);
        let dir = std::env::temp_dir().join(format!("openhero-voices-{}", std::process::id()));
        let over = dir.join("addon");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        std::fs::create_dir_all(over.join("resources/en-us/bnk2")).unwrap();
        let file = over.join("resources/en-us/bnk2/cnv_test.acb");
        let bank = fmt_swtor::acb::build(&[("cnv_test_1_m.wem", b"one"), ("b", b"two")]);
        std::fs::write(&file, bank).unwrap();
        let install = Arc::new(tor_vfs::Install::open(&dir).unwrap());
        install.set_override_dir(Some(over));

        let mut files = VoiceFiles::default();
        files.only_of("cnv.test");
        let path = fmt_swtor::cnv::voice_bank_path("en-us", "cnv.test");
        assert!(files.get(&path).is_none(), "nobody asked for it");
        let mut wait = |path: &str| {
            files.ask(path, &install);
            for _ in 0..500 {
                if files.get(path).is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        wait(&path);
        wait("/resources/en-us/bnk2/cnv_other.acb");
        // It stays the same file when it is asked for again.
        std::fs::remove_file(&file).unwrap();
        wait(&path);

        let read = files
            .get(&path)
            .expect("it was read")
            .expect("a voice file");
        assert_eq!(read.sound("cnv_test_1_m.wem"), Some(&b"one"[..]));
        assert_eq!(read.sound("b"), Some(&b"two"[..]));
        assert_eq!(read.sound("c"), None);
        assert_eq!(read.first, ["cnv_test_1_m.wem", "b"]);
        let missing = files.get("/resources/en-us/bnk2/cnv_other.acb");
        assert!(matches!(missing, Some(None)), "the install lacks it");

        files.only_of("cnv.test");
        assert!(files.get(&path).is_some(), "the same talk");
        files.only_of("cnv.next");
        assert!(files.get(&path).is_none(), "another talk");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
