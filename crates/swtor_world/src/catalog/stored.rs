//! The list of an install's records, kept in the user's cache folder from one
//! start of the game to the next.
//!
//! [`PrototypeCatalog::with_abilities`] reads every bucket and prototype of
//! the install to list its records. On a Steam Deck that took 2.5 seconds at
//! one start of the game and 6.1 seconds at another one. The list stays the
//! same until the game's archives or the addons change. So the game writes it
//! to the cache folder once, and later starts read it from there.
//!
//! The records that a start of the game reads are kept in a second file.
//! Without it, the first reading of each of them would unpack a whole bucket.

use super::{BucketRecord, NameTarget, PrototypeCatalog};
use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use store::{Key, Store};
use tor_vfs::hash::U64Map;

/// The kind of the lists in the store.
const LISTS: &str = "records-v1";

/// The kind of the files with the records that a start of the game reads.
const START_RECORDS: &str = "start-records-v1";

/// How many files of each kind are kept. Every set of addons has files of its
/// own, and so has every version of the game that makes the list differently.
const KEPT_FILES: u64 = 3;

/// The code that makes a list. A list from other code is not used, because the
/// two may not agree on which records are found by their names.
const MADE_BY: [&[u8]; 7] = [
    include_bytes!("../catalog.rs"),
    include_bytes!("stored.rs"),
    include_bytes!("../scripted_items.rs"),
    include_bytes!("../../../fmt_swtor/src/gom/mod.rs"),
    include_bytes!("../../../fmt_swtor/src/gom/bucket.rs"),
    include_bytes!("../../../fmt_swtor/src/gom/pack.rs"),
    include_bytes!("../../../fmt_swtor/src/gom/prototype.rs"),
];

/// How many bytes the checksum at the front of every file takes.
const SUM: usize = 64;

/// How many bytes one record takes in a list.
const RECORD: usize = 31;

/// The files of one install with its addons in a store.
pub(super) struct Files {
    store: Store,
    key: Key,
    /// Whether the list was read from there.
    read: bool,
}

impl PrototypeCatalog {
    /// As [`Self::with_abilities`], for a program that is started again and
    /// again. The list comes from the user's cache folder when an earlier start
    /// has left it there with [`Self::keep_for_next_start`].
    pub fn for_game(install: &tor_vfs::Install) -> Self {
        match Store::open() {
            Some(store) => Self::from_store_or_install(store, install),
            None => Self::with_abilities(install),
        }
    }

    fn from_store_or_install(store: Store, install: &tor_vfs::Install) -> Self {
        let mut files = Files::of(store, install);
        let list = files.read(LISTS, read_list);
        files.read = list.is_some();
        let mut catalog = list.unwrap_or_else(|| Self::with_abilities(install));
        if files.read {
            let kept = catalog.record_cache.get_mut().unwrap();
            files.read(START_RECORDS, |records| read_records(records, kept));
            kept.read = 0;
        }
        catalog.files = Some(files);
        catalog
    }

    /// Whether the list came from the cache folder, so that the archives were
    /// not read for it.
    pub fn from_cache_folder(&self) -> bool {
        self.files.as_ref().is_some_and(|files| files.read)
    }

    /// Writes what the next start of the game needs to the cache folder. This
    /// is the list, unless it came from there, and all records that were read
    /// one at a time so far. So call it at the end of a start. It does nothing
    /// when the addons have changed since the list was made. A list with gaps
    /// is not kept, so that the next start tries to read everything again.
    pub fn keep_for_next_start(&self, install: &tor_vfs::Install) -> io::Result<()> {
        let Some(files) = &self.files else {
            return Ok(());
        };
        if Files::of(files.store.clone(), install).key != files.key {
            return Ok(());
        }
        if self.unread > 0 {
            let gaps = format!("{} of the game's files could not be read", self.unread);
            return Err(io::Error::other(gaps));
        }
        if !files.read {
            files.write(LISTS, |file| write_list(self, file))?;
        }
        let records: Vec<_> = {
            let kept = self.record_cache.lock().unwrap();
            if kept.read == 0 {
                return Ok(());
            }
            let records = kept.order.iter().map(|key| (*key, kept.entries.get(key)));
            records
                .filter_map(|(key, record)| Some((key, Arc::clone(record?))))
                .collect()
        };
        files.write(START_RECORDS, |file| write_records(&records, file))
    }

    /// The buckets that hold the listed records, each of them once.
    pub fn buckets(&self) -> Vec<u64> {
        let records = self.objects_by_id.values();
        let mut buckets: Vec<u64> = records.map(|record| record.bucket).collect();
        buckets.sort_unstable();
        buckets.dedup();
        buckets
    }
}

impl Files {
    /// The files for `install` with the addons that it has now.
    fn of(store: Store, install: &tor_vfs::Install) -> Self {
        let manifest = install.manifest();
        let mut made_from = vec![manifest.as_bytes()];
        made_from.extend(MADE_BY);
        Self {
            store,
            key: Key::of(LISTS, &made_from),
            read: false,
        }
    }

    /// What `read` makes of a file. `None` when the file is missing or not as
    /// it was written.
    fn read<T>(&self, kind: &str, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
        let file = self.store.get(kind, &self.key)?;
        let (sum, contents) = file.split_at_checked(SUM)?;
        if checksum(contents).as_str().as_bytes() != sum {
            return None;
        }
        read(contents)
    }

    /// Writes a file with what `write` puts into it, and removes the files that
    /// were not used for the longest time.
    fn write(&self, kind: &str, write: impl FnOnce(&mut Vec<u8>)) -> io::Result<()> {
        let mut file = vec![0; SUM];
        write(&mut file);
        let (sum, contents) = file.split_at_mut(SUM);
        sum.copy_from_slice(checksum(contents).as_str().as_bytes());
        self.store.put(kind, &self.key, &file)?;
        self.store.cap(kind, KEPT_FILES * file.len() as u64)?;
        Ok(())
    }
}

fn checksum(contents: &[u8]) -> Key {
    Key::of("checksum", &[contents])
}

/// Takes numbers and bytes from the front of a file. Every step answers `None`
/// when the file ends before it should.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (taken, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*taken)
    }

    fn u8(&mut self) -> Option<u8> {
        self.array().map(u8::from_le_bytes)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }
}

/// Writes the list. It has the buckets, then the records that are found by
/// their ids, then those that are only found by their names, and then the
/// names in their order.
fn write_list(catalog: &PrototypeCatalog, out: &mut Vec<u8>) {
    let place = |record: &BucketRecord| (record.bucket, record.raw_at);
    let find = |records: &[BucketRecord], record: &BucketRecord| {
        records.binary_search_by_key(&place(record), place).ok()
    };
    let names = &catalog.sorted_names;
    let mut by_id: Vec<BucketRecord> = catalog.objects_by_id.values().copied().collect();
    by_id.sort_unstable_by_key(place);
    // When two records share an id, only one of the two is found by it.
    let mut by_name: Vec<BucketRecord> = names
        .iter()
        .filter_map(|(_, target)| match target {
            NameTarget::Bucket(record) => Some(*record),
            NameTarget::Prototype(_) => None,
        })
        .filter(|record| find(&by_id, record).is_none())
        .collect();
    by_name.sort_unstable_by_key(place);
    let records = || by_id.iter().chain(&by_name);
    let mut buckets: Vec<u64> = records().map(|record| record.bucket).collect();
    buckets.sort_unstable();
    buckets.dedup();

    out.reserve((by_id.len() + by_name.len()) * RECORD + names.len() * 32);
    for count in [buckets.len(), by_id.len(), by_name.len(), names.len()] {
        out.extend((count as u32).to_le_bytes());
    }
    for bucket in &buckets {
        out.extend(bucket.to_le_bytes());
    }
    for record in records() {
        let BucketRecord {
            id,
            bucket,
            raw_at,
            raw_len,
            data_at,
            header_ids,
            name_at,
            name_len,
            compressed,
        } = *record;
        let bucket = buckets.partition_point(|other| *other < bucket) as u32;
        out.extend(id.to_le_bytes());
        out.extend(bucket.to_le_bytes());
        out.extend(raw_at.to_le_bytes());
        out.extend(raw_len.to_le_bytes());
        out.extend(data_at.to_le_bytes());
        out.extend(header_ids.to_le_bytes());
        out.extend(name_at.to_le_bytes());
        out.extend(name_len.to_le_bytes());
        out.push(u8::from(compressed));
    }
    // Neighbours in the order mostly begin with the same letters. So a name
    // only says how many of them it shares with the one before, and then how
    // it goes on.
    let mut before: &[u8] = &[];
    for (name, target) in names {
        let name = name.as_bytes();
        let same = name.iter().zip(before).take_while(|(a, b)| a == b);
        let shared = same.take(usize::from(u8::MAX)).count();
        let (kind, target) = match target {
            NameTarget::Prototype(file) => (0, *file),
            NameTarget::Bucket(record) => {
                let at = find(&by_id, record)
                    .or_else(|| Some(by_id.len() + find(&by_name, record)?))
                    .expect("every record with a name is in one of the two lists");
                (1, at as u64)
            }
        };
        out.push(kind);
        out.extend(target.to_le_bytes());
        out.push(shared as u8);
        out.extend(((name.len() - shared) as u32).to_le_bytes());
        out.extend(&name[shared..]);
        before = name;
    }
}

/// Reads what [`write_list`] has written.
fn read_list(file: &[u8]) -> Option<PrototypeCatalog> {
    let mut file = Reader(file);
    let mut count = || Some(file.u32()? as usize);
    let (buckets, by_id, by_name, names) = (count()?, count()?, count()?, count()?);
    let buckets = (0..buckets).map(|_| file.u64());
    let buckets = buckets.collect::<Option<Vec<_>>>()?;
    let records = file.bytes(by_id.checked_add(by_name)?.checked_mul(RECORD)?)?;
    let record = |at: usize| {
        let mut record = Reader(records.get(at.checked_mul(RECORD)?..)?);
        Some(BucketRecord {
            id: record.u64()?,
            bucket: *buckets.get(record.u32()? as usize)?,
            raw_at: record.u32()?,
            raw_len: record.u32()?,
            data_at: record.u16()?,
            header_ids: record.u16()?,
            name_at: record.u32()?,
            name_len: record.u16()?,
            compressed: record.u8()? != 0,
        })
    };
    let priority = tor_vfs::priority::Inherit::here();
    std::thread::scope(|scope| {
        let objects = scope.spawn(|| {
            tor_vfs::priority::inherit(priority);
            let mut objects = U64Map::with_capacity_and_hasher(by_id, Default::default());
            for at in 0..by_id {
                let record = record(at)?;
                objects.insert(record.id, record);
            }
            Some(objects)
        });
        let mut catalog = PrototypeCatalog {
            bucket_names: HashMap::with_capacity(names),
            sorted_names: Vec::with_capacity(names),
            ..PrototypeCatalog::default()
        };
        let mut name = Vec::new();
        for _ in 0..names {
            let (kind, target) = (file.u8()?, file.u64()?);
            let (shared, rest) = (usize::from(file.u8()?), file.u32()? as usize);
            name.truncate(shared);
            name.extend(file.bytes(rest)?);
            let name: Arc<str> = Arc::from(std::str::from_utf8(&name).ok()?);
            let target = match kind {
                0 => {
                    catalog.by_name.insert(Arc::clone(&name), target);
                    NameTarget::Prototype(target)
                }
                _ => {
                    let record = record(target as usize)?;
                    catalog.bucket_names.insert(Arc::clone(&name), record);
                    NameTarget::Bucket(record)
                }
            };
            catalog.sorted_names.push((name, target));
        }
        catalog.objects_by_id = objects.join().ok()??;
        Some(catalog)
    })
}

/// Writes single records, each with its bucket and its place in there.
fn write_records(records: &[((u64, u32), Arc<[u8]>)], out: &mut Vec<u8>) {
    for ((bucket, at), record) in records {
        out.extend(bucket.to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend((record.len() as u32).to_le_bytes());
        out.extend(&record[..]);
    }
}

/// Puts the records that [`write_records`] has written into `kept`.
fn read_records(file: &[u8], kept: &mut super::RecordCache) -> Option<()> {
    let mut file = Reader(file);
    while !file.0.is_empty() {
        let key = (file.u64()?, file.u32()?);
        let bytes = file.u32()? as usize;
        kept.keep(key, Arc::from(file.bytes(bytes)?));
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{install_of, one_bucket_each};
    use super::*;
    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use fmt_swtor::gom::{prototype, write};
    use tor_vfs::Install;

    fn fields(number: i64) -> Fields {
        let value = Value::Int(number);
        let (id, kind) = (10, 2);
        Fields {
            header_ids: vec![],
            class: 5,
            fields: vec![Field { id, kind, value }],
        }
    }

    /// An install with two prototypes and three buckets. Two of its records
    /// have the same id, one is not found by its name, and the names test how
    /// the list leaves out what two of them share.
    fn mixed_install() -> (std::path::PathBuf, Install) {
        let long = "x".repeat(300);
        let buckets = [
            vec![
                (1, "npc.TEST.b".to_string()),
                (2, "npc.test.A".to_string()),
                (3, "itm.test.only_by_id".to_string()),
            ],
            vec![
                (1, "npc.test.same_id".to_string()),
                // These two letters begin with the same byte.
                (4, "npc.test.\u{e8}".to_string()),
                (5, "npc.test.\u{e9}".to_string()),
                (6, "cbtTestTable".to_string()),
            ],
            vec![
                (7, format!("spn.{long}.a")),
                (8, format!("spn.{long}.b")),
                (9, "abl.test.hit".to_string()),
                // The same name as in the first bucket.
                (10, "npc.test.A".to_string()),
            ],
        ];
        let buckets = buckets.iter().enumerate().map(|(n, records)| {
            let records: Vec<Vec<u8>> = records
                .iter()
                .map(|(id, name)| write::bucket_record(*id, name, &fields(*id as i64)))
                .collect();
            let path = format!("/resources/systemgenerated/buckets/test_{n}.bkt");
            (path, write::bucket_of(&records))
        });
        let prototypes = [(20u64, "npc.test.alone"), (21, "qst.test.alone")];
        let prototypes = prototypes.iter().map(|(id, name)| {
            let mut file = prototype::MAGIC.to_vec();
            file.extend([2, 0, 5, 0]);
            file.extend(id.to_le_bytes());
            file.extend((name.len() as u32 + 1).to_le_bytes());
            file.extend(name.as_bytes());
            file.extend([0; 1 + prototype::FIELDS_AFTER_NAME]);
            let path = format!("/resources/systemgenerated/prototypes/{id}.node");
            (path, file)
        });
        let files: Vec<(u64, Vec<u8>)> = buckets
            .chain(prototypes)
            .map(|(path, file)| (tor_vfs::hash::file_hash(&path), file))
            .collect();
        install_of(&files)
    }

    /// An empty store in the folder of a test's install.
    fn store_in(root: &std::path::Path) -> Store {
        Store::at(root.join("cache"))
    }

    fn files_of(store: &Store, kind: &str) -> u64 {
        let usage = store.usage().unwrap();
        let of_kind = usage.iter().find(|(name, _)| name == kind);
        of_kind.map_or(0, |(_, usage)| usage.files)
    }

    fn assert_same_list(a: &PrototypeCatalog, b: &PrototypeCatalog) {
        assert_eq!(a.by_name, b.by_name);
        assert_eq!(a.bucket_names, b.bucket_names);
        assert_eq!(a.sorted_names, b.sorted_names);
        assert_eq!(a.objects_by_id, b.objects_by_id);
    }

    #[test]
    fn a_list_is_the_same_after_writing_and_reading() {
        let (root, install) = mixed_install();
        let made = PrototypeCatalog::with_abilities(&install);
        assert_eq!(made.by_name.len(), 2, "both prototypes");
        assert_eq!(
            made.bucket_names.len(),
            9,
            "all but the item and one of two"
        );
        assert_eq!(made.objects_by_id.len(), 10, "one id is there twice");

        let mut file = vec![];
        write_list(&made, &mut file);
        assert_same_list(&read_list(&file).unwrap(), &made);

        // A file that ends too early is no list, wherever it ends.
        for end in 0..file.len() {
            assert!(read_list(&file[..end]).is_none(), "{end} bytes");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_start_reads_what_the_start_before_has_written() {
        let names: Vec<String> = (0..8).map(|n| format!("npc.test.n{n}")).collect();
        let (root, install) = one_bucket_each(&names);
        let store = store_in(&root);
        let start = || PrototypeCatalog::from_store_or_install(store.clone(), &install);
        let number = |catalog: &PrototypeCatalog, name: &str| {
            let read = catalog.fields_by_name(&install, name).unwrap();
            read.fields[0].value.clone()
        };
        let unpacked = |catalog: &PrototypeCatalog| {
            let buckets = catalog.bucket_cache.lock().unwrap();
            buckets.entries.len()
        };

        let first = start();
        assert!(!first.from_cache_folder(), "the store is empty");
        assert_eq!(number(&first, &names[3]), Value::Int(3));
        first.keep_for_next_start(&install).unwrap();

        let second = start();
        assert!(second.from_cache_folder());
        assert_same_list(&second, &first);
        assert_eq!(number(&second, &names[3]), Value::Int(3));
        assert_eq!(unpacked(&second), 0, "the first start has read this record");
        assert_eq!(second.buckets().len(), names.len());

        // A start that reads nothing new has nothing to write.
        std::fs::remove_dir_all(store.root()).unwrap();
        second.keep_for_next_start(&install).unwrap();
        assert!(!store.root().exists());

        // One new record is added to those that are kept already.
        assert_eq!(number(&second, &names[5]), Value::Int(5));
        assert_eq!(unpacked(&second), 1);
        first.keep_for_next_start(&install).unwrap();
        second.keep_for_next_start(&install).unwrap();
        let third = start();
        assert_eq!(number(&third, &names[3]), Value::Int(3));
        assert_eq!(number(&third, &names[5]), Value::Int(5));
        assert_eq!(unpacked(&third), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_damaged_file_is_not_used() {
        let (root, install) = mixed_install();
        let store = store_in(&root);
        let start = || PrototypeCatalog::from_store_or_install(store.clone(), &install);
        let first = start();
        first.fields_by_name(&install, "npc.test.A").unwrap();
        first.keep_for_next_start(&install).unwrap();
        let key = &first.files.as_ref().unwrap().key;
        let kept = |catalog: &PrototypeCatalog| catalog.record_cache.lock().unwrap().entries.len();
        assert_eq!(kept(&start()), 1);

        let records = store.get(START_RECORDS, key).unwrap();
        let mut changed = records.clone();
        *changed.last_mut().unwrap() ^= 1;
        for damaged in [
            &changed[..],
            &records[..records.len() - 1],
            &records[..SUM / 2],
        ] {
            store.put(START_RECORDS, key, damaged).unwrap();
            let again = start();
            assert!(again.from_cache_folder(), "the list itself is as it was");
            assert_eq!(kept(&again), 0);
        }

        let mut list = store.get(LISTS, key).unwrap();
        *list.last_mut().unwrap() ^= 1;
        store.put(LISTS, key, &list).unwrap();
        let again = start();
        assert!(!again.from_cache_folder());
        assert_same_list(&again, &first);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_change_of_the_game_or_its_addons_makes_a_new_list() {
        let names = ["npc.test.guard".to_string()];
        let (root, install) = one_bucket_each(&names);
        // The addons of this computer are not part of the test.
        install.set_override_dir(None);
        let store = store_in(&root);
        let start = |install: &Install| {
            let catalog = PrototypeCatalog::from_store_or_install(store.clone(), install);
            (catalog.from_cache_folder(), catalog)
        };
        let (_, first) = start(&install);
        first.keep_for_next_start(&install).unwrap();
        assert!(start(&install).0);

        // An addon that changes one file of the game.
        let addon = root.join("override/resources/systemgenerated/buckets");
        std::fs::create_dir_all(&addon).unwrap();
        let record = write::bucket_record(77, "npc.test.addon", &fields(7));
        std::fs::write(addon.join("test_0.bkt"), write::bucket_of(&[record])).unwrap();
        install.set_override_dir(Some(root.join("override")));
        first.fields_by_name(&install, &names[0]).unwrap();
        first.keep_for_next_start(&install).unwrap();
        assert_eq!(
            files_of(&store, LISTS),
            1,
            "this list is from before the addon"
        );
        assert_eq!(files_of(&store, START_RECORDS), 0);
        let (read, with_addon) = start(&install);
        assert!(!read);
        assert!(with_addon.bucket_names.contains_key("npc.test.addon"));
        with_addon.keep_for_next_start(&install).unwrap();
        assert!(start(&install).0);

        // Without the addon the older list is right again.
        install.set_override_dir(None);
        let (read, without) = start(&install);
        assert!(read);
        assert_same_list(&without, &first);

        // A patch of the game.
        let path = root.join("Assets/swtor_main_global_1.tor");
        let record = write::bucket_record(78, "npc.test.after_the_patch", &fields(8));
        let hash = tor_vfs::hash::file_hash("/resources/systemgenerated/buckets/test_0.bkt");
        let bucket = write::bucket_of(&[record]);
        std::fs::write(&path, tor_vfs::myp::build(&[(hash, &bucket, false)])).unwrap();
        let patched = Install::open(&root).unwrap();
        patched.set_override_dir(None);
        let (read, patched) = start(&patched);
        assert!(!read);
        assert!(
            patched
                .bucket_names
                .contains_key("npc.test.after_the_patch")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_list_with_gaps_is_not_kept() {
        let bucket = write::bucket_of(&[write::bucket_record(1, "npc.test.a", &fields(1))]);
        let mut torn = bucket.clone();
        torn.truncate(torn.len() - 20);
        let bucket_hash = |n: usize| {
            let path = format!("/resources/systemgenerated/buckets/test_{n}.bkt");
            tor_vfs::hash::file_hash(&path)
        };
        for (second, unread) in [(bucket.clone(), 0), (torn, 1)] {
            let files = [(bucket_hash(0), bucket.clone()), (bucket_hash(1), second)];
            let (root, install) = install_of(&files);
            let store = store_in(&root);
            let catalog = PrototypeCatalog::from_store_or_install(store.clone(), &install);
            assert!(catalog.bucket_names.contains_key("npc.test.a"));
            assert_eq!(catalog.unread, unread);
            let kept = catalog.keep_for_next_start(&install);
            assert_eq!(kept.is_ok(), unread == 0);
            assert_eq!(files_of(&store, LISTS), 1 - unread as u64);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn only_the_newest_lists_stay() {
        let store_root = std::env::temp_dir().join(format!("oh_lists_{}", std::process::id()));
        let store = Store::at(&store_root);
        let mut roots = vec![];
        for n in 0..KEPT_FILES + 2 {
            // The system's clock for new files moves on in steps of a few ms.
            std::thread::sleep(std::time::Duration::from_millis(20));
            let names = [format!("npc.test.n{n}")];
            let (root, install) = one_bucket_each(&names);
            let catalog = PrototypeCatalog::from_store_or_install(store.clone(), &install);
            catalog.fields_by_name(&install, &names[0]).unwrap();
            catalog.keep_for_next_start(&install).unwrap();
            assert!(
                PrototypeCatalog::from_store_or_install(store.clone(), &install)
                    .from_cache_folder()
            );
            roots.push(root);
        }
        assert_eq!(files_of(&store, LISTS), KEPT_FILES);
        assert_eq!(files_of(&store, START_RECORDS), KEPT_FILES);
        roots.push(store_root);
        for root in roots {
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
