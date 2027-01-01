//! The object database as one walk: prototype and bucket records, by name
//! and by id, so a spawner's chain, an NPC's appearance and a
//! conversation's objects are lookups rather than walks of the install.
//!
//! Moved from the viewer so the `tor` command can resolve the same data
//! without a window (and without the renderer's dependencies).

use fmt_swtor::cnv::Conversation;
use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::npc_extra::{self, NpcExtra};
use fmt_swtor::gom::spawner::{CHANCE_FIELDS, SpawnChances};
use fmt_swtor::gom::{bucket, pack, prototype};
use fmt_swtor::qst::Quest;
use fmt_swtor::stg;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use tor_vfs::hash::U64Map;

use crate::spawners::{Spawner, SpawnerKind};

mod stored;

/// Field ids in the spawner -> record -> conversation chain. These are
/// data-model ids, not names or viewer-specific paths.
pub const SPAWNED_FQN: u64 = 0x4000_0049_b78d_6eec;
pub const SPAWNED_ID: u64 = 0x4000_000a_731c_d8ba;
pub const SPAWNER_ROWS: u64 = 0x4000_0002_aa61_0ec0;
pub const ENCOUNTER_SPAWNERS: u64 = 0x4000_0003_d9a5_2ab9;
pub const NPC_CONVERSATION: u64 = 0x4000_03d2_f6bc_02c2;
pub const CONVERSATION_NAME: u64 = 0x4000_0000_24c9_7989;
pub const PLACEABLE_CONVERSATION: u64 = 0x4000_0000_f082_7b5d;
pub const PLACEABLE_PROGRAM: u64 = 0x4000_000a_4fa1_4a25;
pub const HYD_EVENTS: u64 = 0x4000_0001_e389_e2e3;
pub const HYD_ACTION: u64 = 0x4000_0001_e534_6fa0;
pub const HYD_ARGUMENT: u64 = 0x4000_0001_e534_6faf;
pub const HYD_EVENT_GROUPS: u64 = 0x4000_0001_e52e_3b17;
pub const HYD_GROUP_CONDITION: u64 = 0x4000_0001_e52e_4395;
pub const HYD_GROUP_ACTIONS: u64 = 0x4000_0001_e52e_42ef;
pub const HYD_GUARDS: [u64; 3] = [
    0x4000_0002_9e1f_7013,
    0x4000_0002_a918_9c1a,
    0x4000_0034_bc12_6750,
];
pub const SPN_CLIENT_VISIBILITY_CONDITIONAL_ID: u64 = 0x4000_0042_9b5d_2c09;
pub const SPN_AUTO_START: u64 = 0x4000_0000_293d_be27;
/// `true` on an encounter whose group is there from the start.
pub const ENCOUNTER_ACTIVE: u64 = 0x4000_0004_1b1b_e4f1;
/// An encounter's slots, each with whether its member only joins later.
pub const ENCOUNTER_LATER_SLOTS: u64 = 0x4000_0003_e56c_4d97;
pub const SPN_DIFFICULTY_LEVEL_FLAGS: u64 = 0x4000_0011_0d71_700e;
pub const NPP_IS_INVISIBLE_APPEARANCE: u64 = 0x4000_004e_6243_cad8;

/// Visibility and spawn-gating metadata decoded from a spawner (`spn.*`)
/// and its creature appearance (`npp.*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpawnerVisibilityMeta {
    pub client_visibility_conditional_id: Option<u64>,
    pub auto_start: bool,
    pub difficulty_level_flags: Option<u32>,
    pub invisible_appearance: bool,
}

/// Whether a placed spawner is there when its area opens, by its records alone.
///
/// The rule is not read from the client. The authors of a third-party server
/// emulator compared recordings of the real servers with these fields. No
/// record in the install holds an explicit `false` for the start fields, so a
/// missing field and `false` count as the same here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SpawnStart {
    /// It is there from the start.
    Starts,
    /// Its encounter is not active, so nobody of the group is there.
    EncounterWaits,
    /// Its encounter is active, but this member only joins later.
    LaterWave,
    /// Its own spawner does not start by itself.
    SpawnerWaits,
    /// A record it needs cannot be read, so nothing is known.
    Unreadable,
}

/// Maximum number of decompressed `PBUK` buckets kept in memory simultaneously.
const MAX_CACHED_BUCKETS: usize = 64;

#[derive(Default)]
struct BucketCache {
    entries: U64Map<Arc<[u8]>>,
    order: VecDeque<u64>,
}

/// The most bytes of single records that are kept in memory.
const MAX_RECORD_BYTES: usize = 32 << 20;

/// The records that were asked for by themselves, each as its bucket holds it.
///
/// A bucket holds about 730 records of every kind, and the records of one area
/// are spread over all 997 buckets. So the [`MAX_CACHED_BUCKETS`] buckets that
/// are kept seldom hold the record that is asked for next, and reading one
/// small record unpacks a whole bucket. An area's loading asks for the same
/// records up to ten times, so each of them is kept by itself. The records that
/// were read first go first when they take more than [`MAX_RECORD_BYTES`].
#[derive(Default)]
struct RecordCache {
    entries: HashMap<(u64, u32), Arc<[u8]>>,
    order: VecDeque<(u64, u32)>,
    bytes: usize,
    /// How many records this start of the game has read from their buckets.
    read: usize,
}

impl RecordCache {
    fn keep(&mut self, key: (u64, u32), record: Arc<[u8]>) {
        if record.len() > MAX_RECORD_BYTES || self.entries.contains_key(&key) {
            return;
        }
        self.bytes += record.len();
        self.read += 1;
        self.entries.insert(key, record);
        self.order.push_back(key);
        while self.bytes > MAX_RECORD_BYTES {
            let Some(first) = self.order.pop_front() else {
                break;
            };
            if let Some(gone) = self.entries.remove(&first) {
                self.bytes -= gone.len();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NameTarget {
    Prototype(u64),
    Bucket(BucketRecord),
}

fn cmp_ascii_ci(a: &str, b: &str) -> std::cmp::Ordering {
    for (x, y) in a.bytes().zip(b.bytes()) {
        match x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase()) {
            std::cmp::Ordering::Equal => {}
            non_eq => return non_eq,
        }
    }
    a.len().cmp(&b.len())
}

fn starts_with_ascii_ci(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

#[derive(Default)]
pub struct PrototypeCatalog {
    by_name: HashMap<Arc<str>, u64>,
    /// Objects held inside `PBUK` buckets, by their full FQN. The bucket is
    /// read again on lookup; keeping only its hash and the record's slice
    /// avoids copying all of `global` into the catalog.
    bucket_names: HashMap<Arc<str>, BucketRecord>,
    /// Sorted `(original_name, target)` table ordered ASCII case-insensitively
    /// so prefix queries (`names_starting_with`, `records_starting_with`) run
    /// in O(log N) while sharing `Arc<str>` keys with `by_name` / `bucket_names`.
    sorted_names: Vec<(Arc<str>, NameTarget)>,
    /// Every named bucket object by id, whatever its kind: a conversation's
    /// speakers and the quests it checks are found here, in this same walk,
    /// not by walking the install again when one opens.
    objects_by_id: U64Map<BucketRecord>,
    /// Bounded LRU of decompressed `PBUK` bucket bytes shared across lookups so
    /// repeated spawner/NPC/conversation queries do not re-decompress the same
    /// bucket and full mission scans cannot balloon memory.
    bucket_cache: std::sync::Mutex<BucketCache>,
    /// The records that were read one at a time.
    record_cache: std::sync::Mutex<RecordCache>,
    /// `itmAppearanceDatatable` by lower-case weapon appearance name, read at
    /// its first use.
    weapon_rows:
        std::sync::OnceLock<HashMap<String, fmt_swtor::gom::outfits::WeaponAppearanceEntry>>,
    /// The NPC records' own rules by record name, each read at its first use.
    npc_extras: std::sync::Mutex<HashMap<String, Arc<NpcExtra>>>,
    /// The idle packages, read at their first use.
    idles: std::sync::OnceLock<crate::idles::IdleTable>,
    /// The files that keep this list for the next start of the game.
    files: Option<stored::Files>,
    /// How many buckets and prototypes are in the install but could not be
    /// read, so that their records are missing here.
    unread: usize,
    /// The size of each species, read at its first use.
    species: std::sync::OnceLock<fmt_swtor::gom::known::SpeciesTable>,
}

/// Where one field record sits inside its bucket: the bucket entry hash, the
/// record's compressed payload range, and its name. `data_at` is used for the
/// field stream's padding; `header_ids` is the record's id count.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BucketRecord {
    /// The object's own id, as its bucket names it.
    id: u64,
    bucket: u64,
    raw_at: u32,
    raw_len: u32,
    data_at: u16,
    header_ids: u16,
    name_at: u32,
    /// Names are short (`npc.location.ship.generic.c2n2`); a `u16` holds one.
    name_len: u16,
    /// Whether the record's field payload is compressed (flag bit 0 in `PBUK`).
    compressed: bool,
}

impl BucketRecord {
    fn bucket_bytes(
        self,
        install: &tor_vfs::Install,
        cache: &std::sync::Mutex<BucketCache>,
    ) -> Result<Arc<[u8]>, String> {
        // Check cache under lock first; on miss, decompress outside the lock
        // so concurrent threads are not serialized on archive I/O.
        if let Some(bytes) = cache.lock().unwrap().entries.get(&self.bucket) {
            return Ok(Arc::clone(bytes));
        }
        let bytes: Arc<[u8]> = install
            .read_hash(self.bucket)
            .ok_or_else(|| "bucket is not in the install".to_string())?
            .map_err(|e| e.to_string())?
            .into_owned()
            .into();
        let mut guard = cache.lock().unwrap();
        if !guard.entries.contains_key(&self.bucket) {
            if guard.entries.len() >= MAX_CACHED_BUCKETS
                && let Some(evict) = guard.order.pop_front()
            {
                guard.entries.remove(&evict);
            }
            guard.entries.insert(self.bucket, Arc::clone(&bytes));
            guard.order.push_back(self.bucket);
        }
        Ok(bytes)
    }

    /// The record's name, from the bucket's own bytes.
    fn name_in(self, bytes: &[u8]) -> Result<String, String> {
        let start = self.name_at as usize;
        let end = start + self.name_len as usize;
        let name = bytes
            .get(start..end)
            .ok_or_else(|| "bucket record's name is outside its bucket".to_string())?;
        Ok(String::from_utf8_lossy(name).into_owned())
    }

    /// The record's decoded fields, from the bucket's own bytes.
    fn fields_in(self, bytes: &[u8]) -> Result<Fields, String> {
        let start = self.raw_at as usize;
        let end = start + self.raw_len as usize;
        let raw = bytes
            .get(start..end)
            .ok_or_else(|| "bucket record is outside its bucket".to_string())?;
        let node = fmt_swtor::gom::Node {
            id: 0,
            name: "",
            raw,
            compressed: self.compressed,
            layout: Some((self.data_at as usize, self.header_ids as usize)),
        };
        node.decode().map_err(|e| e.to_string())
    }

    /// Only the requested top-level fields of the record, decoded via
    /// [`fmt_swtor::gom::fields::find_fields`] without building the full AST.
    fn find_fields_in(self, bytes: &[u8], wanted: &[u64]) -> Result<Vec<Field>, String> {
        let start = self.raw_at as usize;
        let end = start + self.raw_len as usize;
        let raw = bytes
            .get(start..end)
            .ok_or_else(|| "bucket record is outside its bucket".to_string())?;
        let node = fmt_swtor::gom::Node {
            id: 0,
            name: "",
            raw,
            compressed: self.compressed,
            layout: Some((self.data_at as usize, self.header_ids as usize)),
        };
        node.find_fields(wanted).map_err(|e| e.to_string())
    }

    /// The record's name and its fields cut out of its bucket, one after the
    /// other. [`Self::by_itself`] says where the two are in it.
    fn cut_from(self, bucket: &[u8]) -> Result<Arc<[u8]>, String> {
        let part = |at: u32, len: usize| bucket.get(at as usize..at as usize + len);
        let name = part(self.name_at, self.name_len as usize)
            .ok_or_else(|| "bucket record's name is outside its bucket".to_string())?;
        let raw = part(self.raw_at, self.raw_len as usize)
            .ok_or_else(|| "bucket record is outside its bucket".to_string())?;
        Ok([name, raw].concat().into())
    }

    /// The record as [`Self::cut_from`] leaves it.
    fn by_itself(self) -> Self {
        Self {
            name_at: 0,
            raw_at: u32::from(self.name_len),
            ..self
        }
    }
}

fn bucket_record_fields(
    install: &tor_vfs::Install,
    record: BucketRecord,
    name: &str,
    bytes: &[u8],
) -> Result<Fields, String> {
    if install.has_node_overrides()
        && let Some(res) = install.read_node_override(name)
    {
        let ov_bytes = res.map_err(|e| e.to_string())?;
        return fmt_swtor::gom::decode_node_override(&ov_bytes).map_err(|e| e.to_string());
    }
    record.fields_in(bytes)
}

pub trait PrototypeSource {
    fn fields_by_name(&self, name: &str) -> Result<Fields, String>;
    fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String>;

    fn fields_by_id(&self, id: u64) -> Result<Fields, String> {
        self.fields_and_name_by_id(id).map(|(_, fields)| fields)
    }

    /// Decodes only the requested top-level field IDs of a record by name.
    fn find_fields_by_name(&self, name: &str, wanted: &[u64]) -> Result<Vec<Field>, String> {
        let fields = self.fields_by_name(name)?;
        Ok(fields
            .fields
            .into_iter()
            .filter(|f| wanted.contains(&f.id))
            .collect())
    }

    /// Decodes only the requested top-level field IDs of a record by id.
    fn find_fields_by_id(&self, id: u64, wanted: &[u64]) -> Result<Vec<Field>, String> {
        let fields = self.fields_by_id(id)?;
        Ok(fields
            .fields
            .into_iter()
            .filter(|f| wanted.contains(&f.id))
            .collect())
    }

    /// A record's id by its name, where the source can tell.
    fn id_by_name(&self, _name: &str) -> Option<u64> {
        None
    }
}

/// The install's records through the catalog, for a reader that takes a
/// [`PrototypeSource`]: spawner rows and the records they name are looked up
/// the same way the viewer looks them up.
pub struct InstallSource<'a> {
    pub catalog: &'a PrototypeCatalog,
    pub install: &'a tor_vfs::Install,
}

impl PrototypeSource for InstallSource<'_> {
    fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
        self.catalog.fields_by_name(self.install, name)
    }

    fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
        self.catalog.fields_and_name_by_id(self.install, id)
    }

    fn find_fields_by_name(&self, name: &str, wanted: &[u64]) -> Result<Vec<Field>, String> {
        self.catalog.find_fields_by_name(self.install, name, wanted)
    }

    fn find_fields_by_id(&self, id: u64, wanted: &[u64]) -> Result<Vec<Field>, String> {
        self.catalog.find_fields_by_id(self.install, id, wanted)
    }

    fn id_by_name(&self, name: &str) -> Option<u64> {
        self.catalog.id_by_name(self.install, name)
    }
}

impl PrototypeCatalog {
    /// Name `id` so lookups by that name find it, as building the catalog
    /// from the install does.
    pub fn index_name(&mut self, name: &str, id: u64) {
        let key: Arc<str> = Arc::from(name);
        self.by_name.insert(Arc::clone(&key), id);
        let pos = self
            .sorted_names
            .partition_point(|(k, _)| cmp_ascii_ci(k, &key) == std::cmp::Ordering::Less);
        self.sorted_names
            .insert(pos, (key, NameTarget::Prototype(id)));
    }
    /// The install's names, for the viewer and the area tools: every record
    /// kind they ask for by name, but not the ~131,000 ability names, which
    /// none of them looks up.
    pub fn new(install: &tor_vfs::Install) -> Self {
        Self::build(install, false)
    }

    /// As [`new`](Self::new), and also indexes `abl` names, the `epp`
    /// effect scripts abilities name, and the ability packages (`apc`, `apn`
    /// and `class`) that list them, for the ability reader
    /// ([`crate::abilities`]) and the action reader ([`crate::actions`]),
    /// which are the callers that look them up by name. The walk is the same; only the ability names are
    /// extra, so a run that does not read abilities pays nothing for them.
    pub fn with_abilities(install: &tor_vfs::Install) -> Self {
        Self::build(install, true)
    }

    fn build(install: &tor_vfs::Install, abilities: bool) -> Self {
        // Fast path: locate `PINF` and `PBCK` inside `swtor_main_global*`
        // archives instead of sweeping all 812,754 entries across every `.tor`.
        let (proto_hashes, bucket_hashes) = Self::discover_sources(install);
        // The game items that addons start a new item from, by name.
        let new_items = install.new_items();
        let likes: std::collections::HashSet<&str> = new_items
            .iter()
            .flat_map(|items| items.iter())
            .filter_map(|item| item.like.as_deref())
            .collect();

        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(8);

        let unread = std::sync::atomic::AtomicUsize::new(0);
        let not_read = || {
            unread.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        };
        type BucketEntries = (Vec<(u64, BucketRecord)>, Vec<(Arc<str>, BucketRecord)>);
        let parse_bucket = |hash: u64| -> BucketEntries {
            let mut ids = Vec::new();
            let mut names = Vec::new();
            let Some(bytes) = install.read_hash(hash) else {
                return (ids, names);
            };
            let Ok(bytes) = bytes else {
                not_read();
                return (ids, names);
            };
            let Ok(nodes) = bucket::read(&bytes) else {
                not_read();
                return (ids, names);
            };
            let base = bytes.as_ptr() as usize;
            ids.reserve(nodes.len());
            for node in nodes {
                let Some((data_at, header_ids)) = node.layout else {
                    continue;
                };
                let Ok(raw_at) = u32::try_from(node.raw.as_ptr() as usize - base) else {
                    continue;
                };
                let Ok(raw_len) = u32::try_from(node.raw.len()) else {
                    continue;
                };
                let Ok(name_at) = u32::try_from(node.name.as_ptr() as usize - base) else {
                    continue;
                };
                let Ok(name_len) = u16::try_from(node.name.len()) else {
                    continue;
                };
                let record = BucketRecord {
                    id: node.id,
                    bucket: hash,
                    raw_at,
                    raw_len,
                    data_at: data_at as u16,
                    header_ids: header_ids as u16,
                    name_at,
                    name_len,
                    compressed: node.compressed,
                };
                ids.push((node.id, record));
                let wanted = matches!(
                    node.kind(),
                    "npc"
                        | "npp"
                        | "plc"
                        | "spn"
                        | "enc"
                        | "hyd"
                        | "cnv"
                        | "stg"
                        // The camera templates that stages name.
                        | "cam"
                        | "dyn"
                        | "qst"
                        | "class"
                        | "dis"
                        | "world"
                        | "cdx"
                        // Conditions that scripts ask for by name.
                        | "cnd"
                        // Phases, which the walls at story entrances are
                        // built from.
                        | "phs"
                        // Map note templates, taxi terminals, and patrol paths
                        // (`crate::taxi`, `crate::patrols`).
                        | "mpn"
                        | "tax"
                        | "pth"
                ) || (abilities
                    && matches!(node.kind(), "abl" | "epp" | "apc" | "apn"))
                    || (node.kind() == "dynamic"
                        && (node.name.starts_with("dynamic.skincolor.")
                            || node.name.starts_with("dynamic.haircolor.")
                            || node.name.starts_with("dynamic.eyecolor.")
                            || node.name.starts_with("dynamic.garmenthue.")))
                    || (node.kind() == "itm"
                        && (crate::scripted_items::named_by_scripts(node.name)
                            || node.name.contains(".ilvl_0160.artifact.")
                            || likes.contains(node.name)
                            // A new character's gear (the inventory's
                            // starter items).
                            || node.name.starts_with("itm.gen.quest.starting_items.")
                            || node.name.starts_with("itm.custom.vanity.origin_story.")
                            // The lightsaber workbench's colours.
                            || node.name.starts_with("itm.mod.color_crystal.")
                            // Random gear and grey junk: estimated drops.
                            || node.name.starts_with("itm.eq.random.")
                            || node.name.starts_with("itm.loot.global.junk.")))
                    || !node.name.contains('.');
                if wanted {
                    names.push((Arc::from(node.name), record));
                }
            }
            (ids, names)
        };

        let parse_proto = |hash: u64| -> Option<(Arc<str>, u64)> {
            let bytes = install.read_hash(hash)?.inspect_err(|_| not_read()).ok()?;
            let node = prototype::read(&bytes).inspect_err(|_| not_read()).ok()?;
            Some((Arc::from(node.name), hash))
        };

        let (proto_pairs, bucket_parts) =
            if workers <= 1 || (proto_hashes.len() + bucket_hashes.len() < 32) {
                let protos: Vec<(Arc<str>, u64)> = proto_hashes
                    .iter()
                    .filter_map(|&h| parse_proto(h))
                    .collect();
                let buckets: Vec<_> = bucket_hashes.iter().map(|&h| parse_bucket(h)).collect();
                (protos, buckets)
            } else {
                let next_p = std::sync::atomic::AtomicUsize::new(0);
                let next_b = std::sync::atomic::AtomicUsize::new(0);
                let prio = tor_vfs::priority::Inherit::here();
                std::thread::scope(|scope| {
                    let mut handles = Vec::with_capacity(workers);
                    for _ in 0..workers {
                        handles.push(scope.spawn(|| {
                            tor_vfs::priority::inherit(prio);
                            let mut local_p = Vec::new();
                            loop {
                                let i = next_p.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if i >= proto_hashes.len() {
                                    break;
                                }
                                if let Some(pair) = parse_proto(proto_hashes[i]) {
                                    local_p.push(pair);
                                }
                            }
                            let mut local_b = Vec::new();
                            loop {
                                let i = next_b.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if i >= bucket_hashes.len() {
                                    break;
                                }
                                local_b.push(parse_bucket(bucket_hashes[i]));
                            }
                            (local_p, local_b)
                        }));
                    }
                    let mut all_p = Vec::with_capacity(proto_hashes.len());
                    let mut all_b = Vec::with_capacity(bucket_hashes.len());
                    for h in handles {
                        if let Ok((lp, lb)) = h.join() {
                            all_p.extend(lp);
                            all_b.extend(lb);
                        }
                    }
                    (all_p, all_b)
                })
            };

        let mut by_name: HashMap<Arc<str>, u64> = HashMap::with_capacity(proto_pairs.len());
        for (name, hash) in proto_pairs {
            by_name.entry(name).or_insert(hash);
        }
        let total_ids: usize = bucket_parts.iter().map(|(ids, _)| ids.len()).sum();
        let total_names: usize = bucket_parts.iter().map(|(_, names)| names.len()).sum();
        let mut objects_by_id = U64Map::with_capacity_and_hasher(total_ids, Default::default());
        let mut bucket_names: HashMap<Arc<str>, BucketRecord> = HashMap::with_capacity(total_names);
        for (ids, names) in bucket_parts {
            for (id, rec) in ids {
                objects_by_id.entry(id).or_insert(rec);
            }
            for (name, rec) in names {
                bucket_names.entry(name).or_insert(rec);
            }
        }
        let mut sorted_names = Vec::with_capacity(by_name.len() + bucket_names.len());
        for (name, &hash) in &by_name {
            sorted_names.push((Arc::clone(name), NameTarget::Prototype(hash)));
        }
        for (name, &rec) in &bucket_names {
            sorted_names.push((Arc::clone(name), NameTarget::Bucket(rec)));
        }
        sorted_names.sort_unstable_by(|a, b| cmp_ascii_ci(&a.0, &b.0).then_with(|| a.0.cmp(&b.0)));

        Self {
            by_name,
            bucket_names,
            sorted_names,
            objects_by_id,
            bucket_cache: std::sync::Mutex::new(BucketCache::default()),
            record_cache: std::sync::Mutex::new(RecordCache::default()),
            weapon_rows: std::sync::OnceLock::new(),
            npc_extras: std::sync::Mutex::default(),
            idles: std::sync::OnceLock::new(),
            files: None,
            unread: unread.into_inner(),
            species: std::sync::OnceLock::new(),
        }
    }

    /// Locates prototype and bucket archive hashes using `PINF`/`PBCK` from
    /// `swtor_main_global*` when present, falling back to a full sweep only
    /// for synthetic test installs that lack `PINF`/`PBCK`.
    fn discover_sources(install: &tor_vfs::Install) -> (Vec<u64>, Vec<u64>) {
        // Try known `PINF`/`PBCK` paths first so normal launches never need to
        // load `kinds-*.bin` or probe `swtor_main_global*` entries.
        let mut pinf = None;
        let mut pbck = None;
        for path in [
            "/resources/systemgenerated/prototypes.info",
            "/resources/systemgenerated/client.gom.pinf",
        ] {
            let h = tor_vfs::hash::game_path_hash(path);
            if let Some(Ok(p)) = install.read_prefix(path, 4)
                && p.starts_with(pack::PINF_MAGIC)
            {
                pinf = Some(h);
                break;
            }
        }
        for path in [
            "/resources/systemgenerated/buckets.info",
            "/resources/systemgenerated/client.gom.pbck",
        ] {
            let h = tor_vfs::hash::game_path_hash(path);
            if let Some(Ok(p)) = install.read_prefix(path, 4)
                && p.starts_with(pack::PBCK_MAGIC)
            {
                pbck = Some(h);
                break;
            }
        }
        if pinf.is_none() || pbck.is_none() {
            for (h, l) in install.iter() {
                let name = install
                    .archive_path(l.archive)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if !name.starts_with("swtor_main_global") {
                    continue;
                }
                match install.read_hash_prefix(*h, 4) {
                    Some(Ok(p)) if p.starts_with(pack::PINF_MAGIC) => pinf = Some(*h),
                    Some(Ok(p)) if p.starts_with(pack::PBCK_MAGIC) => pbck = Some(*h),
                    _ => {}
                }
                if pinf.is_some() && pbck.is_some() {
                    break;
                }
            }
        }
        if let (Some(p), Some(b)) = (pinf, pbck)
            && let Some(Ok(objects_bytes)) = install.read_hash(p)
            && let Some(Ok(buckets_bytes)) = install.read_hash(b)
            && let Ok(objects) = pack::objects(&objects_bytes)
            && let Ok(buckets) = pack::buckets(&buckets_bytes)
        {
            let bucket_hashes: Vec<u64> = buckets
                .iter()
                .map(|name| tor_vfs::hash::game_path_hash(&pack::bucket_path(name)))
                .collect();
            let proto_hashes: Vec<u64> = objects
                .iter()
                .filter(|o| o.is_prototype())
                .map(|o| tor_vfs::hash::game_path_hash(&pack::prototype_path(o.id)))
                .collect();
            return (proto_hashes, bucket_hashes);
        }
        let mut proto_hashes = Vec::new();
        let mut bucket_hashes = Vec::new();
        for hash in install.sweep_order() {
            let Some(Ok(head)) = install.read_hash_prefix(hash, 4) else {
                continue;
            };
            if &head[..] == prototype::MAGIC {
                proto_hashes.push(hash);
            } else if &head[..] == bucket::MAGIC {
                bucket_hashes.push(hash);
            }
        }
        (proto_hashes, bucket_hashes)
    }

    /// The row of `itmAppearanceDatatable` a weapon appearance name
    /// (`itm.*`'s `cbtWeaponAppearanceSpec`) picks.
    pub fn weapon_row(
        &self,
        install: &tor_vfs::Install,
        spec: &str,
    ) -> Option<std::borrow::Cow<'_, fmt_swtor::gom::outfits::WeaponAppearanceEntry>> {
        use std::borrow::Cow;
        // An addon's weapon: the row of the weapon it is like, with its mesh.
        if let Some(item) = install.new_item(spec) {
            let like = item.like.as_deref()?;
            let id = match like.strip_prefix("0x") {
                Some(hex) => u64::from_str_radix(hex, 16).ok()?,
                None => self.id_by_name(install, like)?,
            };
            let (_, fields) = self.fields_and_name_by_id(install, id).ok()?;
            let like = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
            let row = self.weapon_row(install, &like.weapon_appearance_spec?)?;
            return Some(Cow::Owned(fmt_swtor::gom::outfits::WeaponAppearanceEntry {
                model: item.weapon.clone(),
                ..row.into_owned()
            }));
        }
        self.weapon_rows
            .get_or_init(|| {
                self.fields_by_name(install, "itmAppearanceDatatable")
                    .map(|f| fmt_swtor::gom::outfits::parse_weapon_datatable(&f))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(name, row)| (name.to_ascii_lowercase(), row))
                    .collect()
            })
            .get(&spec.to_ascii_lowercase())
            .map(Cow::Borrowed)
    }

    /// The size of each species (`chrSpeciesScalePrototype`). Empty when the
    /// install has no such table.
    pub fn species_sizes(
        &self,
        install: &tor_vfs::Install,
    ) -> &fmt_swtor::gom::known::SpeciesTable {
        use fmt_swtor::gom::known;
        self.species.get_or_init(|| {
            self.fields_by_name(install, known::CHR_SPECIES_SCALE_PROTOTYPE)
                .map(|fields| known::SpeciesTable::from_fields(&fields))
                .unwrap_or_default()
        })
    }

    /// One record by itself, with the bytes that hold it. Its bucket is only
    /// unpacked when the record was not read before (see [`RecordCache`]).
    fn one_record(
        &self,
        install: &tor_vfs::Install,
        record: BucketRecord,
    ) -> Result<(BucketRecord, Arc<[u8]>), String> {
        let key = (record.bucket, record.raw_at);
        let known = self.record_cache.lock().unwrap().entries.get(&key).cloned();
        let bytes = match known {
            Some(bytes) => bytes,
            None => {
                let bytes = record.cut_from(&record.bucket_bytes(install, &self.bucket_cache)?)?;
                self.record_cache
                    .lock()
                    .unwrap()
                    .keep(key, Arc::clone(&bytes));
                bytes
            }
        };
        Ok((record.by_itself(), bytes))
    }

    /// A record by name, decoded.
    pub fn fields_by_name(&self, install: &tor_vfs::Install, name: &str) -> Result<Fields, String> {
        if let Some(item) = install.new_item(name) {
            return crate::new_items::record(self, install, &item, item.id).map(|(_, f)| f);
        }
        if let Some(res) = install.read_node_override(name) {
            let bytes = res.map_err(|e| e.to_string())?;
            return fmt_swtor::gom::decode_node_override(&bytes).map_err(|e| e.to_string());
        }
        if let Some(hash) = self.by_name.get(name) {
            let bytes = install
                .read_hash(*hash)
                .ok_or_else(|| format!("object {name} is not in the install"))?
                .map_err(|e| e.to_string())?;
            return prototype::read(&bytes)
                .map_err(|e| e.to_string())?
                .decode()
                .map_err(|e| e.to_string());
        }
        let record = self
            .bucket_names
            .get(name)
            .ok_or_else(|| format!("no object named {name}"))?;
        let (record, bytes) = self.one_record(install, *record)?;
        record.fields_in(&bytes)
    }

    /// Only the requested top-level fields of a record by name, decoded without
    /// allocating the full recursive AST.
    pub fn find_fields_by_name(
        &self,
        install: &tor_vfs::Install,
        name: &str,
        wanted: &[u64],
    ) -> Result<Vec<Field>, String> {
        if install.new_item(name).is_some() {
            let mut fields = self.fields_by_name(install, name)?.fields;
            fields.retain(|field| wanted.contains(&field.id));
            return Ok(fields);
        }
        if let Some(res) = install.read_node_override(name) {
            let bytes = res.map_err(|e| e.to_string())?;
            return fmt_swtor::gom::find_fields_node_override(&bytes, wanted)
                .map_err(|e| e.to_string());
        }
        if let Some(hash) = self.by_name.get(name) {
            let bytes = install
                .read_hash(*hash)
                .ok_or_else(|| format!("object {name} is not in the install"))?
                .map_err(|e| e.to_string())?;
            return prototype::read(&bytes)
                .map_err(|e| e.to_string())?
                .find_fields(wanted)
                .map_err(|e| e.to_string());
        }
        let record = self
            .bucket_names
            .get(name)
            .ok_or_else(|| format!("no object named {name}"))?;
        let (record, bytes) = self.one_record(install, *record)?;
        record.find_fields_in(&bytes, wanted)
    }

    /// Only the requested top-level fields of a record by id, decoded without
    /// allocating the full recursive AST.
    pub fn find_fields_by_id(
        &self,
        install: &tor_vfs::Install,
        id: u64,
        wanted: &[u64],
    ) -> Result<Vec<Field>, String> {
        if install.new_item_by_id(id).is_some() {
            let mut fields = self.fields_and_name_by_id(install, id)?.1.fields;
            fields.retain(|field| wanted.contains(&field.id));
            return Ok(fields);
        }
        if let Some(record) = self.objects_by_id.get(&id) {
            let (record, bytes) = self.one_record(install, *record)?;
            if install.has_node_overrides()
                && let Ok(name) = record.name_in(&bytes)
                && let Some(res) = install.read_node_override(&name)
            {
                let ov_bytes = res.map_err(|e| e.to_string())?;
                return fmt_swtor::gom::find_fields_node_override(&ov_bytes, wanted)
                    .map_err(|e| e.to_string());
            }
            return record.find_fields_in(&bytes, wanted);
        }
        let path = format!("/resources/systemgenerated/prototypes/{id}.node");
        let bytes = install
            .read(&path)
            .ok_or_else(|| format!("object {id:#018x} is not in the install"))?
            .map_err(|e| e.to_string())?;
        let node = prototype::read(&bytes).map_err(|e| e.to_string())?;
        if install.has_node_overrides()
            && let Some(res) = install.read_node_override(node.name)
        {
            let ov_bytes = res.map_err(|e| e.to_string())?;
            return fmt_swtor::gom::find_fields_node_override(&ov_bytes, wanted)
                .map_err(|e| e.to_string());
        }
        node.find_fields(wanted).map_err(|e| e.to_string())
    }

    /// Clears cached decompressed `PBUK` buckets and records so subsequent
    /// lookups re-read from `install` (for example after an addon reload).
    pub fn clear_caches(&self) {
        if let Ok(mut guard) = self.bucket_cache.lock() {
            guard.entries.clear();
            guard.order.clear();
        }
        if let Ok(mut guard) = self.record_cache.lock() {
            *guard = RecordCache::default();
        }
        if let Ok(mut known) = self.npc_extras.lock() {
            known.clear();
        }
    }

    /// The rules an `npc.*` record sets beside its fight, such as its
    /// creature types. The record is read once, so this may be asked for
    /// every unit a condition tests.
    pub fn npc_extra(&self, install: &tor_vfs::Install, record: &str) -> Option<Arc<NpcExtra>> {
        if let Ok(known) = self.npc_extras.lock()
            && let Some(extra) = known.get(record)
        {
            return Some(Arc::clone(extra));
        }
        let fields = self
            .find_fields_by_name(install, record, &npc_extra::FIELDS)
            .ok()?;
        let extra = Arc::new(NpcExtra::from_fields(&fields));
        if let Ok(mut known) = self.npc_extras.lock() {
            known.insert(record.to_string(), Arc::clone(&extra));
        }
        Some(extra)
    }

    /// The idle package the NPC at `spawner` plays while nothing else asks
    /// for its body (see [`crate::idles`]).
    pub fn idle_for_spawner(
        &self,
        install: &tor_vfs::Install,
        spawner: &Spawner,
    ) -> Option<crate::idles::IdlePackage> {
        let source = InstallSource {
            catalog: self,
            install,
        };
        self.idles
            .get_or_init(|| crate::idles::IdleTable::read(&source))
            .for_spawner(&source, spawner)
            .cloned()
    }

    /// The codex entry carried by the NPC at a spawner, by its record's name.
    /// A spawner whose NPCs do not all carry the same entry answers `None`,
    /// because its name alone does not tell which of them stands there.
    pub fn codex_of_spawner(&self, install: &tor_vfs::Install, spawner: &str) -> Option<String> {
        let source = InstallSource {
            catalog: self,
            install,
        };
        let entry = shared_codex(
            npc_records_from(&source, spawner)
                .iter()
                .map(|record| self.npc_extra(install, record)?.codex),
        )?;
        self.name_by_id(install, entry)
    }

    /// Sorts ids so those in one bucket come together (ids outside the
    /// buckets last): reading many records in this order decompresses each
    /// bucket once instead of again whenever the bucket cache has let it go.
    pub fn sort_by_bucket(&self, ids: &mut [u64]) {
        ids.sort_unstable_by_key(|id| {
            let bucket = self.objects_by_id.get(id).map(|r| r.bucket);
            (bucket.is_none(), bucket.unwrap_or(0), *id)
        });
    }

    /// A record and its name, by id: from the catalog's buckets, else from
    /// the prototypes the install keeps by id.
    pub fn fields_and_name_by_id(
        &self,
        install: &tor_vfs::Install,
        id: u64,
    ) -> Result<(String, Fields), String> {
        if let Some(item) = install.new_item_by_id(id) {
            return crate::new_items::record(self, install, &item, id);
        }
        if let Some(record) = self.objects_by_id.get(&id) {
            let (record, bytes) = self.one_record(install, *record)?;
            let name = record.name_in(&bytes)?;
            if install.has_node_overrides()
                && let Some(res) = install.read_node_override(&name)
            {
                let ov_bytes = res.map_err(|e| e.to_string())?;
                let fields =
                    fmt_swtor::gom::decode_node_override(&ov_bytes).map_err(|e| e.to_string())?;
                return Ok((name, fields));
            }
            return Ok((name, record.fields_in(&bytes)?));
        }
        let path = format!("/resources/systemgenerated/prototypes/{id}.node");
        let bytes = install
            .read(&path)
            .ok_or_else(|| format!("object {id:#018x} is not in the install"))?
            .map_err(|e| e.to_string())?;
        let node = prototype::read(&bytes).map_err(|e| e.to_string())?;
        let name = node.name.to_string();
        if install.has_node_overrides()
            && let Some(res) = install.read_node_override(&name)
        {
            let ov_bytes = res.map_err(|e| e.to_string())?;
            let fields =
                fmt_swtor::gom::decode_node_override(&ov_bytes).map_err(|e| e.to_string())?;
            return Ok((name, fields));
        }
        let fields = node.decode().map_err(|e| e.to_string())?;
        Ok((name, fields))
    }

    /// The record a spawner's data names, after any encounter slot.
    pub fn spawner_record(
        &self,
        install: &tor_vfs::Install,
        spawner: &Spawner,
    ) -> Result<Fields, String> {
        let source = InstallSource {
            catalog: self,
            install,
        };
        spawner_fields_from(&source, spawner)
    }

    /// Whether a spawner spawns nothing (see [`spawns_nothing_from`]).
    pub fn spawns_nothing(&self, install: &tor_vfs::Install, spawner: &Spawner) -> bool {
        let source = InstallSource {
            catalog: self,
            install,
        };
        spawns_nothing_from(&source, spawner)
    }

    /// The records a spawner spawns, by name (see [`spawned_records_from`]).
    pub fn spawned_records(
        &self,
        install: &tor_vfs::Install,
        spawner: &Spawner,
    ) -> Result<Vec<(String, Fields)>, String> {
        let source = InstallSource {
            catalog: self,
            install,
        };
        spawned_records_from(&source, spawner)
    }

    /// Visibility and spawn-gating metadata for `spawner`, decoded from its
    /// `spn.*` record (via any encounter slot) and, for creature spawners,
    /// its spawned NPC's `npp.*` appearance record.
    pub fn spawner_visibility_meta(
        &self,
        install: &tor_vfs::Install,
        spawner: &Spawner,
    ) -> Result<SpawnerVisibilityMeta, String> {
        let source = InstallSource {
            catalog: self,
            install,
        };
        spawner_visibility_meta_from(&source, spawner)
    }

    /// Resolves the `npp.*` appearance record fields for an `npc.*` record name.
    pub fn npp_fields_for_npc(
        &self,
        install: &tor_vfs::Install,
        npc_name: &str,
    ) -> Option<fmt_swtor::gom::fields::Fields> {
        let npc_fields = self.fields_by_name(install, npc_name).ok()?;
        let source = InstallSource {
            catalog: self,
            install,
        };
        npp_fields_from(&source, &npc_fields)
    }

    /// The id of an indexed record, by name: a bucket record's own id, or a
    /// prototype's id from its file.
    pub fn id_by_name(&self, install: &tor_vfs::Install, name: &str) -> Option<u64> {
        if let Some(item) = install.new_item(name) {
            return Some(item.id);
        }
        if let Some(record) = self.bucket_names.get(name) {
            return Some(record.id);
        }
        let hash = self.by_name.get(name)?;
        let bytes = install.read_hash(*hash).and_then(Result::ok)?;
        prototype::read(&bytes).ok().map(|node| node.id)
    }

    /// The name of an object the catalog indexed, by id.
    /// [`name_by_id`](Self::name_by_id) for many records at once, each
    /// bucket read once. Looked up one by one, every mission's kill and talk
    /// targets cycled the bounded bucket cache, decompressing the same
    /// buckets again and again: the mission read went from 2 s to 32 s.
    pub fn names_by_ids(
        &self,
        install: &tor_vfs::Install,
        ids: impl IntoIterator<Item = u64>,
    ) -> HashMap<u64, String> {
        let mut by_bucket: HashMap<u64, Vec<(u64, BucketRecord)>> = HashMap::new();
        let mut out = HashMap::new();
        for id in ids {
            if let Some(item) = install.new_item_by_id(id) {
                out.insert(id, item.record.clone());
            } else if let Some(record) = self.objects_by_id.get(&id) {
                by_bucket
                    .entry(record.bucket)
                    .or_default()
                    .push((id, *record));
            }
        }
        for records in by_bucket.into_values() {
            let Some((_, first)) = records.first() else {
                continue;
            };
            let Ok(bytes) = first.bucket_bytes(install, &self.bucket_cache) else {
                continue;
            };
            for (id, record) in records {
                if let Ok(name) = record.name_in(&bytes) {
                    out.insert(id, name);
                }
            }
        }
        out
    }

    pub fn name_by_id(&self, install: &tor_vfs::Install, id: u64) -> Option<String> {
        if let Some(item) = install.new_item_by_id(id) {
            return Some(item.record.clone());
        }
        let record = *self.objects_by_id.get(&id)?;
        let (record, bytes) = self.one_record(install, record).ok()?;
        record.name_in(&bytes).ok()
    }

    /// Every indexed record whose name starts with `prefix`, with its decoded
    /// fields, sorted by name: a whole kind of record, for a walk that needs
    /// all of them (`tor motions` reads every ability). Each bucket is read
    /// once however many of its records are wanted, and prototypes one each.
    pub fn fields_starting_with(
        &self,
        install: &tor_vfs::Install,
        prefix: &str,
    ) -> Vec<(String, Fields)> {
        self.records_starting_with(install, prefix)
            .into_iter()
            .map(|(_, name, fields)| (name, fields))
            .collect()
    }

    /// As [`fields_starting_with`](Self::fields_starting_with), with each
    /// record's own id: the mission reader indexes its quests by the id the
    /// data and the log use.
    pub fn records_starting_with(
        &self,
        install: &tor_vfs::Install,
        prefix: &str,
    ) -> Vec<(u64, String, Fields)> {
        let start = self
            .sorted_names
            .partition_point(|(k, _)| cmp_ascii_ci(k, prefix) == std::cmp::Ordering::Less);
        let mut out = Vec::new();
        for item in install.new_items().iter().flat_map(|items| items.iter()) {
            if starts_with_ascii_ci(&item.record, prefix)
                && let Ok((name, fields)) = crate::new_items::record(self, install, item, item.id)
            {
                out.push((item.id, name, fields));
            }
        }
        let mut by_bucket: U64Map<Vec<BucketRecord>> = U64Map::default();
        for (name, target) in &self.sorted_names[start..] {
            if !starts_with_ascii_ci(name, prefix) {
                break;
            }
            match *target {
                NameTarget::Prototype(hash) => {
                    let Some(Ok(bytes)) = install.read_hash(hash) else {
                        continue;
                    };
                    let Ok(node) = prototype::read(&bytes) else {
                        continue;
                    };
                    let (id, name) = (node.id, node.name.to_string());
                    let fields = if install.has_node_overrides()
                        && let Some(res) = install.read_node_override(&name)
                    {
                        let Ok(ov_bytes) = res else {
                            continue;
                        };
                        let Ok(fields) = fmt_swtor::gom::decode_node_override(&ov_bytes) else {
                            continue;
                        };
                        fields
                    } else {
                        let Ok(fields) = node.decode() else {
                            continue;
                        };
                        fields
                    };
                    out.push((id, name, fields));
                }
                NameTarget::Bucket(record) => {
                    by_bucket.entry(record.bucket).or_default().push(record);
                }
            }
        }
        let mut buckets: Vec<u64> = by_bucket.keys().copied().collect();
        buckets.sort_unstable();
        for bucket in buckets {
            let records = &by_bucket[&bucket];
            let Ok(bytes) = records[0].bucket_bytes(install, &self.bucket_cache) else {
                continue;
            };
            for record in records {
                let Ok(name) = record.name_in(&bytes) else {
                    continue;
                };
                let Ok(fields) = bucket_record_fields(install, *record, &name, &bytes) else {
                    continue;
                };
                out.push((record.id, name, fields));
            }
        }
        out.sort_by(|a, b| a.1.cmp(&b.1));
        out
    }

    /// The records whose name starts with `prefix`, sorted and without
    /// duplicates: a whole kind of record, such as the companion roster
    /// (`npc.companion.`), from the catalog's one walk of the install.
    pub fn names_starting_with(&self, prefix: &str) -> Vec<String> {
        let start = self
            .sorted_names
            .partition_point(|(k, _)| cmp_ascii_ci(k, prefix) == std::cmp::Ordering::Less);
        let mut out = Vec::new();
        for (orig, _) in &self.sorted_names[start..] {
            if !starts_with_ascii_ci(orig, prefix) {
                break;
            }
            out.push(orig.to_string());
        }
        out.sort();
        out.dedup();
        out
    }

    /// The records whose last name part is `wanted`, sorted and without
    /// duplicates: for a short name on the command line, where the full
    /// FQN is what the install keys on.
    pub fn names_ending_with(&self, wanted: &str) -> Vec<String> {
        let wanted = wanted.trim();
        if wanted.is_empty() {
            return vec![];
        }
        let mut out: Vec<String> = self
            .sorted_names
            .iter()
            .filter(|(name, _)| {
                name.eq_ignore_ascii_case(wanted)
                    || (name.len() > wanted.len()
                        && name.as_bytes()[name.len() - wanted.len() - 1] == b'.'
                        && name
                            .get(name.len() - wanted.len()..)
                            .is_some_and(|tail| tail.eq_ignore_ascii_case(wanted)))
            })
            .map(|(orig, _)| orig.to_string())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// A conversation by name (`cnv....`) or by 16-hex-digit id.
    pub fn find_conversation(
        &self,
        install: &tor_vfs::Install,
        spec: &str,
    ) -> Result<(String, Conversation), String> {
        let source = InstallSource {
            catalog: self,
            install,
        };
        find_conversation_from(&source, spec)
    }

    /// A stage object (`stg.…`) by its name, or by the part of one, with its
    /// marks read. The catalog already holds every stage's name from its one
    /// walk of the install, so this reads that record alone.
    pub fn stage(&self, install: &tor_vfs::Install, want: &str) -> Option<(String, stg::Stage)> {
        let name = if self.by_name.contains_key(want) || self.bucket_names.contains_key(want) {
            want
        } else {
            // Only the stages are searched (the names sorted, from `stg.`):
            // walking every name of the install took ~0.2 s a stage when a
            // conversation opened.
            let start = self.sorted_names.partition_point(|(name, _)| {
                cmp_ascii_ci(name, "stg.") == std::cmp::Ordering::Less
            });
            self.sorted_names[start..]
                .iter()
                .take_while(|(name, _)| starts_with_ascii_ci(name, "stg."))
                .map(|(name, _)| name.as_ref())
                .filter(|name| name.starts_with("stg.") && name.contains(want))
                .min()?
        };

        let stage = stg::read(&self.fields_by_name(install, name).ok()?);
        (!stage.is_empty()).then(|| (name.to_string(), stage))
    }

    /// Read many records by id and give each to `read` with its name and
    /// fields, one bucket at a time (looked up one by one, thousands of
    /// records cycle the bounded bucket cache). Ids the catalog did not index
    /// are skipped.
    pub fn read_objects<T>(
        &self,
        install: &tor_vfs::Install,
        wanted: &[u64],
        mut read: impl FnMut(&str, &Fields) -> T,
    ) -> HashMap<u64, T> {
        let mut by_bucket: U64Map<Vec<(u64, BucketRecord)>> = U64Map::default();
        let mut out = HashMap::with_capacity(wanted.len());
        for id in wanted {
            if install.new_item_by_id(*id).is_some() {
                if let Ok((name, fields)) = self.fields_and_name_by_id(install, *id) {
                    out.insert(*id, read(&name, &fields));
                }
            } else if let Some(record) = self.objects_by_id.get(id) {
                by_bucket
                    .entry(record.bucket)
                    .or_default()
                    .push((*id, *record));
            }
        }
        for records in by_bucket.into_values() {
            let Some((_, first)) = records.first() else {
                continue;
            };
            let Ok(bytes) = first.bucket_bytes(install, &self.bucket_cache) else {
                continue;
            };
            for (id, record) in records {
                if let Ok(name) = record.name_in(&bytes)
                    && let Ok(fields) = bucket_record_fields(install, record, &name, &bytes)
                {
                    out.insert(id, read(&name, &fields));
                }
            }
        }
        out
    }

    /// The objects among `wanted` a conversation names: their names, the
    /// string references their on-screen names come from, and the quests among
    /// them. Every one was indexed by the catalog's own walk, so this reads the
    /// records themselves and nothing else.
    pub fn objects(&self, install: &tor_vfs::Install, wanted: &[u64]) -> Objects {
        let mut out = Objects::default();
        let mut records: Vec<(u64, BucketRecord)> = Vec::with_capacity(wanted.len());
        for id in wanted {
            if let Some(item) = install.new_item_by_id(*id) {
                out.names.insert(*id, item.record.clone());
            } else if let Some(record) = self.objects_by_id.get(id) {
                records.push((*id, *record));
            }
        }
        // Bucket by bucket, so that none of them is unpacked twice.
        records.sort_unstable_by_key(|(_, record)| record.bucket);
        for (id, record) in records {
            let Ok((record, bytes)) = self.one_record(install, record) else {
                continue;
            };
            let Ok(name) = record.name_in(&bytes) else {
                continue;
            };
            if name.starts_with("qst.") {
                let Ok(fields) = bucket_record_fields(install, record, &name, &bytes) else {
                    continue;
                };
                if let Some(quest) = fmt_swtor::qst::read(&fields) {
                    out.quests.insert(id, quest);
                }
                if let Some(display) = fmt_swtor::cnv::string_ref(&fields.fields) {
                    out.display.insert(id, display);
                }
            } else {
                let fields = if install.has_node_overrides()
                    && let Some(res) = install.read_node_override(&name)
                {
                    let Ok(ov_bytes) = res else {
                        continue;
                    };
                    let Ok(fields) = fmt_swtor::gom::find_fields_node_override(
                        &ov_bytes,
                        &[fmt_swtor::cnv::LINE],
                    ) else {
                        continue;
                    };
                    fields
                } else {
                    let Ok(fields) = record.find_fields_in(&bytes, &[fmt_swtor::cnv::LINE]) else {
                        continue;
                    };
                    fields
                };
                if let Some(display) = fmt_swtor::cnv::string_ref(&fields) {
                    out.display.insert(id, display);
                }
            }
            out.names.insert(id, name);
        }
        out
    }

    /// The conversation spec a spawner's data links to. Spawner rows name an
    /// NPC or placeable record directly; encounter paths first select a row
    /// from the encounter's slot map. No name matching is involved.
    pub fn conversation_spec_for_spawner(
        &self,
        install: &tor_vfs::Install,
        spawner: &Spawner,
    ) -> Result<String, String> {
        let source = InstallSource {
            catalog: self,
            install,
        };
        conversation_spec_for_spawner_from(&source, spawner)
    }

    /// The on-screen name of the NPC a creature spawner places, as a string
    /// reference (table, id): what its nameplate shows. A placeable spawner
    /// has none.
    pub fn screen_name_ref_for_spawner(
        &self,
        install: &tor_vfs::Install,
        spawner: &Spawner,
    ) -> Option<(String, u64)> {
        if spawner.kind != SpawnerKind::Creature {
            return None;
        }
        let source = InstallSource {
            catalog: self,
            install,
        };
        let spawner_fields = spawner_rows_fields_from(&source, spawner).ok()?;
        let rows = entity_rows(&source, &spawner_fields, spawner)?;
        rows.into_iter().find_map(|row| {
            let record_name = object_field(row, SPAWNED_FQN)
                .and_then(as_text)
                .filter(|name| name.starts_with("npc."))?;
            let record = match object_field(row, SPAWNED_ID).and_then(as_id) {
                Some(id) if id != 0 => source
                    .find_fields_by_id(id, &[fmt_swtor::cnv::LINE])
                    .or_else(|_| source.find_fields_by_name(record_name, &[fmt_swtor::cnv::LINE])),
                _ => source.find_fields_by_name(record_name, &[fmt_swtor::cnv::LINE]),
            }
            .ok()?;
            fmt_swtor::cnv::string_ref(&record)
        })
    }

    /// The conversation a spawner links to, decoded.
    pub fn conversation_for_spawner(
        &self,
        install: &tor_vfs::Install,
        spawner: &Spawner,
    ) -> Result<(String, Conversation), String> {
        let source = InstallSource {
            catalog: self,
            install,
        };
        conversation_for_spawner_from(&source, spawner)
    }
}

fn find_conversation_from(
    source: &dyn PrototypeSource,
    spec: &str,
) -> Result<(String, Conversation), String> {
    let decode = |fields: Fields, name: &str| {
        fmt_swtor::cnv::read(&fields)
            .map(|c| (name.to_string(), c))
            .ok_or_else(|| "not a conversation".to_string())
    };
    if spec.len() == 16
        && let Ok(id) = u64::from_str_radix(spec, 16)
    {
        let (name, fields) = source.fields_and_name_by_id(id)?;
        return decode(fields, &name);
    }
    let fields = source.fields_by_name(spec)?;
    decode(fields, spec)
}

pub fn fields_by_spawner_name(source: &dyn PrototypeSource, name: &str) -> Result<Fields, String> {
    source.fields_by_name(name).or_else(|error| {
        let leaf = name.rsplit(['.', ':']).next().unwrap_or(name);
        if leaf == name {
            Err(error)
        } else {
            source.fields_by_name(leaf)
        }
    })
}

fn find_fields_by_spawner_name(
    source: &dyn PrototypeSource,
    name: &str,
    wanted: &[u64],
) -> Result<Vec<Field>, String> {
    source.find_fields_by_name(name, wanted).or_else(|error| {
        let leaf = name.rsplit(['.', ':']).next().unwrap_or(name);
        if leaf == name {
            Err(error)
        } else {
            source.find_fields_by_name(leaf, wanted)
        }
    })
}

fn spawner_rows_fields_from(
    source: &dyn PrototypeSource,
    spawner: &Spawner,
) -> Result<Vec<Field>, String> {
    let [weights, default_set, sets] = CHANCE_FIELDS;
    let wanted = [SPAWNER_ROWS, weights, default_set, sets];
    let Some(encounter) = &spawner.encounter else {
        return find_fields_by_spawner_name(source, &spawner.fqn, &wanted);
    };
    let mut wanted_here = wanted.to_vec();
    wanted_here.push(ENCOUNTER_SPAWNERS);
    let encounter_fields = find_fields_by_spawner_name(source, &encounter.fqn, &wanted_here)?;
    let Some(map) = field_in(&encounter_fields, ENCOUNTER_SPAWNERS) else {
        if field_in(&encounter_fields, SPAWNER_ROWS).is_some() {
            return Ok(encounter_fields);
        }
        return Err(format!("encounter {} has no spawner map", encounter.fqn));
    };
    let Some(fqn) = map_value(map, &encounter.slot).and_then(as_text) else {
        if field_in(&encounter_fields, SPAWNER_ROWS).is_some() {
            return Ok(encounter_fields);
        }
        return Err(format!(
            "encounter {} has no spawner for slot {}",
            encounter.fqn, encounter.slot
        ));
    };
    if fqn.is_empty() {
        return Err(format!(
            "encounter {} has an empty spawner for slot {}",
            encounter.fqn, encounter.slot
        ));
    }
    find_fields_by_spawner_name(source, fqn, &wanted)
}

/// A spawner's entity rows, with the one its chances choose for this place
/// first. Everything that asks which NPC stands at a spawner takes the first
/// usable row, so its body, its fight and its talk stay the same NPC. The
/// others follow in case the chosen one cannot be read. The roll comes from
/// the spawner's place ([`Spawner::roll`]), so it is the same in every
/// session and for every player. A placeable keeps its rows in order.
///
/// In a flashpoint the chances choose among the rows of the story mode only
/// ([`story_mode_rows`]), and the rows of the other modes come last.
pub fn entity_rows<'a>(
    source: &dyn PrototypeSource,
    fields: &'a [Field],
    spawner: &Spawner,
) -> Option<Vec<&'a Value>> {
    let mut list = rows(field_in(fields, SPAWNER_ROWS)?);
    if spawner.kind != SpawnerKind::Creature || list.len() < 2 {
        return Some(list);
    }
    const SOLO: i64 = 1;
    let mut chances = SpawnChances::from_fields(fields);
    let Some(story) = story_mode_rows(source, &list, spawner) else {
        let chosen = chances.choose(spawner.roll(), list.len(), SOLO);
        list[..=chosen].rotate_right(1);
        return Some(list);
    };
    // The rows of the other modes lose their weight, so the roll falls on the
    // rest as their own weights share it.
    let is_story = |at: usize| story.get(at).copied().unwrap_or(false);
    drop_weights(&mut chances.weights, &[], is_story);
    for set in &mut chances.sets {
        drop_weights(&mut set.weights, &set.entities, is_story);
    }
    let chosen = Some(chances.choose(spawner.roll(), list.len(), SOLO))
        .filter(|at| is_story(*at))
        .or_else(|| story.iter().position(|story| *story))?;
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by_key(|at| (*at != chosen, !is_story(*at)));
    Some(order.into_iter().map(|at| list[at]).collect())
}

/// Sets the weights of the entities that are not to be `kept` to 0. A weight
/// belongs to the entity whose number, from 1, stands at the same place in
/// `entities`, or to the entity at its own place when there is no number.
fn drop_weights(weights: &mut [i64], entities: &[i64], kept: impl Fn(usize) -> bool) {
    for (at, weight) in weights.iter_mut().enumerate() {
        let entity = match entities.get(at) {
            Some(number) => usize::try_from(*number)
                .ok()
                .and_then(|number| number.checked_sub(1)),
            None => Some(at),
        };
        if !entity.is_some_and(&kept) {
            *weight = 0;
        }
    }
}

/// Whether a spawner belongs to a flashpoint, by the `flashpoint` part of its
/// record's name or of its encounter's. OpenHero plays every flashpoint in
/// its story mode (`swtor_combat_data::level_sync::mode_of`).
///
/// The name is used because it goes wherever the spawner goes, so no reader
/// can ask with the wrong area. In the install, every spawner placed in a
/// flashpoint whose rows have NPCs of different levels has such a name.
fn is_flashpoint_spawner(spawner: &Spawner) -> bool {
    let named = |name: &str| {
        name.split('.')
            .any(|part| part.eq_ignore_ascii_case("flashpoint"))
    };
    named(&spawner.fqn) || spawner.encounter.as_ref().is_some_and(|e| named(&e.fqn))
}

/// Which of a flashpoint spawner's rows are for its story mode. `None` when
/// the rows do not tell the modes apart, or outside flashpoints.
///
/// A flashpoint's spawner can list an NPC for each mode, and no field of a
/// row says which mode it is for. The modes differ in the NPCs' levels, so
/// the rows with the lowest level are taken for the story mode (inferred). A
/// row whose NPC cannot be read, or has no level, is not compared.
fn story_mode_rows(
    source: &dyn PrototypeSource,
    list: &[&Value],
    spawner: &Spawner,
) -> Option<Vec<bool>> {
    if !is_flashpoint_spawner(spawner) {
        return None;
    }
    let levels: Vec<Option<i64>> = list.iter().map(|row| row_level(source, row)).collect();
    let lowest = levels.iter().flatten().min().copied()?;
    let differ = levels.iter().flatten().any(|level| *level != lowest);
    differ.then(|| levels.iter().map(|level| *level == Some(lowest)).collect())
}

/// The level the NPC a spawner's row names fights at: the highest its record
/// gives, or the lowest when it gives no highest.
fn row_level(source: &dyn PrototypeSource, row: &Value) -> Option<i64> {
    use fmt_swtor::gom::known::{NPC_MAX_LEVEL, NPC_MIN_LEVEL};
    const WANTED: [u64; 2] = [NPC_MAX_LEVEL, NPC_MIN_LEVEL];
    let name = object_field(row, SPAWNED_FQN)
        .and_then(as_text)
        .filter(|name| name.starts_with("npc."))?;
    let record = match object_field(row, SPAWNED_ID).and_then(as_id) {
        Some(id) if id != 0 => source
            .find_fields_by_id(id, &WANTED)
            .or_else(|_| source.find_fields_by_name(name, &WANTED)),
        _ => source.find_fields_by_name(name, &WANTED),
    }
    .ok()?;
    WANTED
        .into_iter()
        .find_map(|id| match field_in(&record, id)? {
            Value::Int(level) | Value::Enum(level) => Some(*level).filter(|level| *level > 0),
            _ => None,
        })
}

pub fn spawner_fields_from(
    source: &dyn PrototypeSource,
    spawner: &Spawner,
) -> Result<Fields, String> {
    let Some(encounter) = &spawner.encounter else {
        return fields_by_spawner_name(source, &spawner.fqn);
    };
    let encounter_fields = fields_by_spawner_name(source, &encounter.fqn)?;
    let Some(map) = field(&encounter_fields, ENCOUNTER_SPAWNERS) else {
        // Some placeable paths name a spawner record directly rather
        // than an encounter record with a slot map.
        if field(&encounter_fields, SPAWNER_ROWS).is_some() {
            return Ok(encounter_fields);
        }
        return Err(format!("encounter {} has no spawner map", encounter.fqn));
    };
    let Some(fqn) = map_value(map, &encounter.slot).and_then(as_text) else {
        if field(&encounter_fields, SPAWNER_ROWS).is_some() {
            return Ok(encounter_fields);
        }
        return Err(format!(
            "encounter {} has no spawner for slot {}",
            encounter.fqn, encounter.slot
        ));
    };
    if fqn.is_empty() {
        return Err(format!(
            "encounter {} has an empty spawner for slot {}",
            encounter.fqn, encounter.slot
        ));
    }
    fields_by_spawner_name(source, fqn)
}

/// Whether `spawner` is there when its area opens ([`SpawnStart`]). What a
/// mission or a script says comes before this.
pub fn spawn_start_from(source: &dyn PrototypeSource, spawner: &Spawner) -> SpawnStart {
    let is_true = |value: Option<&Value>| matches!(value, Some(Value::Bool(true)));
    // A cutscene's own cast names its record directly and has no start field.
    if spawner.encounter.is_none()
        && (spawner.fqn.starts_with("npc.") || spawner.fqn.starts_with("plc."))
    {
        return SpawnStart::Starts;
    }
    let mut later = false;
    if let Some(slot) = &spawner.encounter {
        let Ok(encounter) = fields_by_spawner_name(source, &slot.fqn) else {
            return SpawnStart::Unreadable;
        };
        // Some paths name a spawner where an encounter is expected. It has no
        // slots, and its own field decides.
        if field(&encounter, ENCOUNTER_SPAWNERS).is_some() {
            if !is_true(field(&encounter, ENCOUNTER_ACTIVE)) {
                return SpawnStart::EncounterWaits;
            }
            later = is_true(
                field(&encounter, ENCOUNTER_LATER_SLOTS).and_then(|map| map_value(map, &slot.slot)),
            );
        }
    }
    match spawner_fields_from(source, spawner) {
        Err(_) => SpawnStart::Unreadable,
        Ok(_) if later => SpawnStart::LaterWave,
        Ok(fields) if is_true(field(&fields, SPN_AUTO_START)) => SpawnStart::Starts,
        Ok(_) => SpawnStart::SpawnerWaits,
    }
}

/// The script a spawner gives the NPC it spawns, by its record id. Each row of
/// the spawner names its own, so this is the one of the row that was chosen
/// for this place ([`entity_rows`]).
pub fn spawner_script_from(source: &dyn PrototypeSource, spawner: &Spawner) -> Option<u64> {
    let fields = spawner_rows_fields_from(source, spawner).ok()?;
    let rows = entity_rows(source, &fields, spawner)?;
    let row = rows.first()?;
    object_field(row, fmt_swtor::gom::known::SPN_HYDRA_SCRIPT)
        .and_then(as_id)
        .filter(|id| *id != 0)
}

/// The records a spawner's rows spawn, by name, in row order: `npc.`
/// records for a creature spawner and `plc.` records for a placeable one.
/// A spawner record itself holds no appearance or conversation; the record
/// it spawns does. A row whose record cannot be read is reported in the
/// error only when no row can be read at all.
pub fn spawned_records_from(
    source: &dyn PrototypeSource,
    spawner: &Spawner,
) -> Result<Vec<(String, Fields)>, String> {
    // A cutscene's own cast (`npc.…`, `plc.…`) is placed as a spawner that
    // names its record directly.
    if spawner.encounter.is_none()
        && (spawner.fqn.starts_with("npc.") || spawner.fqn.starts_with("plc."))
    {
        return Ok(vec![(
            spawner.fqn.clone(),
            source.fields_by_name(&spawner.fqn)?,
        )]);
    }
    let spawner_fields = spawner_rows_fields_from(source, spawner)?;
    let rows = entity_rows(source, &spawner_fields, spawner)
        .ok_or_else(|| "spawner has no spawn rows".to_string())?;
    let prefix = match spawner.kind {
        SpawnerKind::Creature => "npc.",
        SpawnerKind::Placeable => "plc.",
    };
    let (mut out, mut problems) = (vec![], vec![]);
    for row in rows {
        let Some(record_name) = object_field(row, SPAWNED_FQN)
            .and_then(as_text)
            .filter(|name| name.starts_with(prefix))
        else {
            continue;
        };
        let record_id = object_field(row, SPAWNED_ID).and_then(as_id);
        let record = match record_id {
            Some(id) if id != 0 => source
                .fields_by_id(id)
                .or_else(|_| source.fields_by_name(record_name)),
            _ => source.fields_by_name(record_name),
        };
        match record {
            Ok(record) => out.push((record_name.to_string(), record)),
            Err(problem) => problems.push(problem),
        }
    }
    if out.is_empty() {
        return Err(if problems.is_empty() {
            format!("no {prefix} record in the spawner rows")
        } else {
            problems.join("; ")
        });
    }
    Ok(out)
}

/// Whether a spawner spawns nothing at all: its record reads, and none of
/// its rows names a record of its kind. The game keeps such spawners as
/// markers. The path generator's `seed_point` spawners are one example, and
/// their record calls them dummies. Nothing stands at such a spawner, so
/// nothing should be drawn there. A spawner whose record cannot be read is
/// not counted as empty, because its rows are unknown.
pub fn spawns_nothing_from(source: &dyn PrototypeSource, spawner: &Spawner) -> bool {
    let Ok(spawner_fields) = spawner_rows_fields_from(source, spawner) else {
        return false;
    };
    let prefix = match spawner.kind {
        SpawnerKind::Creature => "npc.",
        SpawnerKind::Placeable => "plc.",
    };
    let Some(list) = field_in(&spawner_fields, SPAWNER_ROWS) else {
        return true;
    };
    !rows(list).into_iter().any(|row| {
        object_field(row, SPAWNED_FQN)
            .and_then(as_text)
            .is_some_and(|name| name.starts_with(prefix))
    })
}

/// The `npc.*` records a spawner's rows name. An `npc.*` name is its own.
pub fn npc_records_from(source: &dyn PrototypeSource, spawner: &str) -> Vec<String> {
    if spawner.starts_with("npc.") {
        return vec![spawner.to_string()];
    }
    let Ok(fields) = find_fields_by_spawner_name(source, spawner, &[SPAWNER_ROWS]) else {
        return vec![];
    };
    field_in(&fields, SPAWNER_ROWS)
        .map(rows)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| object_field(row, SPAWNED_FQN).and_then(as_text))
        .filter(|name| name.starts_with("npc."))
        .map(str::to_string)
        .collect()
}

/// The entry every one of `entries` names.
fn shared_codex(mut entries: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    let first = entries.next()??;
    entries.all(|entry| entry == Some(first)).then_some(first)
}

/// Decodes [`SpawnerVisibilityMeta`] for `spawner` from `source`.
pub fn spawner_visibility_meta_from(
    source: &dyn PrototypeSource,
    spawner: &Spawner,
) -> Result<SpawnerVisibilityMeta, String> {
    let mut meta = SpawnerVisibilityMeta::default();
    let is_direct_record = spawner.encounter.is_none()
        && (spawner.fqn.starts_with("npc.") || spawner.fqn.starts_with("plc."));
    if !is_direct_record {
        let spawner_fields = spawner_fields_from(source, spawner)?;
        meta.client_visibility_conditional_id =
            field(&spawner_fields, SPN_CLIENT_VISIBILITY_CONDITIONAL_ID)
                .and_then(as_id)
                .filter(|id| *id != 0);
        meta.auto_start = matches!(
            field(&spawner_fields, SPN_AUTO_START),
            Some(Value::Bool(true))
        );
        meta.difficulty_level_flags =
            field(&spawner_fields, SPN_DIFFICULTY_LEVEL_FLAGS).and_then(|v| match v {
                Value::Int(i) | Value::Enum(i) => u32::try_from(*i).ok(),
                _ => None,
            });
    }
    if spawner.kind == SpawnerKind::Creature
        && let Ok(records) = spawned_records_from(source, spawner)
    {
        meta.invisible_appearance = records.iter().any(|(_, npc_fields)| {
            npp_fields_from(source, npc_fields).is_some_and(|npp_fields| {
                matches!(
                    field(&npp_fields, NPP_IS_INVISIBLE_APPEARANCE),
                    Some(Value::Bool(true))
                )
            })
        });
    }
    Ok(meta)
}

fn npp_fields_from(source: &dyn PrototypeSource, npc_fields: &Fields) -> Option<Fields> {
    for f in &npc_fields.fields {
        if let Some(fields) = resolve_npp_value(source, &f.value) {
            return Some(fields);
        }
    }
    let mut nested = Vec::new();
    for f in &npc_fields.fields {
        collect_nested_npp_links(&f.value, 0, &mut nested);
    }
    for link in nested {
        if let Some(fields) = resolve_npp_value(source, link) {
            return Some(fields);
        }
    }
    None
}

fn resolve_npp_value(source: &dyn PrototypeSource, value: &Value) -> Option<Fields> {
    match value {
        Value::Str(name) if name.starts_with("npp.") => source.fields_by_name(name).ok(),
        Value::Ref(id) | Value::Ref2(id) => npp_fields_by_id(source, *id),
        Value::Int(id) | Value::Enum(id) => u64::try_from(*id)
            .ok()
            .and_then(|id| npp_fields_by_id(source, id)),
        _ => None,
    }
}

fn npp_fields_by_id(source: &dyn PrototypeSource, id: u64) -> Option<Fields> {
    if id < 0xe000_0000_0000_0000 {
        return None;
    }
    let (name, fields) = source.fields_and_name_by_id(id).ok()?;
    name.starts_with("npp.").then_some(fields)
}

fn collect_nested_npp_links<'a>(value: &'a Value, depth: usize, out: &mut Vec<&'a Value>) {
    if depth > 4 {
        return;
    }
    let mut visit = |inner: &'a Value| {
        match inner {
            Value::Str(name) if name.starts_with("npp.") => out.push(inner),
            Value::Ref(_) | Value::Ref2(_) => out.push(inner),
            _ => {}
        }
        collect_nested_npp_links(inner, depth + 1, out);
    };
    match value {
        Value::List(items) => items.iter().for_each(&mut visit),
        Value::Object(fields) => fields.iter().for_each(|f| visit(&f.value)),
        Value::Map(entries) => entries.iter().for_each(|(_, v)| visit(v)),
        _ => {}
    }
}

pub fn conversation_spec_for_spawner_from(
    source: &dyn PrototypeSource,
    spawner: &Spawner,
) -> Result<String, String> {
    let spawner_fields = spawner_rows_fields_from(source, spawner)?;
    let rows = entity_rows(source, &spawner_fields, spawner)
        .ok_or_else(|| "spawner has no spawn rows".to_string())?;
    let prefix = match spawner.kind {
        SpawnerKind::Creature => "npc.",
        SpawnerKind::Placeable => "plc.",
    };
    let wanted: &[u64] = match spawner.kind {
        SpawnerKind::Creature => &[NPC_CONVERSATION, CONVERSATION_NAME],
        SpawnerKind::Placeable => &[PLACEABLE_CONVERSATION, PLACEABLE_PROGRAM],
    };
    let mut problems = vec![];
    let mut dynamic = None;
    for row in rows {
        let Some(record_name) = object_field(row, SPAWNED_FQN)
            .and_then(as_text)
            .filter(|name| name.starts_with(prefix))
        else {
            continue;
        };
        let record_id = object_field(row, SPAWNED_ID).and_then(as_id);
        let record = match record_id {
            Some(id) if id != 0 => source
                .find_fields_by_id(id, wanted)
                .or_else(|_| source.find_fields_by_name(record_name, wanted)),
            _ => source.find_fields_by_name(record_name, wanted),
        };
        match record {
            Ok(record) => {
                let spec = match spawner.kind {
                    SpawnerKind::Creature => conversation_specs_in(&record).into_iter().next(),
                    SpawnerKind::Placeable => {
                        match placeable_conversation_from_fields(source, &record) {
                            PlaceableConversation::Single(spec) => Some(spec),
                            PlaceableConversation::Dynamic { candidates } => {
                                dynamic.get_or_insert(candidates);
                                None
                            }
                            PlaceableConversation::None => None,
                        }
                    }
                };
                if let Some(spec) = spec {
                    return Ok(spec);
                }
            }
            Err(problem) => problems.push(problem),
        }
    }
    Err(if !problems.is_empty() {
        problems.join("; ")
    } else if let Some(candidates) = dynamic {
        let noun = if candidates.len() == 1 {
            "choice"
        } else {
            "choices"
        };
        format!(
            "dynamic conversation: {} conditional Play Conversation {noun} ({}); \
             game-state selection required",
            candidates.len(),
            candidates.join(", ")
        )
    } else {
        format!("no {prefix} conversation link in the spawner rows")
    })
}

/// A single placeable link, the distinct conditional conversations that
/// need game state to choose one, or no conversation-bearing program at all.
enum PlaceableConversation {
    Single(String),
    Dynamic { candidates: Vec<String> },
    None,
}

fn placeable_conversation_from_fields(
    source: &dyn PrototypeSource,
    record: &[Field],
) -> PlaceableConversation {
    if let Some(spec) = field_in(record, PLACEABLE_CONVERSATION)
        .and_then(spec_from_value)
        .filter(|spec| !spec.is_empty())
    {
        return PlaceableConversation::Single(spec);
    }
    let Some(program) = field_in(record, PLACEABLE_PROGRAM)
        .and_then(as_id)
        .filter(|id| *id != 0)
    else {
        return PlaceableConversation::None;
    };
    let Ok(program) = source.find_fields_by_id(program, &[HYD_EVENTS]) else {
        return PlaceableConversation::None;
    };
    let Some(events) = field_in(&program, HYD_EVENTS) else {
        return PlaceableConversation::None;
    };
    let Some(on_use) = map_value(events, "On Use") else {
        return PlaceableConversation::None;
    };
    let mut all_actions = vec![];
    actions_below(on_use, &mut all_actions);
    let all_specs = action_specs(all_actions);
    if all_specs.is_empty() {
        return PlaceableConversation::None;
    }
    let mut unguarded = vec![];
    unguarded_actions(on_use, &mut unguarded);
    let unguarded_specs = action_specs(unguarded);
    match unguarded_specs.as_slice() {
        [spec] => PlaceableConversation::Single(spec.clone()),
        _ => PlaceableConversation::Dynamic {
            candidates: all_specs,
        },
    }
}

fn action_specs<'a>(actions: impl IntoIterator<Item = &'a Value>) -> Vec<String> {
    let mut specs: Vec<String> = actions
        .into_iter()
        .filter(|action| {
            object_field(action, HYD_ACTION).and_then(as_text) == Some("Play Conversation")
        })
        .filter_map(|action| object_field(action, HYD_ARGUMENT).and_then(as_text))
        .filter(|spec| !spec.is_empty())
        .map(str::to_string)
        .collect();
    specs.sort();
    specs.dedup();
    specs
}

pub fn conversation_for_spawner_from(
    source: &dyn PrototypeSource,
    spawner: &Spawner,
) -> Result<(String, Conversation), String> {
    let spec = conversation_spec_for_spawner_from(source, spawner)?;
    find_conversation_from(source, &spec)
}

/// A conversation by name (`cnv....`) or by 16-hex-digit id.
pub fn find_conversation(
    install: &tor_vfs::Install,
    spec: &str,
) -> Result<(String, Conversation), String> {
    PrototypeCatalog::new(install).find_conversation(install, spec)
}

pub fn field(fields: &Fields, id: u64) -> Option<&Value> {
    field_in(&fields.fields, id)
}

fn field_in(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

pub fn object_field(value: &Value, id: u64) -> Option<&Value> {
    match value {
        Value::Object(fields) => fields.iter().find(|f| f.id == id).map(|f| &f.value),
        Value::Map(entries) => entries
            .iter()
            .find_map(|(key, value)| (as_id(key) == Some(id)).then_some(value)),
        _ => None,
    }
}

fn map_value<'a>(value: &'a Value, wanted: &str) -> Option<&'a Value> {
    match value {
        Value::Map(entries) => entries.iter().find_map(|(key, value)| {
            as_text(key)
                .is_some_and(|text| text.eq_ignore_ascii_case(wanted))
                .then_some(value)
        }),
        Value::Object(fields) => {
            let id = wanted.parse::<u64>().ok()?;
            fields.iter().find(|f| f.id == id).map(|f| &f.value)
        }
        _ => None,
    }
}

pub fn as_id(value: &Value) -> Option<u64> {
    match value {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        Value::Int(id) | Value::Enum(id) => u64::try_from(*id).ok(),
        _ => None,
    }
}

pub fn as_text(value: &Value) -> Option<&str> {
    match value {
        Value::Str(text) => Some(text),
        _ => None,
    }
}

pub fn spec_from_value(value: &Value) -> Option<String> {
    if let Some(id) = as_id(value).filter(|id| *id != 0) {
        return Some(format!("{id:016x}"));
    }
    as_text(value)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

pub fn rows(value: &Value) -> Vec<&Value> {
    match value {
        Value::List(items) => items.iter().collect(),
        Value::Map(entries) => entries.iter().map(|(_, value)| value).collect(),
        Value::Object(fields) => fields.iter().map(|field| &field.value).collect(),
        _ => vec![],
    }
}

pub fn conversation_specs(fields: &Fields) -> Vec<String> {
    conversation_specs_in(&fields.fields)
}

fn conversation_specs_in(fields: &[Field]) -> Vec<String> {
    let mut specs = vec![];
    if let Some(spec) = field_in(fields, NPC_CONVERSATION).and_then(spec_from_value) {
        specs.push(spec);
    }
    if let Some(name) = field_in(fields, CONVERSATION_NAME)
        .and_then(as_text)
        .filter(|name| !name.is_empty())
    {
        specs.push(name.to_string());
    }
    specs
}

pub fn unguarded_actions<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
    let Some(groups) = object_field(value, HYD_EVENT_GROUPS) else {
        actions_below(value, out);
        return;
    };
    for group in rows(groups) {
        let guarded = object_field(group, HYD_GROUP_CONDITION).is_some_and(|condition| {
            HYD_GUARDS
                .iter()
                .any(|id| object_field(condition, *id).is_some_and(|v| !rows(v).is_empty()))
        });
        if guarded {
            continue;
        }
        if let Some(actions) = object_field(group, HYD_GROUP_ACTIONS) {
            actions_below(actions, out);
        }
    }
}

fn actions_below<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
    if object_field(value, HYD_ACTION).is_some() {
        out.push(value);
        return;
    }
    match value {
        Value::List(items) => {
            for item in items {
                actions_below(item, out);
            }
        }
        Value::Object(fields) => {
            for field in fields {
                actions_below(&field.value, out);
            }
        }
        Value::Map(entries) => {
            for (_, value) in entries {
                actions_below(value, out);
            }
        }
        _ => {}
    }
}

/// What a conversation's objects resolve to: its speakers' names and the
/// quests its nodes check, from [`PrototypeCatalog::objects`].
#[derive(Debug, Default)]
pub struct Objects {
    pub quests: HashMap<u64, Quest>,
    /// Internal names (`npc.companion...`).
    pub names: HashMap<u64, String>,
    /// On-screen names, as string references (table, id).
    pub display: HashMap<u64, (String, u64)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spawners::EncounterSlot;
    use fmt_swtor::math::Quat;

    struct MockSource {
        by_name: HashMap<String, Fields>,
        by_id: HashMap<u64, (String, Fields)>,
    }

    impl PrototypeSource for MockSource {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.by_name
                .get(name)
                .cloned()
                .ok_or_else(|| format!("missing {name}"))
        }

        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            self.by_id
                .get(&id)
                .cloned()
                .ok_or_else(|| format!("missing {id:#x}"))
        }
    }

    fn mk_fields(pairs: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: pairs
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        }
    }

    fn mk_spawner(fqn: &str, kind: SpawnerKind, encounter: Option<EncounterSlot>) -> Spawner {
        Spawner {
            name: fqn.to_string(),
            path: fqn.to_string(),
            fqn: fqn.to_string(),
            kind,
            encounter,
            encounter_instance: None,
            idle: None,
            position: [0.0; 3],
            rotation: Quat::IDENTITY,
        }
    }

    #[test]
    fn every_reader_gets_the_entity_the_chances_choose() {
        use fmt_swtor::gom::spawner::SPN_CHANCE_WEIGHTS;
        let row = |name: &str| {
            Value::Object(vec![Field {
                id: SPAWNED_FQN,
                kind: 0,
                value: Value::Str(name.into()),
            }])
        };
        let mut source = MockSource {
            by_name: HashMap::new(),
            by_id: HashMap::new(),
        };
        for name in ["npc.a", "npc.b"] {
            source.by_name.insert(name.into(), mk_fields(vec![]));
        }
        let rows = (SPAWNER_ROWS, Value::List(vec![row("npc.a"), row("npc.b")]));
        let first = |source: &MockSource, spawner: &Spawner| {
            spawned_records_from(source, spawner).unwrap()[0].0.clone()
        };
        let mut spawner = mk_spawner("spn.test.pair", SpawnerKind::Creature, None);

        // Without weights the first row stands there, as before.
        source
            .by_name
            .insert("spn.test.pair".into(), mk_fields(vec![rows.clone()]));
        assert_eq!(first(&source, &spawner), "npc.a");

        let weights = |a, b| Value::List(vec![Value::Int(a), Value::Int(b)]);
        source.by_name.insert(
            "spn.test.pair".into(),
            mk_fields(vec![rows.clone(), (SPN_CHANCE_WEIGHTS, weights(0, 1))]),
        );
        let records = spawned_records_from(&source, &spawner).unwrap();
        let names: Vec<&str> = records.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["npc.b", "npc.a"]);

        // Even weights give both across an area, and the same one each time.
        source.by_name.insert(
            "spn.test.pair".into(),
            mk_fields(vec![rows, (SPN_CHANCE_WEIGHTS, weights(1, 1))]),
        );
        let mut seen = std::collections::BTreeSet::new();
        for x in 0..40 {
            spawner.position = [x as f32, 0.0, 0.0];
            let name = first(&source, &spawner);
            assert_eq!(first(&source, &spawner), name);
            seen.insert(name);
        }
        assert_eq!(seen.len(), 2);
    }

    /// A spawner `fqn` whose rows name NPCs of `levels`, with a weight each.
    /// An NPC without a level has no record.
    fn levels_source(fqn: &str, levels: &[(&str, Option<i64>, i64)]) -> MockSource {
        use fmt_swtor::gom::known::NPC_MAX_LEVEL;
        use fmt_swtor::gom::spawner::SPN_CHANCE_WEIGHTS;
        let mut source = MockSource {
            by_name: HashMap::new(),
            by_id: HashMap::new(),
        };
        let (mut rows, mut weights) = (vec![], vec![]);
        for (name, level, weight) in levels {
            rows.push(Value::Object(vec![Field {
                id: SPAWNED_FQN,
                kind: 0,
                value: Value::Str((*name).into()),
            }]));
            weights.push(Value::Int(*weight));
            if let Some(level) = level {
                let record = mk_fields(vec![(NPC_MAX_LEVEL, Value::Int(*level))]);
                source.by_name.insert((*name).into(), record);
            }
        }
        source.by_name.insert(
            fqn.into(),
            mk_fields(vec![
                (SPAWNER_ROWS, Value::List(rows)),
                (SPN_CHANCE_WEIGHTS, Value::List(weights)),
            ]),
        );
        source
    }

    /// The NPCs that stand first at 40 places of the spawner.
    fn stand_there(source: &MockSource, spawner: &Spawner) -> Vec<String> {
        let mut spawner = spawner.clone();
        (0..40)
            .map(|x| {
                spawner.position = [x as f32, 0.0, 0.0];
                spawned_records_from(source, &spawner).unwrap()[0].0.clone()
            })
            .collect()
    }

    const IN_FLASHPOINT: &str = "spn.location.flashpoint.test.guard";
    const ON_PLANET: &str = "spn.location.test.guard";

    #[test]
    fn a_flashpoint_posts_its_story_mode_enemies() {
        let high = ("npc.high", Some(50), 99);
        let low = ("npc.low", Some(10), 1);
        for rows in [[high, low], [low, high]] {
            let source = levels_source(IN_FLASHPOINT, &rows);
            let spawner = mk_spawner(IN_FLASHPOINT, SpawnerKind::Creature, None);
            assert!(
                stand_there(&source, &spawner)
                    .iter()
                    .all(|n| n == "npc.low")
            );
            // The other mode's row still follows.
            let records = spawned_records_from(&source, &spawner).unwrap();
            assert_eq!(records.len(), 2);

            // Elsewhere the chances choose, and nearly always the first.
            let source = levels_source(ON_PLANET, &rows);
            let spawner = mk_spawner(ON_PLANET, SpawnerKind::Creature, None);
            let high = stand_there(&source, &spawner);
            assert!(high.iter().filter(|n| *n == "npc.high").count() > 30);
        }
    }

    #[test]
    fn an_encounter_of_a_flashpoint_posts_its_story_mode_enemies() {
        const ENCOUNTER: &str = "enc.location.flashpoint.test.group";
        let rows = [("npc.high", Some(50), 99), ("npc.low", Some(10), 1)];
        // The slot's own record need not name the flashpoint.
        let mut source = levels_source(ON_PLANET, &rows);
        let slots = Value::Map(vec![(Value::Str("A".into()), Value::Str(ON_PLANET.into()))]);
        source.by_name.insert(
            ENCOUNTER.into(),
            mk_fields(vec![(ENCOUNTER_SPAWNERS, slots)]),
        );
        let slot = EncounterSlot {
            fqn: ENCOUNTER.into(),
            slot: "A".into(),
        };
        let spawner = mk_spawner(ENCOUNTER, SpawnerKind::Creature, Some(slot));
        assert!(
            stand_there(&source, &spawner)
                .iter()
                .all(|n| n == "npc.low")
        );
    }

    #[test]
    fn story_mode_enemies_of_one_level_share_the_roll() {
        let spawner = mk_spawner(IN_FLASHPOINT, SpawnerKind::Creature, None);
        // Equal levels: the same roll as anywhere else.
        let even = [("npc.a", Some(10), 1), ("npc.b", Some(10), 1)];
        let here = stand_there(&levels_source(IN_FLASHPOINT, &even), &spawner);
        let chances = SpawnChances {
            weights: vec![1, 1],
            ..Default::default()
        };
        for (x, name) in here.iter().enumerate() {
            let mut placed = spawner.clone();
            placed.position = [x as f32, 0.0, 0.0];
            let chosen = chances.choose(placed.roll(), 2, 1);
            assert_eq!(name, even[chosen].0);
        }
        assert!(here.contains(&"npc.a".to_string()) && here.contains(&"npc.b".to_string()));

        // Two of the lowest level: the chances choose between those.
        let three = [
            ("npc.a", Some(10), 1),
            ("npc.high", Some(50), 98),
            ("npc.b", Some(10), 1),
        ];
        let here = stand_there(&levels_source(IN_FLASHPOINT, &three), &spawner);
        assert!(here.contains(&"npc.a".to_string()) && here.contains(&"npc.b".to_string()));
        assert!(!here.contains(&"npc.high".to_string()));
    }

    #[test]
    fn a_flashpoint_row_without_a_level_is_not_compared() {
        let spawner = mk_spawner(IN_FLASHPOINT, SpawnerKind::Creature, None);
        let all = |rows: &[(&str, Option<i64>, i64)], name: &str| {
            let there = stand_there(&levels_source(IN_FLASHPOINT, rows), &spawner);
            there.iter().all(|n| n == name)
        };
        let missing = ("npc.missing", None, 98);
        let (high, low) = (("npc.high", Some(50), 1), ("npc.low", Some(10), 1));
        assert!(all(&[missing, high, low], "npc.low"));
        // One readable row is all there is, whatever its level.
        assert!(all(&[missing, high], "npc.high"));
        assert!(all(&[high], "npc.high"));
        // Rows of no weight: the first of the lowest level.
        let zero = [("npc.high", Some(50), 5), ("npc.low", Some(10), 0)];
        assert!(all(&zero, "npc.low"));
    }

    #[test]
    fn spawner_visibility_meta_decodes_spawner_and_npp_fields() {
        let npp_id = 0xe000_0000_0000_0042;
        let cnd_id = 0xe000_0000_0000_0099;
        let mut by_name = HashMap::new();
        let mut by_id = HashMap::new();

        by_name.insert(
            "spn.test.guard".to_string(),
            mk_fields(vec![
                (SPN_CLIENT_VISIBILITY_CONDITIONAL_ID, Value::Ref(cnd_id)),
                (SPN_AUTO_START, Value::Bool(true)),
                (SPN_DIFFICULTY_LEVEL_FLAGS, Value::Int(0b00101)),
                (
                    SPAWNER_ROWS,
                    Value::List(vec![Value::Object(vec![Field {
                        id: SPAWNED_FQN,
                        kind: 0,
                        value: Value::Str("npc.test.guard".to_string()),
                    }])]),
                ),
            ]),
        );
        by_name.insert(
            "npc.test.guard".to_string(),
            mk_fields(vec![(
                0x4000_0000_0000_0001,
                Value::List(vec![Value::Object(vec![Field {
                    id: 0x4000_0000_0000_0002,
                    kind: 0,
                    value: Value::Ref(npp_id),
                }])]),
            )]),
        );
        by_id.insert(
            npp_id,
            (
                "npp.test.invisible_emitter".to_string(),
                mk_fields(vec![(NPP_IS_INVISIBLE_APPEARANCE, Value::Bool(true))]),
            ),
        );

        let source = MockSource { by_name, by_id };
        let spawner = mk_spawner("spn.test.guard", SpawnerKind::Creature, None);
        let meta = spawner_visibility_meta_from(&source, &spawner).unwrap();
        assert_eq!(meta.client_visibility_conditional_id, Some(cnd_id));
        assert!(meta.auto_start);
        assert_eq!(meta.difficulty_level_flags, Some(5));
        assert!(meta.invisible_appearance);
    }

    #[test]
    fn spawner_visibility_meta_resolves_encounter_slots_and_defaults() {
        let mut by_name = HashMap::new();
        by_name.insert(
            "enc.test.patrol".to_string(),
            mk_fields(vec![(
                ENCOUNTER_SPAWNERS,
                Value::Map(vec![(
                    Value::Str("SLOT_A".to_string()),
                    Value::Str("spn.test.door".to_string()),
                )]),
            )]),
        );
        by_name.insert(
            "spn.test.door".to_string(),
            mk_fields(vec![
                (SPN_AUTO_START, Value::Bool(false)),
                (
                    SPAWNER_ROWS,
                    Value::List(vec![Value::Object(vec![Field {
                        id: SPAWNED_FQN,
                        kind: 0,
                        value: Value::Str("plc.test.door".to_string()),
                    }])]),
                ),
            ]),
        );

        let source = MockSource {
            by_name,
            by_id: HashMap::new(),
        };
        let spawner = mk_spawner(
            "enc.test.patrol",
            SpawnerKind::Placeable,
            Some(EncounterSlot {
                fqn: "enc.test.patrol".to_string(),
                slot: "SLOT_A".to_string(),
            }),
        );
        let meta = spawner_visibility_meta_from(&source, &spawner).unwrap();
        assert_eq!(meta, SpawnerVisibilityMeta::default());
    }

    #[test]
    fn a_group_starts_only_when_its_encounter_and_its_spawner_do() {
        const ACTIVE: &str = "enc.test.active";
        const WAITING: &str = "enc.test.waiting";
        let slots = || {
            let slot =
                |name: &str, spawner: &str| (Value::Str(name.into()), Value::Str(spawner.into()));
            Value::Map(vec![
                slot("A", "spn.test.starts"),
                slot("B", "spn.test.waits"),
                slot("C", "spn.test.starts"),
                slot("D", "spn.test.missing"),
            ])
        };
        let later = Value::Map(vec![
            (Value::Str("A".into()), Value::Bool(false)),
            (Value::Str("C".into()), Value::Bool(true)),
        ]);
        let by_name = HashMap::from([
            (
                ACTIVE.to_string(),
                mk_fields(vec![
                    (ENCOUNTER_SPAWNERS, slots()),
                    (ENCOUNTER_ACTIVE, Value::Bool(true)),
                    (ENCOUNTER_LATER_SLOTS, later),
                ]),
            ),
            (
                WAITING.to_string(),
                mk_fields(vec![(ENCOUNTER_SPAWNERS, slots())]),
            ),
            (
                "spn.test.starts".to_string(),
                mk_fields(vec![(SPN_AUTO_START, Value::Bool(true))]),
            ),
            (
                "spn.test.waits".to_string(),
                mk_fields(vec![(SPN_DIFFICULTY_LEVEL_FLAGS, Value::Int(1))]),
            ),
        ]);
        let source = MockSource {
            by_name,
            by_id: HashMap::new(),
        };
        let start = |fqn: &str, slot: Option<&str>| {
            let slot = slot.map(|slot| EncounterSlot {
                fqn: fqn.into(),
                slot: slot.into(),
            });
            spawn_start_from(&source, &mk_spawner(fqn, SpawnerKind::Creature, slot))
        };
        assert_eq!(start(ACTIVE, Some("A")), SpawnStart::Starts);
        assert_eq!(start(ACTIVE, Some("B")), SpawnStart::SpawnerWaits);
        assert_eq!(start(ACTIVE, Some("C")), SpawnStart::LaterWave);
        assert_eq!(start(ACTIVE, Some("D")), SpawnStart::Unreadable);
        // Its spawner starts by itself, but its encounter does not.
        assert_eq!(start(WAITING, Some("A")), SpawnStart::EncounterWaits);
        assert_eq!(start("enc.test.missing", Some("A")), SpawnStart::Unreadable);
        assert_eq!(start("spn.test.starts", None), SpawnStart::Starts);
        assert_eq!(start("spn.test.waits", None), SpawnStart::SpawnerWaits);
        assert_eq!(start("spn.test.missing", None), SpawnStart::Unreadable);
        assert_eq!(start("npc.test.cast", None), SpawnStart::Starts);
    }

    fn build_test_pbuk(id: u64, name: &str, payload: &[u8]) -> Vec<u8> {
        let mut rec = vec![0u8; 38];
        let name_bytes = name.as_bytes();
        rec.extend_from_slice(name_bytes);
        rec.push(0);
        while rec.len() % 8 != 0 {
            rec.push(0);
        }
        let data_off = rec.len() as u16;
        rec.extend_from_slice(payload);
        let rec_len = rec.len() as u32;
        rec[0..4].copy_from_slice(&rec_len.to_le_bytes());
        rec[8..16].copy_from_slice(&id.to_le_bytes());
        rec[16..18].copy_from_slice(&0u16.to_le_bytes());
        rec[18..20].copy_from_slice(&data_off.to_le_bytes());
        rec[20..22].copy_from_slice(&38u16.to_le_bytes());
        rec[36..38].copy_from_slice(&0u16.to_le_bytes());

        let total_len = (12 + rec.len() + 4) as u32;
        let mut out = Vec::with_capacity(36 + rec.len() + 4);
        out.extend_from_slice(b"PBUK");
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&5u16.to_le_bytes());
        out.extend_from_slice(&12u32.to_le_bytes());
        out.extend_from_slice(b"DBLB");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&total_len.to_le_bytes());
        out.extend_from_slice(b"DBLB");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&rec);
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn write_test_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
        let mut data = Vec::new();
        let mut central = Vec::new();
        for (name, body) in entries {
            let offset = data.len() as u32;
            let name_b = name.as_bytes();
            let size = body.len() as u32;
            data.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            data.extend_from_slice(&20u16.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(&0u32.to_le_bytes());
            data.extend_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(name_b);
            data.extend_from_slice(body);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_b);
        }
        let cd_offset = data.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        data.extend_from_slice(&central);
        data.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&count.to_le_bytes());
        data.extend_from_slice(&count.to_le_bytes());
        data.extend_from_slice(&cd_size.to_le_bytes());
        data.extend_from_slice(&cd_offset.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn replacenode_overrides_pbuk_lookup_by_name_and_id() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("oh_catalog_node_ov_{nanos}"));
        let assets = root.join("Assets");
        let ov_dir = root.join("override");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::create_dir_all(&ov_dir).unwrap();

        let rec_id = 0x1614_0000_0000_0042_u64;
        let rec_name = "npp.test.guard";
        let orig_payload = [0x01u8, 0x01, 0x0a, 0x02, 42];
        let mod_payload = [0x01u8, 0x01, 0x0a, 0x02, 99];
        let pbuk = build_test_pbuk(rec_id, rec_name, &orig_payload);
        let tor = tor_vfs::myp::build(&[(
            tor_vfs::hash::file_hash("/resources/systemgenerated/buckets/test_0.bkt"),
            &pbuk,
            false,
        )]);
        std::fs::write(assets.join("swtor_main_global_1.tor"), tor).unwrap();

        let install = tor_vfs::Install::open(&root).unwrap();
        install.set_profile_path(None);
        install.set_override_dir(Some(ov_dir.clone()));
        let catalog = PrototypeCatalog::new(&install);

        let base = catalog.fields_by_name(&install, rec_name).unwrap();
        assert_eq!(base.fields[0].value, Value::Int(42));
        let (_, base_by_id) = catalog.fields_and_name_by_id(&install, rec_id).unwrap();
        assert_eq!(base_by_id.fields[0].value, Value::Int(42));

        write_test_zip(
            &ov_dir.join("guard_mod.zip"),
            &[
                (
                    "settings.txt",
                    b"replacenode npp.test.guard files/npp.test.guard.node\n",
                ),
                ("files/npp.test.guard.node", &mod_payload),
            ],
        );
        install.rescan_overrides();
        catalog.clear_caches();

        let ov_by_name = catalog.fields_by_name(&install, rec_name).unwrap();
        assert_eq!(ov_by_name.fields[0].value, Value::Int(99));
        let ov_find_name = catalog
            .find_fields_by_name(&install, rec_name, &[10])
            .unwrap();
        assert_eq!(ov_find_name[0].value, Value::Int(99));
        let (got_name, ov_by_id) = catalog.fields_and_name_by_id(&install, rec_id).unwrap();
        assert_eq!(got_name, rec_name);
        assert_eq!(ov_by_id.fields[0].value, Value::Int(99));
        let ov_find_id = catalog.find_fields_by_id(&install, rec_id, &[10]).unwrap();
        assert_eq!(ov_find_id[0].value, Value::Int(99));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// An install with one archive that holds `files`.
    pub(super) fn install_of(files: &[(u64, Vec<u8>)]) -> (std::path::PathBuf, tor_vfs::Install) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("oh_catalog_records_{nanos}"));
        std::fs::create_dir_all(root.join("Assets")).unwrap();
        let entries: Vec<(u64, &[u8], bool)> = files
            .iter()
            .map(|(hash, bytes)| (*hash, bytes.as_slice(), false))
            .collect();
        let tor = tor_vfs::myp::build(&entries);
        std::fs::write(root.join("Assets/swtor_main_global_1.tor"), tor).unwrap();
        let install = tor_vfs::Install::open(&root).unwrap();
        install.set_profile_path(None);
        (root, install)
    }

    /// An install with one bucket for each of `names`. The record in it has the
    /// number of its bucket as the value of its field 10.
    pub(super) fn one_bucket_each(names: &[String]) -> (std::path::PathBuf, tor_vfs::Install) {
        let buckets: Vec<(u64, Vec<u8>)> = names
            .iter()
            .enumerate()
            .map(|(n, name)| {
                let record = fmt_swtor::gom::write::bucket_record(
                    0x1614_0000_0000_0000 + n as u64,
                    name,
                    &Fields {
                        header_ids: vec![],
                        class: 5,
                        fields: vec![Field {
                            id: 10,
                            kind: 2,
                            value: Value::Int(n as i64),
                        }],
                    },
                );
                let path = format!("/resources/systemgenerated/buckets/test_{n}.bkt");
                (
                    tor_vfs::hash::file_hash(&path),
                    fmt_swtor::gom::write::bucket_of(&[record]),
                )
            })
            .collect();
        install_of(&buckets)
    }

    #[test]
    fn a_record_that_was_read_does_not_unpack_its_bucket_again() {
        let names: Vec<String> = (0..MAX_CACHED_BUCKETS + 6)
            .map(|n| format!("npc.test.n{n}"))
            .collect();
        let (root, install) = one_bucket_each(&names);
        let catalog = PrototypeCatalog::new(&install);
        let first = catalog.bucket_names[names[0].as_str()];
        let unpacked = || {
            let kept = catalog.bucket_cache.lock().unwrap();
            kept.entries.contains_key(&first.bucket)
        };
        let number = |fields: &[Field]| fields[0].value.clone();

        for (n, name) in names.iter().enumerate() {
            let read = catalog.fields_by_name(&install, name).unwrap();
            assert_eq!(number(&read.fields), Value::Int(n as i64));
        }
        assert!(!unpacked(), "64 other buckets took its place");

        // Every way to ask for one record finds the one that was kept.
        let read = catalog.fields_by_name(&install, &names[0]).unwrap();
        assert_eq!(number(&read.fields), Value::Int(0));
        let found = catalog.find_fields_by_name(&install, &names[0], &[10]);
        assert_eq!(number(&found.unwrap()), Value::Int(0));
        let (name, read) = catalog.fields_and_name_by_id(&install, first.id).unwrap();
        assert_eq!(name, "npc.test.n0");
        assert_eq!(number(&read.fields), Value::Int(0));
        let found = catalog.find_fields_by_id(&install, first.id, &[10]);
        assert_eq!(number(&found.unwrap()), Value::Int(0));
        let name = catalog.name_by_id(&install, first.id);
        assert_eq!(name.as_deref(), Some("npc.test.n0"));
        let objects = catalog.objects(&install, &[first.id]);
        assert_eq!(objects.names[&first.id], "npc.test.n0");
        assert!(!unpacked(), "no read of a kept record unpacks its bucket");

        // After a change of the addons everything is read again.
        catalog.clear_caches();
        catalog.fields_by_name(&install, &names[0]).unwrap();
        assert!(unpacked());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_override_wins_over_a_record_that_was_kept() {
        let (root, install) = one_bucket_each(&["npp.test.guard".to_string()]);
        let catalog = PrototypeCatalog::new(&install);
        let id = catalog.bucket_names["npp.test.guard"].id;
        let values = || {
            let (_, all) = catalog.fields_and_name_by_id(&install, id).unwrap();
            let found = catalog.find_fields_by_id(&install, id, &[10]).unwrap();
            [all.fields[0].value.clone(), found[0].value.clone()]
        };
        assert_eq!(values(), [Value::Int(0), Value::Int(0)]);

        let overrides = root.join("override");
        std::fs::create_dir_all(&overrides).unwrap();
        write_test_zip(
            &overrides.join("guard_mod.zip"),
            &[
                (
                    "settings.txt",
                    b"replacenode npp.test.guard files/npp.test.guard.node\n",
                ),
                ("files/npp.test.guard.node", &[1, 1, 10, 2, 99]),
            ],
        );
        install.set_override_dir(Some(overrides));
        install.rescan_overrides();
        assert_eq!(values(), [Value::Int(99), Value::Int(99)]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_kept_records_stay_within_their_size() {
        let record = |bytes: usize| -> Arc<[u8]> { vec![0; bytes].into() };
        let third = MAX_RECORD_BYTES / 3;
        let mut kept = RecordCache::default();
        for n in 0..3 {
            kept.keep((n, 0), record(third));
            kept.keep((n, 0), record(third));
        }
        assert_eq!((kept.entries.len(), kept.bytes), (3, 3 * third));

        // One more makes room with the one that came first.
        kept.keep((3, 0), record(third));
        assert_eq!((kept.entries.len(), kept.bytes), (3, 3 * third));
        assert!(!kept.entries.contains_key(&(0, 0)) && kept.entries.contains_key(&(3, 0)));

        // A record that fills the store by itself leaves only itself.
        kept.keep((4, 0), record(MAX_RECORD_BYTES));
        assert_eq!((kept.entries.len(), kept.bytes), (1, MAX_RECORD_BYTES));
        // One that is larger than the store is not kept at all.
        kept.keep((5, 0), record(MAX_RECORD_BYTES + 1));
        assert_eq!((kept.entries.len(), kept.bytes), (1, MAX_RECORD_BYTES));
        assert_eq!(kept.order.len(), 1);
    }

    #[test]
    fn a_spawner_names_its_npc_records_and_their_one_codex_entry() {
        let row = |fqn: &str| {
            Value::Object(vec![Field {
                id: SPAWNED_FQN,
                kind: 6,
                value: Value::Str(fqn.into()),
            }])
        };
        let source = MockSource {
            by_name: HashMap::from([(
                "spn.test.trainers".to_string(),
                Fields {
                    header_ids: vec![],
                    class: 0,
                    fields: vec![Field {
                        id: SPAWNER_ROWS,
                        kind: 7,
                        value: Value::List(vec![row("npc.a"), row("plc.box"), row("npc.b")]),
                    }],
                },
            )]),
            by_id: HashMap::new(),
        };
        assert_eq!(
            npc_records_from(&source, "spn.test.trainers"),
            ["npc.a", "npc.b"]
        );
        assert_eq!(npc_records_from(&source, "npc.own"), ["npc.own"]);
        assert!(npc_records_from(&source, "spn.missing").is_empty());

        assert_eq!(shared_codex([Some(3), Some(3)].into_iter()), Some(3));
        assert_eq!(shared_codex([Some(3), None].into_iter()), None);
        assert_eq!(shared_codex([None, Some(3)].into_iter()), None);
        assert_eq!(shared_codex(std::iter::empty()), None);
    }
}
