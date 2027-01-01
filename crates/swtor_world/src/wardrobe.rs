//! Every look a player can wear, for the wardrobe window: the armour and
//! weapon appearances of the install's `itm.*` records, with the items that
//! look the same merged into one [`Style`].
//!
//! The scan reads every item record once, which takes seconds, so the host
//! runs it on a worker and keeps [`Wardrobe::to_text`] for the next start.

use std::collections::{BTreeMap, HashMap};

use fmt_swtor::appearance::Slot;
use fmt_swtor::gom::known::ItemRecord;
use fmt_swtor::gom::outfits::{parse_item_strings, resolve_item_text};
use fmt_swtor::gom::{Node, bucket, prototype};
use tor_vfs::Install;

use crate::designer_catalog::{CatalogSlot, discover_sources};

/// The outfit slots in the Outfitter's order: head, hands, waist, legs,
/// feet, wrists, chest, main hand, off hand.
pub const SLOTS: [CatalogSlot; 9] = [
    CatalogSlot::Head,
    CatalogSlot::Hands,
    CatalogSlot::Waist,
    CatalogSlot::Legs,
    CatalogSlot::Feet,
    CatalogSlot::Wrists,
    CatalogSlot::Chest,
    CatalogSlot::MainHand,
    CatalogSlot::OffHand,
];

/// The first weapon slot's place in [`SLOTS`].
pub const FIRST_WEAPON: usize = 7;

/// Where the items that give a look come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// Drops, rewards, vendors, crafting and every other item of the game.
    Loot,
    /// The Cartel Market.
    Cartel,
    /// The items the game's characters hold. Nearly all are weapons.
    Npc,
}

impl Origin {
    pub const ALL: [Self; 3] = [Self::Loot, Self::Cartel, Self::Npc];

    /// The origin of an item record. Whole parts of the name count, because
    /// Cartel Market sets such as `itm.mtx.gear.season2.ald_npc` have "npc"
    /// inside one, and `itm.mercury.*` is the Cartel Market's older prefix.
    pub fn of(record: &str) -> Self {
        let mut parts = record.split('.').skip(1);
        if parts
            .clone()
            .any(|p| p == "mercury" || p.starts_with("mtx"))
        {
            Self::Cartel
        } else if parts.next() == Some("npc") {
            Self::Npc
        } else {
            Self::Loot
        }
    }
}

/// An item that gives a style, and the classes it gives it to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub item: u64,
    pub record: String,
    pub name: String,
    pub icon: String,
    pub quality: u32,
    /// The only classes (`class.pc.*` ids) the item looks like this on;
    /// empty for every class.
    pub only: Vec<u64>,
    /// The classes the item looks different on.
    pub except: Vec<u64>,
}

impl Source {
    fn suits(&self, class: Option<u64>) -> bool {
        match class {
            Some(c) => {
                (self.only.is_empty() || self.only.contains(&c)) && !self.except.contains(&c)
            }
            None => self.only.is_empty(),
        }
    }

    /// Which of two sources stands for the style: a record that is not a
    /// test or an NPC's own first, then the older record.
    fn rank(&self) -> (bool, u64) {
        let odd = ["test", "npc", "deprecated", "qa_"]
            .iter()
            .any(|w| self.record.contains(w));
        (odd, self.item)
    }
}

/// One look in the wardrobe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    /// What makes it this look: the name it is collected under.
    pub key: String,
    /// The places in [`SLOTS`] it goes in, one bit each.
    pub slots: u16,
    /// One item for each origin and set of classes that can wear it.
    pub sources: Vec<Source>,
}

impl Style {
    pub fn fits(&self, slot: usize) -> bool {
        self.slots & (1 << slot) != 0
    }

    /// The item that gives this look to a character of `class`.
    pub fn source_for(&self, class: Option<u64>) -> Option<&Source> {
        self.source_of(class, None)
    }

    /// The item of `origin` that gives this look to a character of `class`,
    /// or the one that stands for the look when any origin will do.
    pub fn source_of(&self, class: Option<u64>, origin: Option<Origin>) -> Option<&Source> {
        self.sources
            .iter()
            .find(|s| s.suits(class) && origin.is_none_or(|o| Origin::of(&s.record) == o))
    }
}

/// Every style of an install.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wardrobe {
    pub styles: Vec<Style>,
    /// The styles each item record gives (by its name's hash).
    by_record: HashMap<u64, Vec<u32>>,
    /// Wearable records left out: they have no name, or nothing to draw.
    pub left_out: usize,
}

/// A wearable item as scanned, before its appearance is known.
struct Item {
    source: Source,
    slots: u16,
    base: Option<u64>,
    by_class: Vec<(u64, u64)>,
    weapon: Option<String>,
}

fn record_hash(record: &str) -> u64 {
    tor_vfs::hash::game_path_hash(record)
}

/// The key of an armour piece's look.
fn armour_key(slot: &Slot) -> String {
    let list = |ids: &[u32]| ids.iter().map(u32::to_string).collect::<Vec<_>>().join(".");
    format!(
        "{}:{}:{}:{}:{}",
        slot.slot,
        slot.model,
        slot.material.map_or("-".into(), |m| m.to_string()),
        list(&slot.attachments),
        list(&slot.hues)
    )
}

fn decode_node(
    install: &Install,
    node: &Node<'_>,
) -> Result<fmt_swtor::gom::fields::Fields, String> {
    if install.has_node_overrides()
        && let Some(res) = install.read_node_override(node.name)
    {
        let bytes = res.map_err(|e| e.to_string())?;
        return fmt_swtor::gom::decode_node_override(&bytes).map_err(|e| e.to_string());
    }
    node.decode().map_err(|e| e.to_string())
}

/// An addon's item, from what it says and what the game item it is like has.
fn new_item(
    new: &tor_vfs::items::NewItem,
    items: &[Item],
    looks: &mut HashMap<u64, Slot>,
) -> Option<Item> {
    let like = match &new.like {
        None => None,
        Some(like) => {
            let id = like
                .strip_prefix("0x")
                .and_then(|hex| u64::from_str_radix(hex, 16).ok());
            Some(items.iter().find(|item| match id {
                Some(id) => item.source.item == id,
                None => item.source.record == *like,
            })?)
        }
    };
    let slots = match new.slot {
        Some(slot) => {
            let slot = CatalogSlot::from_con_slot(crate::new_items::con_slot(slot))?;
            1 << SLOTS.iter().position(|at| *at == slot)?
        }
        None => like?.slots,
    };
    let mut base = like.and_then(|item| item.base);
    let mut by_class = like.map_or_else(Vec::new, |item| item.by_class.clone());
    if new.has_look() {
        let worn = base.and_then(|id| looks.get(&id));
        let look = crate::new_items::look_slot(new, worn)?;
        looks.insert(new.look, look);
        base = Some(new.look);
        by_class.clear();
    }
    let icon = new
        .icon
        .clone()
        .or_else(|| like.map(|item| item.source.icon.clone()));
    let quality = new
        .quality
        .map(|q| q as u32)
        .or_else(|| like.map(|item| item.source.quality));
    Some(Item {
        source: Source {
            item: new.id,
            record: new.record.clone(),
            name: new.name.clone(),
            icon: icon.unwrap_or_default(),
            quality: quality.unwrap_or(2),
            only: vec![],
            except: vec![],
        },
        slots,
        base,
        by_class,
        weapon: match &new.weapon {
            Some(_) => Some(new.record.clone()),
            None => like.and_then(|item| item.weapon.clone()),
        },
    })
}

impl Wardrobe {
    /// Reads every wearable item in `install`.
    pub fn scan(install: &Install) -> Self {
        let strings = install
            .read(&fmt_swtor::stb::path("en-us", "itm"))
            .and_then(Result::ok)
            .map(|b| parse_item_strings(&b))
            .unwrap_or_default();
        let mut items = Vec::new();
        let mut looks: HashMap<u64, Slot> = HashMap::new();
        let mut left_out = 0;
        let mut take = |node: &Node| match node.kind() {
            "itm" => {
                let Ok(fields) = decode_node(install, node) else {
                    return;
                };
                let rec = ItemRecord::from_fields(&fields);
                let slots = rec
                    .slot_types
                    .iter()
                    .filter_map(|s| CatalogSlot::from_con_slot(*s))
                    .filter_map(|s| SLOTS.iter().position(|at| *at == s))
                    .fold(0u16, |mask, at| mask | 1 << at);
                if slots == 0 {
                    return;
                }
                let name = rec
                    .name_encoded
                    .as_deref()
                    .and_then(|enc| resolve_item_text(&strings, enc))
                    .map(|(n, _)| n.trim().replace(['\t', '\n', '\r'], " "))
                    .filter(|n| !n.is_empty());
                let Some(name) = name else {
                    left_out += 1;
                    return;
                };
                items.push(Item {
                    source: Source {
                        item: node.id,
                        record: node.name.to_string(),
                        name,
                        icon: rec.icon.unwrap_or_default(),
                        quality: rec.base_quality.unwrap_or(0).clamp(0, 15) as u32,
                        only: vec![],
                        except: vec![],
                    },
                    slots,
                    base: rec.appearance_spec,
                    by_class: rec.appearance_by_class,
                    weapon: rec.weapon_appearance_spec,
                });
            }
            "ipp" => {
                if let Ok(fields) = decode_node(install, node)
                    && let Some(slot) = crate::appearance::item_appearance_slot(install, &fields)
                {
                    looks.insert(node.id, slot);
                }
            }
            _ => {}
        };
        let (prototypes, buckets) = discover_sources(install);
        for hash in prototypes {
            if let Some(Ok(bytes)) = install.read_hash(hash)
                && let Ok(node) = prototype::read(&bytes)
            {
                take(&node);
            }
        }
        for hash in buckets {
            if let Some(Ok(bytes)) = install.read_hash(hash)
                && let Ok(nodes) = bucket::read(&bytes)
            {
                for node in &nodes {
                    take(node);
                }
            }
        }
        for new in install.new_items().iter().flat_map(|all| all.iter()) {
            match new_item(new, &items, &mut looks) {
                Some(item) => items.push(item),
                None => left_out += 1,
            }
        }
        let mut meshes: HashMap<String, bool> = HashMap::new();
        let mut has_mesh = |spec: &str| {
            *meshes
                .entry(spec.to_string())
                .or_insert_with(|| crate::appearance::weapon_mesh_of_spec(install, spec).is_some())
        };
        Self::merge(items, &looks, &mut has_mesh, left_out)
    }

    fn merge(
        items: Vec<Item>,
        looks: &HashMap<u64, Slot>,
        has_mesh: &mut dyn FnMut(&str) -> bool,
        mut left_out: usize,
    ) -> Self {
        let mut styles: BTreeMap<String, Style> = BTreeMap::new();
        let mut gives: Vec<(u64, String)> = Vec::new();
        for item in items {
            let armour = item.slots & ((1 << FIRST_WEAPON) - 1);
            let mut found: Vec<(String, u16, Source)> = Vec::new();
            if armour == 0 {
                if let Some(spec) = item.weapon.as_deref().filter(|s| has_mesh(s)) {
                    let key = format!("weapon:{}", spec.trim().to_ascii_lowercase());
                    found.push((key, item.slots, item.source.clone()));
                }
            } else {
                // The classes by the look the item has on them.
                let mut classes: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
                for (class, ipp) in &item.by_class {
                    classes.entry(*ipp).or_default().push(*class);
                }
                let mut look = |ipp: u64, only: Vec<u64>, except: Vec<u64>| {
                    let Some(slot) = looks.get(&ipp) else { return };
                    let at = SLOTS
                        .iter()
                        .position(|s| s.app_slot_name() == Some(slot.slot.as_str()));
                    // A piece drawn in another slot than it is worn in
                    // cannot be put on from here.
                    let Some(at) = at.filter(|at| armour & (1 << at) != 0) else {
                        return;
                    };
                    let mut source = item.source.clone();
                    source.only = only;
                    source.except = except;
                    found.push((armour_key(slot), 1 << at, source));
                };
                if let Some(base) = item.base {
                    let mut except: Vec<u64> = item.by_class.iter().map(|(c, _)| *c).collect();
                    except.sort_unstable();
                    look(base, vec![], except);
                }
                for (ipp, mut only) in classes {
                    only.sort_unstable();
                    look(ipp, only, vec![]);
                }
            }
            if found.is_empty() {
                left_out += 1;
            }
            for (key, slots, source) in found {
                gives.push((record_hash(&source.record), key.clone()));
                let style = styles.entry(key.clone()).or_insert_with(|| Style {
                    key,
                    slots: 0,
                    sources: vec![],
                });
                style.slots |= slots;
                let origin = Origin::of(&source.record);
                match style.sources.iter_mut().find(|s| {
                    s.only == source.only
                        && s.except == source.except
                        && Origin::of(&s.record) == origin
                }) {
                    Some(old) if source.rank() < old.rank() => *old = source,
                    Some(_) => {}
                    None => style.sources.push(source),
                }
            }
        }
        let mut styles: Vec<Style> = styles.into_values().collect();
        for style in &mut styles {
            // An item every class can wear stands for the style first.
            style
                .sources
                .sort_by_key(|s| (!s.only.is_empty(), s.except.len(), s.rank()));
        }
        styles.sort_by(|a, b| (&a.sources[0].name, &a.key).cmp(&(&b.sources[0].name, &b.key)));
        let at: HashMap<&str, u32> = styles
            .iter()
            .enumerate()
            .map(|(i, s)| (s.key.as_str(), i as u32))
            .collect();
        let mut by_record: HashMap<u64, Vec<u32>> = HashMap::new();
        for (hash, key) in gives {
            let list = by_record.entry(hash).or_default();
            let i = at[key.as_str()];
            if !list.contains(&i) {
                list.push(i);
            }
        }
        Self {
            styles,
            by_record,
            left_out,
        }
    }

    /// The styles item record `record` gives.
    pub fn styles_of<'a>(&'a self, record: &str) -> impl Iterator<Item = &'a Style> {
        self.by_record
            .get(&record_hash(record))
            .into_iter()
            .flatten()
            .filter_map(|i| self.styles.get(*i as usize))
    }

    /// The whole wardrobe as text, for the store.
    pub fn to_text(&self) -> String {
        use std::fmt::Write;
        let ids = |list: &[u64]| {
            list.iter()
                .map(|c| format!("{c:x}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        let mut out = format!("left_out\t{}\n", self.left_out);
        for style in &self.styles {
            let _ = writeln!(out, "style\t{}\t{}", style.slots, style.key);
            for s in &style.sources {
                let _ = writeln!(
                    out,
                    "from\t{:x}\t{}\t{}\t{}\t{}\t{}\t{}",
                    s.item,
                    s.quality,
                    ids(&s.only),
                    ids(&s.except),
                    s.record,
                    s.icon,
                    s.name
                );
            }
        }
        let mut records: Vec<_> = self.by_record.iter().collect();
        records.sort();
        for (hash, list) in records {
            let list: Vec<String> = list.iter().map(u32::to_string).collect();
            let _ = writeln!(out, "item\t{hash:x}\t{}", list.join(","));
        }
        out.push_str("end\n");
        out
    }

    /// [`Self::to_text`] read back; `None` when it is damaged or cut short.
    pub fn from_text(text: &str) -> Option<Self> {
        let ids = |list: &str| -> Option<Vec<u64>> {
            list.split(',')
                .filter(|s| !s.is_empty())
                .map(|s| u64::from_str_radix(s, 16).ok())
                .collect()
        };
        let mut out = Self::default();
        let mut ended = false;
        for line in text.lines() {
            let mut w = line.split('\t');
            match w.next()? {
                "left_out" => out.left_out = w.next()?.parse().ok()?,
                "style" => out.styles.push(Style {
                    slots: w.next()?.parse().ok()?,
                    key: w.next()?.to_string(),
                    sources: vec![],
                }),
                "from" => {
                    let source = Source {
                        item: u64::from_str_radix(w.next()?, 16).ok()?,
                        quality: w.next()?.parse().ok()?,
                        only: ids(w.next()?)?,
                        except: ids(w.next()?)?,
                        record: w.next()?.to_string(),
                        icon: w.next()?.to_string(),
                        name: w.next()?.to_string(),
                    };
                    out.styles.last_mut()?.sources.push(source);
                }
                "item" => {
                    let hash = u64::from_str_radix(w.next()?, 16).ok()?;
                    let list: Option<Vec<u32>> =
                        w.next()?.split(',').map(|s| s.parse().ok()).collect();
                    out.by_record.insert(hash, list?);
                }
                "end" => ended = true,
                _ => return None,
            }
        }
        ended.then_some(out)
    }
}

/// One of the game's garment colours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hue {
    pub id: u32,
    pub name: String,
    pub rgb: [u8; 3],
}

/// The game's garment colours, sorted so like colours stand together: the
/// greys from dark to light, then the others by hue. Colours that look the
/// same are listed once each, because their shine can differ.
pub fn hues(install: &Install) -> Vec<Hue> {
    let Some(table) = crate::appearance::colour_table(install, "garmenthue") else {
        return Vec::new();
    };
    let mut out: Vec<Hue> = table
        .by_id
        .iter()
        .filter(|(id, _)| *id != 0 && table.file(*id).is_some())
        .map(|(id, rgb)| Hue {
            id: *id,
            name: table.art_name(*id).unwrap_or_default().to_string(),
            rgb: *rgb,
        })
        .collect();
    out.sort_by_key(|h| {
        let [r, g, b] = h.rgb.map(i32::from);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let spread = max - min;
        if spread * 8 <= max {
            return (0, max, h.id);
        }
        let turn = if max == r {
            (g - b) * 60 / spread
        } else if max == g {
            120 + (b - r) * 60 / spread
        } else {
            240 + (r - g) * 60 / spread
        };
        (1 + turn.rem_euclid(360) / 20, max, h.id)
    });
    out.dedup_by_key(|h| h.id);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, slots: u16, base: Option<u64>, by_class: Vec<(u64, u64)>) -> Item {
        Item {
            source: Source {
                item: id,
                record: format!("itm.{id}"),
                name: format!("Item {id}"),
                icon: "icon".into(),
                quality: 2,
                only: vec![],
                except: vec![],
            },
            slots,
            base,
            by_class,
            weapon: None,
        }
    }

    fn slot(name: &str, model: u32) -> Slot {
        Slot {
            slot: name.into(),
            model,
            material: Some(1),
            attachments: vec![],
            hues: vec![],
        }
    }

    const CHEST: u16 = 1 << 6;

    #[test]
    fn items_that_look_the_same_are_one_style() {
        let looks = HashMap::from([
            (1, slot("chest", 10)),
            (2, slot("chest", 10)),
            (3, slot("leg", 5)),
        ]);
        let w = Wardrobe::merge(
            vec![
                item(8, CHEST, Some(2), vec![]),
                item(7, CHEST, Some(1), vec![]),
                // Drawn on the legs but worn on the chest, and no look at all.
                item(9, CHEST, Some(3), vec![]),
                item(10, CHEST, None, vec![]),
            ],
            &looks,
            &mut |_| false,
            0,
        );
        assert_eq!(w.styles.len(), 1);
        assert_eq!(w.left_out, 2);
        assert!(w.styles[0].fits(6) && !w.styles[0].fits(0));
        assert_eq!(w.styles[0].source_for(None).unwrap().item, 7);
        // Either item unlocks it.
        assert_eq!(w.styles_of("itm.8").count(), 1);
        assert_eq!(w.styles_of("itm.7").count(), 1);
        assert_eq!(w.styles_of("itm.9").count(), 0);
        assert_eq!(Wardrobe::from_text(&w.to_text()), Some(w.clone()));
        assert_eq!(Wardrobe::from_text("left_out\t0\n"), None);
    }

    #[test]
    fn a_new_item_gives_a_look_of_its_own() {
        let read = |text: &str| {
            let file = std::path::Path::new("a.txt");
            tor_vfs::items::parse(file, "set", text).items.remove(0).1
        };
        let mut looks = HashMap::from([(1, slot("chest", 10))]);
        let games = [item(7, CHEST, Some(1), vec![(100, 1)])];
        let model = read("item a\nname New Robe\nslot chest\nmodel a/b.gr2");
        let made = new_item(&model, &games, &mut looks).unwrap();
        assert_eq!((made.slots, made.base), (CHEST, Some(model.look)));
        assert_eq!(made.source.name, "New Robe");
        // Like a game item, with a cape over that item's look.
        let cape = read("item b\nlike 0x7\nslot chest\nattach a/cape.gr2");
        let caped = new_item(&cape, &games, &mut looks).unwrap();
        assert_eq!(looks[&cape.look].model, 10);
        assert_eq!(caped.source.icon, "icon");
        assert!(caped.by_class.is_empty());
        // A game item under another name shares that item's look.
        let named = read("item c\nlike itm.7");
        let named = new_item(&named, &games, &mut looks).unwrap();
        assert_eq!(named.base, Some(1));
        // One like an item that is not there is left out.
        assert!(new_item(&read("item d\nlike itm.8"), &games, &mut looks).is_none());

        let mut items = vec![made, caped, named];
        items.extend(games);
        let w = Wardrobe::merge(items, &looks, &mut |_| false, 0);
        assert_eq!(w.styles.len(), 3);
        assert_eq!(w.styles_of("itm.addon.set.a").count(), 1);
    }

    #[test]
    fn a_look_keeps_one_item_of_each_origin() {
        let looks = HashMap::from([(1, slot("chest", 10))]);
        let from = |id, record: &str| {
            let mut made = item(id, CHEST, Some(1), vec![]);
            made.source.record = record.into();
            made
        };
        let w = Wardrobe::merge(
            vec![
                from(3, "itm.mtx.gear.season2.ald_npc.chest"),
                from(9, "itm.gen.chest_b"),
                from(5, "itm.gen.chest_a"),
            ],
            &looks,
            &mut |_| false,
            0,
        );
        assert_eq!(w.styles.len(), 1);
        let style = &w.styles[0];
        assert_eq!(style.sources.len(), 2);
        let item = |origin| style.source_of(None, origin).map(|s| s.item);
        assert_eq!(item(None), Some(5));
        assert_eq!(item(Some(Origin::Loot)), Some(5));
        assert_eq!(item(Some(Origin::Cartel)), Some(3));
        assert_eq!(item(Some(Origin::Npc)), None);
        assert_eq!(Origin::of("itm.npc.weapon.a"), Origin::Npc);
        assert_eq!(Origin::of("itm.npc.assaultcannon.high39.a02_v01_green"), Origin::Npc);
        assert_eq!(Origin::of("itm.gen.mtx.a"), Origin::Cartel);
        assert_eq!(Origin::of("itm.mercury.armor.valiant_jedi.chest"), Origin::Cartel);
        assert_eq!(
            Origin::of("itm.mercury.weapon.dualsaber.mtx06.a02_v01"),
            Origin::Cartel
        );
        assert_eq!(Origin::of("itm.eq.cc.ashara.legs"), Origin::Loot);
        assert_eq!(Origin::of("itm.custom.vanity.head"), Origin::Loot);
        assert_eq!(Wardrobe::from_text(&w.to_text()), Some(w.clone()));
    }

    #[test]
    fn a_look_for_one_class_is_offered_to_that_class_only() {
        let looks = HashMap::from([(1, slot("chest", 10)), (2, slot("chest", 20))]);
        let w = Wardrobe::merge(
            vec![item(7, CHEST, Some(1), vec![(100, 2)])],
            &looks,
            &mut |_| false,
            0,
        );
        assert_eq!(w.styles.len(), 2);
        let offered = |class| {
            w.styles
                .iter()
                .filter(|s| s.source_for(Some(class)).is_some())
                .map(|s| s.key.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(offered(100), vec!["chest:20:1::"]);
        assert_eq!(offered(200), vec!["chest:10:1::"]);
        assert_eq!(Wardrobe::from_text(&w.to_text()), Some(w.clone()));
    }

    #[test]
    fn a_weapon_fits_every_hand_its_items_fit() {
        let weapon = |id, slots| Item {
            weapon: Some("Saber_A01".into()),
            ..item(id, slots, None, vec![])
        };
        let w = Wardrobe::merge(
            vec![weapon(1, 1 << 7), weapon(2, 1 << 8)],
            &HashMap::new(),
            &mut |s| s == "Saber_A01",
            0,
        );
        assert_eq!(w.styles.len(), 1);
        assert!(w.styles[0].fits(7) && w.styles[0].fits(8));
    }
}
