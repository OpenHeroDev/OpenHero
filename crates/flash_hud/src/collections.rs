//! The Collections window's data: SWTOR's collection categories and items,
//! read from the install's `colCollectionCategoriesPrototype` and
//! `colCollectionItemsPrototype`, and the tuples the window's movie code
//! (`as.UI.Window.CollectionsWindow.*`) reads them in.
//!
//! The movie asks three questions (`as.GetsGeneral`):
//!
//! * `getsCollectionCategories()`: every category as nine values, parents
//!   before their children (`ColNavFrame.addTreeNode`): node id, parent id
//!   (0 for a root), display type (1 root, 2 node, 3 leaf), fancy (a pack),
//!   category type (1 shows items, 2 shows the child categories), picture,
//!   items collected, items in all, name.
//! * `getsCollectionCategoryItems(node, text, status, start, count)`: a flag,
//!   then per item an 18 value plate (`ColCardItem.INDEX_*`) and per piece of
//!   the item a 10 value preview block (`ColDisplayItems.setupData`).
//! * `getsFilteredCollectionItemsCount()`: how many items the last such
//!   question matched.
//!
//! Every item counts as collected while [`unlock_all`] holds.

use std::collections::{BTreeMap, HashMap, HashSet};

use fmt_swtor::gom::fields::{Field, Fields, Value as Gom};

use crate::Value;

/// `colCollectionCategoriesPrototype`: the map of every category by key.
pub const CAT_MAP: u64 = 0x4000_0041_033e_b785;
/// A category's name, a string id in `str.gui.collection`.
const CAT_NAME_ID: u64 = 0x4000_0041_033e_b784;
/// A category's parent's key; a root has none.
const CAT_PARENT: u64 = 0x4000_0041_1112_9a72;
/// A category's place among its siblings.
const CAT_SORT: u64 = 0x4000_0041_1428_b410;
/// 2 for a node with children, 3 for a leaf; a root has none.
const CAT_NODE_KIND: u64 = 0x4000_0041_2138_d1d1;
/// A pack: drawn in the window's fancy tree.
const CAT_FANCY: u64 = 0x4000_0041_2138_d1d2;
/// The category's internal name.
const CAT_KEY_NAME: u64 = 0x4000_0041_2138_d1d3;
/// The keys of the items it holds.
const CAT_ITEMS: u64 = 0x4000_0041_215e_a950;

/// `colCollectionItemsPrototype`: the map of every collection item by key.
pub const ITEM_MAP: u64 = 0x4000_0041_0344_aaf8;
/// An item's own number.
const ITEM_NUMBER: u64 = 0x4000_0041_0344_aaf2;
/// An item's internal name.
const ITEM_KEY_NAME: u64 = 0x4000_0041_0344_aaf4;
/// The store's number for the item.
const ITEM_MTX_ID: u64 = 0x4000_004c_a218_0ab9;
/// The `itm.*` records that make up the item (its set).
const ITEM_PIECES: u64 = 0x4000_004c_a218_0abd;
/// The `itm.*` records the preview shows.
const ITEM_DISPLAY: u64 = 0x4000_004c_e412_9b18;

/// Ids of the pieces in a preview start here, so they never meet the ids of
/// the player's own items.
pub const PIECE_ID_BASE: u32 = 0xC000_0000;
/// How many pieces one item can show; the rest are left out.
pub const MAX_PIECES: usize = 63;

/// `ICONBUTTONID_TYPE_ITEM`: the preview's icon buttons are item buttons.
const ICON_TYPE_ITEM: f64 = 6.0;
/// `ColDisplayManager.DISPLAY_ITEMS` and `DISPLAY_COLLECTIONS`.
const DISPLAY_ITEMS: f64 = 1.0;
const DISPLAY_COLLECTIONS: f64 = 2.0;

/// The status filter's three choices (`populateStatusFilterPulldown`).
pub const STATUS_ALL: u32 = 1;
pub const STATUS_COLLECTED: u32 = 2;
pub const STATUS_UNCOLLECTED: u32 = 3;

/// Whether every collection item counts as collected. One switch for
/// testing: on unless `OPENHERO_COLLECTIONS_UNLOCKED=0`.
pub fn unlock_all() -> bool {
    static UNLOCK_ALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *UNLOCK_ALL.get_or_init(|| {
        std::env::var("OPENHERO_COLLECTIONS_UNLOCKED")
            .map(|v| !matches!(v.trim(), "0" | "false" | "off" | "no"))
            .unwrap_or(true)
    })
}

/// How a category's node shows in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Root,
    Node,
    Leaf,
}

impl NodeKind {
    fn number(self) -> f64 {
        match self {
            NodeKind::Root => 1.0,
            NodeKind::Node => 2.0,
            NodeKind::Leaf => 3.0,
        }
    }
}

/// One category of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Category {
    /// The number the window knows it by (1 up, parents before children).
    pub id: u32,
    /// Its parent's id; 0 for a root.
    pub parent: u32,
    pub kind: NodeKind,
    pub fancy: bool,
    pub name: String,
    pub key_name: String,
    /// The items it holds, as indices into [`Collections::items`], by name.
    pub items: Vec<usize>,
}

/// One item (a set) of the collection.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    /// The id the window knows it by (1 up).
    pub id: u32,
    pub mtx_id: u32,
    pub key_name: String,
    /// The `itm.*` records of its set.
    pub pieces: Vec<u64>,
    /// The `itm.*` records the preview shows.
    pub display: Vec<u64>,
}

/// How an `itm.*` record shows: its name, icon and quality, and its text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Look {
    pub name: String,
    pub icon: String,
    pub quality: u32,
    pub description: String,
}

/// The collection as the install holds it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Collections {
    /// Parents before their children, each level in its own order.
    pub categories: Vec<Category>,
    pub items: Vec<Item>,
    /// Every piece's look, by its `itm.*` record's id.
    pub looks: HashMap<u64, Look>,
}

fn int(v: &Gom) -> Option<i64> {
    match v {
        Gom::Int(n) | Gom::Enum(n) => Some(*n),
        _ => None,
    }
}

fn field(fields: &[Field], id: u64) -> Option<&Gom> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn map_of(fields: &Fields, id: u64) -> &[(Gom, Gom)] {
    match fields.fields.iter().find(|f| f.id == id).map(|f| &f.value) {
        Some(Gom::Map(entries)) => entries,
        _ => &[],
    }
}

fn refs(fields: &[Field], id: u64) -> Vec<u64> {
    match field(fields, id) {
        Some(Gom::List(items)) => items
            .iter()
            .filter_map(|v| match v {
                Gom::Ref(r) | Gom::Ref2(r) => Some(*r),
                _ => None,
            })
            .filter(|r| *r != 0)
            .collect(),
        _ => Vec::new(),
    }
}

impl Collections {
    /// Read the two prototypes. `name_of` gives a category's name from its
    /// string id (`str.gui.collection`).
    pub fn parse(
        categories: &Fields,
        items: &Fields,
        name_of: &dyn Fn(u64) -> Option<String>,
    ) -> Collections {
        // Items first: a category names them by key.
        let mut item_list = Vec::new();
        let mut by_key: HashMap<i64, usize> = HashMap::new();
        for (key, value) in map_of(items, ITEM_MAP) {
            let (Some(key), Gom::Object(f)) = (int(key), value) else {
                continue;
            };
            let number = field(f, ITEM_NUMBER).and_then(int).unwrap_or(0);
            let mut display = refs(f, ITEM_DISPLAY);
            let mut pieces = refs(f, ITEM_PIECES);
            display.truncate(MAX_PIECES);
            pieces.truncate(MAX_PIECES);
            by_key.insert(key, item_list.len());
            item_list.push(Item {
                id: 0,
                mtx_id: field(f, ITEM_MTX_ID)
                    .and_then(int)
                    .filter(|n| *n > 0)
                    .or(Some(number).filter(|n| *n > 0))
                    .unwrap_or(0) as u32,
                key_name: match field(f, ITEM_KEY_NAME) {
                    Some(Gom::Str(s)) => s.clone(),
                    _ => String::new(),
                },
                pieces,
                display,
            });
        }
        // A stable order: by the data's own number, then its name.
        let mut order: Vec<usize> = (0..item_list.len()).collect();
        order.sort_by(|a, b| {
            item_list[*a]
                .mtx_id
                .cmp(&item_list[*b].mtx_id)
                .then_with(|| item_list[*a].key_name.cmp(&item_list[*b].key_name))
        });
        let mut remap = vec![0usize; item_list.len()];
        let mut sorted = Vec::with_capacity(item_list.len());
        for (new, old) in order.into_iter().enumerate() {
            remap[old] = new;
            let mut item = item_list[old].clone();
            item.id = new as u32 + 1;
            if item.mtx_id == 0 {
                item.mtx_id = item.id;
            }
            sorted.push(item);
        }
        let by_key: HashMap<i64, usize> = by_key.into_iter().map(|(k, i)| (k, remap[i])).collect();

        // Categories: keys, then the tree.
        struct Raw {
            key: i64,
            parent: Option<i64>,
            sort: i64,
            kind: Option<i64>,
            fancy: bool,
            name: String,
            key_name: String,
            items: Vec<usize>,
        }
        let mut raws: Vec<Raw> = Vec::new();
        for (key, value) in map_of(categories, CAT_MAP) {
            let (Some(key), Gom::Object(f)) = (int(key), value) else {
                continue;
            };
            let name = field(f, CAT_NAME_ID)
                .and_then(int)
                .and_then(|id| name_of(id as u64))
                .unwrap_or_default();
            let item_keys: Vec<usize> = match field(f, CAT_ITEMS) {
                Some(Gom::List(l)) => l
                    .iter()
                    .filter_map(int)
                    .filter_map(|k| by_key.get(&k).copied())
                    .collect(),
                _ => Vec::new(),
            };
            raws.push(Raw {
                key,
                parent: field(f, CAT_PARENT).and_then(int),
                sort: field(f, CAT_SORT).and_then(int).unwrap_or(0),
                kind: field(f, CAT_NODE_KIND).and_then(int),
                fancy: matches!(field(f, CAT_FANCY), Some(Gom::Bool(true))),
                name,
                key_name: match field(f, CAT_KEY_NAME) {
                    Some(Gom::Str(s)) => s.clone(),
                    _ => String::new(),
                },
                items: item_keys,
            });
        }
        let known: HashSet<i64> = raws.iter().map(|r| r.key).collect();
        let mut children: BTreeMap<Option<i64>, Vec<usize>> = BTreeMap::new();
        for (i, r) in raws.iter().enumerate() {
            // An orphan counts as a root rather than vanishing.
            let parent = r.parent.filter(|p| known.contains(p));
            children.entry(parent).or_default().push(i);
        }
        for list in children.values_mut() {
            list.sort_by_key(|i| (raws[*i].sort, raws[*i].key));
        }
        let mut categories_out: Vec<Category> = Vec::with_capacity(raws.len());
        let mut ids: HashMap<i64, u32> = HashMap::new();
        // Depth first, so a parent is before its children.
        let mut stack: Vec<(usize, u32)> = children
            .get(&None)
            .map(|roots| roots.iter().rev().map(|i| (*i, 0)).collect())
            .unwrap_or_default();
        while let Some((i, parent_id)) = stack.pop() {
            let r = &raws[i];
            let id = categories_out.len() as u32 + 1;
            ids.insert(r.key, id);
            let kids = children.get(&Some(r.key));
            let kind = if parent_id == 0 {
                NodeKind::Root
            } else {
                match r.kind {
                    Some(2) => NodeKind::Node,
                    Some(3) => NodeKind::Leaf,
                    _ if kids.is_some() => NodeKind::Node,
                    _ => NodeKind::Leaf,
                }
            };
            let mut items = r.items.clone();
            items.sort_by_key(|n| *n);
            items.dedup();
            categories_out.push(Category {
                id,
                parent: parent_id,
                kind,
                fancy: r.fancy,
                name: r.name.clone(),
                key_name: r.key_name.clone(),
                items,
            });
            if let Some(kids) = kids {
                for k in kids.iter().rev() {
                    stack.push((*k, id));
                }
            }
        }
        Collections {
            categories: categories_out,
            items: sorted,
            looks: HashMap::new(),
        }
    }

    /// Every `itm.*` record a preview or a name needs, once each.
    pub fn wanted_records(&self) -> Vec<u64> {
        let mut seen = HashSet::new();
        self.items
            .iter()
            .flat_map(|i| i.display.iter().chain(&i.pieces))
            .copied()
            .filter(|r| seen.insert(*r))
            .collect()
    }

    pub fn category(&self, id: u32) -> Option<&Category> {
        id.checked_sub(1)
            .and_then(|i| self.categories.get(i as usize))
            .filter(|c| c.id == id)
    }

    pub fn item(&self, id: u32) -> Option<&Item> {
        id.checked_sub(1)
            .and_then(|i| self.items.get(i as usize))
            .filter(|i| i.id == id)
    }

    fn has_children(&self, id: u32) -> bool {
        self.categories.iter().any(|c| c.parent == id)
    }

    /// What the item is called: its first previewed piece's name, else its
    /// internal name.
    pub fn item_name(&self, item: &Item) -> String {
        item.display
            .iter()
            .chain(&item.pieces)
            .filter_map(|r| self.looks.get(r))
            .map(|l| l.name.as_str())
            .find(|n| !n.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| item.key_name.clone())
    }

    /// The icon of the item's first piece that has one.
    pub fn item_icon(&self, item: &Item) -> String {
        item.display
            .iter()
            .chain(&item.pieces)
            .filter_map(|r| self.looks.get(r))
            .map(|l| l.icon.as_str())
            .find(|i| !i.is_empty())
            .map(str::to_string)
            .unwrap_or_default()
    }

    fn item_description(&self, item: &Item) -> String {
        item.display
            .iter()
            .chain(&item.pieces)
            .filter_map(|r| self.looks.get(r))
            .map(|l| l.description.as_str())
            .find(|d| !d.is_empty())
            .map(str::to_string)
            .unwrap_or_default()
    }

    /// The id a piece has in a preview and in `getsItem*` (see
    /// [`PIECE_ID_BASE`]).
    pub fn piece_id(item: &Item, index: usize) -> u32 {
        PIECE_ID_BASE + item.id * (MAX_PIECES as u32 + 1) + index as u32
    }

    /// Whether the item counts as collected.
    pub fn collected(&self, _item: &Item) -> bool {
        unlock_all()
    }

    /// `getsCollectionCategories`: nine values per category.
    pub fn category_tuples(&self) -> Vec<Value> {
        let unlocked = unlock_all();
        let mut out = Vec::with_capacity(self.categories.len() * 9);
        for c in &self.categories {
            let leaf = !self.has_children(c.id);
            let max = c.items.len() as f64;
            out.extend([
                Value::Number(f64::from(c.id)),
                Value::Number(f64::from(c.parent)),
                Value::Number(c.kind.number()),
                Value::Bool(c.fancy),
                Value::Number(if leaf {
                    DISPLAY_ITEMS
                } else {
                    DISPLAY_COLLECTIONS
                }),
                Value::String(String::new()),
                Value::Number(if unlocked { max } else { 0.0 }),
                Value::Number(max),
                Value::String(c.name.clone()),
            ]);
        }
        out
    }

    /// The items of `node` that pass the text and status filter, in the
    /// order the window lists them.
    pub fn filtered(&self, node: u32, text: &str, status: u32) -> Vec<usize> {
        let Some(category) = self.category(node) else {
            return Vec::new();
        };
        let want = text.trim().to_lowercase();
        let mut found: Vec<usize> = category
            .items
            .iter()
            .copied()
            .filter(|i| {
                let item = &self.items[*i];
                let collected = self.collected(item);
                match status {
                    STATUS_COLLECTED => collected,
                    STATUS_UNCOLLECTED => !collected,
                    _ => true,
                }
            })
            .filter(|i| {
                want.is_empty() || {
                    let item = &self.items[*i];
                    self.item_name(item).to_lowercase().contains(&want)
                        || item.display.iter().chain(&item.pieces).any(|r| {
                            self.looks
                                .get(r)
                                .is_some_and(|l| l.name.to_lowercase().contains(&want))
                        })
                }
            })
            .collect();
        found.sort_by_cached_key(|i| {
            (
                self.item_name(&self.items[*i]).to_lowercase(),
                self.items[*i].id,
            )
        });
        found
    }

    /// `getsCollectionCategoryItems`: a flag, then the plate and the preview
    /// blocks of `count` items from the 1-based `start`.
    pub fn category_items(
        &self,
        node: u32,
        text: &str,
        status: u32,
        start: usize,
        count: usize,
    ) -> Vec<Value> {
        let matched = self.filtered(node, text, status);
        let from = start.saturating_sub(1);
        let mut out = vec![Value::Bool(false)];
        for index in matched.iter().skip(from).take(count) {
            out.extend(self.plate(&self.items[*index]));
        }
        out
    }

    /// One item's 18 value plate, then a preview block per piece.
    pub fn plate(&self, item: &Item) -> Vec<Value> {
        let collected = self.collected(item);
        let shown = if item.display.is_empty() {
            &item.pieces
        } else {
            &item.display
        };
        let set_size = item.pieces.len().max(shown.len()).max(1);
        let mut out = vec![
            Value::Number(f64::from(item.id)),
            Value::Number(f64::from(item.mtx_id)),
            Value::String(self.item_name(item)),
            Value::String(format!("col{}", item.id)),
            // Reclaimable, and may be reclaimed now: it is collected.
            Value::Bool(collected),
            Value::Bool(collected),
            Value::Bool(collected),
            Value::Bool(collected),
            // No store: nothing to buy, nothing to view, nothing limited.
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Number(0.0),
            Value::Number(if collected { set_size as f64 } else { 0.0 }),
            Value::Number(set_size as f64),
            Value::Number(0.0),
            Value::String(String::new()),
            Value::Number(shown.len() as f64),
        ];
        for (n, record) in shown.iter().enumerate() {
            let look = self.looks.get(record).cloned().unwrap_or_default();
            out.extend([
                Value::Number(0.0),
                Value::Number(ICON_TYPE_ITEM),
                Value::Number(f64::from(Self::piece_id(item, n))),
                Value::String(look.name),
                Value::String(look.icon),
                Value::Number(1.0),
                Value::Number(f64::from(look.quality.max(1))),
                Value::Number(0.0),
                Value::Number(0.0),
                Value::Number(0.0),
            ]);
        }
        out
    }

    /// The details window's extra values for an item
    /// (`ColDetailsFrame.onChangedColItem`): six restriction slots (none),
    /// no class icons, the description, no requirement lines, usable,
    /// collected, no linked id.
    pub fn details(&self, item: &Item) -> Vec<Value> {
        let mut out = vec![Value::Undefined; 6];
        out.push(Value::Number(0.0));
        out.push(Value::String(self.item_description(item)));
        out.push(Value::Number(0.0));
        out.push(Value::Bool(true));
        out.push(Value::Bool(self.collected(item)));
        out.push(Value::Number(0.0));
        out
    }

    /// The icon a plate's picture stands for: the picture the window asks
    /// for is `gfx/mtxstore/col<item id>_<n>x<n>.dds`.
    pub fn plate_icon_for(&self, path: &str) -> Option<String> {
        let name = path.strip_prefix("gfx/mtxstore/col")?;
        let id: u32 = name.split('_').next()?.parse().ok()?;
        let icon = self.item_icon(self.item(id)?);
        (!icon.is_empty()).then_some(icon)
    }

    /// The pieces of an item as `getsItem*` knows them: their ids with
    /// their names and icons, for the preview's tooltips.
    pub fn piece_entries(&self, item: &Item) -> Vec<(u32, Look)> {
        let shown = if item.display.is_empty() {
            &item.pieces
        } else {
            &item.display
        };
        shown
            .iter()
            .enumerate()
            .map(|(n, r)| {
                (
                    Self::piece_id(item, n),
                    self.looks.get(r).cloned().unwrap_or_default(),
                )
            })
            .collect()
    }
}

/// The question the window asked last (`getsCollectionCategoryItems`), for
/// `getsFilteredCollectionItemsCount`, which has no arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub node: u32,
    pub text: String,
    pub status: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Gom) -> Field {
        Field { id, kind: 0, value }
    }

    fn fields(list: Vec<Field>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: list,
        }
    }

    fn cat(name_id: i64, parent: Option<i64>, sort: i64, kind: Option<i64>, items: &[i64]) -> Gom {
        let mut v = vec![
            f(CAT_NAME_ID, Gom::Int(name_id)),
            f(CAT_SORT, Gom::Int(sort)),
            f(
                CAT_ITEMS,
                Gom::List(items.iter().map(|k| Gom::Int(*k)).collect()),
            ),
        ];
        if let Some(p) = parent {
            v.push(f(CAT_PARENT, Gom::Int(p)));
        }
        if let Some(k) = kind {
            v.push(f(CAT_NODE_KIND, Gom::Enum(k)));
        }
        Gom::Object(v)
    }

    fn item(number: i64, name: &str, pieces: &[u64]) -> Gom {
        Gom::Object(vec![
            f(ITEM_NUMBER, Gom::Int(number)),
            f(ITEM_MTX_ID, Gom::Int(number * 10)),
            f(ITEM_KEY_NAME, Gom::Str(name.into())),
            f(
                ITEM_PIECES,
                Gom::List(pieces.iter().map(|r| Gom::Ref(*r)).collect()),
            ),
            f(
                ITEM_DISPLAY,
                Gom::List(pieces.iter().map(|r| Gom::Ref(*r)).collect()),
            ),
        ])
    }

    fn sample() -> Collections {
        let cats = fields(vec![f(
            CAT_MAP,
            Gom::Map(vec![
                // Listed child first: the parent must still come first.
                (Gom::Int(20), cat(2, Some(10), 1, Some(3), &[100, 101])),
                (Gom::Int(10), cat(1, None, 5, None, &[100, 101, 102])),
                (Gom::Int(30), cat(3, None, 6, None, &[])),
            ]),
        )]);
        let items = fields(vec![f(
            ITEM_MAP,
            Gom::Map(vec![
                (Gom::Int(100), item(2, "b_chest", &[7, 8])),
                (Gom::Int(101), item(1, "a_saber", &[9])),
                (Gom::Int(102), item(3, "c_pet", &[])),
            ]),
        )]);
        let names: HashMap<u64, String> = [(1, "Armor"), (2, "Chests"), (3, "Pets")]
            .into_iter()
            .map(|(k, v)| (k, v.to_string()))
            .collect();
        let mut c = Collections::parse(&cats, &items, &|id| names.get(&id).cloned());
        for (r, n) in [
            (7u64, "Plated Chest"),
            (8, "Plated Legs"),
            (9, "Blue Saber"),
        ] {
            c.looks.insert(
                r,
                Look {
                    name: n.into(),
                    icon: format!("icon_{r}"),
                    quality: 4,
                    description: String::new(),
                },
            );
        }
        c
    }

    #[test]
    fn parents_come_before_children_in_sort_order() {
        let c = sample();
        let names: Vec<_> = c.categories.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Armor", "Chests", "Pets"]);
        assert_eq!(c.categories[1].parent, 1);
        assert_eq!(c.categories[1].kind, NodeKind::Leaf);
        assert_eq!(c.categories[0].kind, NodeKind::Root);
    }

    #[test]
    fn category_tuple_has_nine_values_a_category() {
        let c = sample();
        let t = c.category_tuples();
        assert_eq!(t.len(), 27);
        // Armor: root, shows its children; Chests: a leaf, shows items.
        assert_eq!(t[0], Value::Number(1.0));
        assert_eq!(t[1], Value::Number(0.0));
        assert_eq!(t[2], Value::Number(1.0));
        assert_eq!(t[4], Value::Number(2.0));
        assert_eq!(t[8], Value::String("Armor".into()));
        assert_eq!(t[9 + 4], Value::Number(1.0));
        assert_eq!(t[9 + 1], Value::Number(1.0));
        assert_eq!(t[9 + 7], Value::Number(2.0));
        // Collected: all of them with the switch on.
        assert_eq!(t[9 + 6], Value::Number(2.0));
    }

    #[test]
    fn items_come_sorted_by_name_with_plate_and_previews() {
        let c = sample();
        let out = c.category_items(2, "", STATUS_ALL, 1, 12);
        // The flag, then "Blue Saber" (1 piece) and "Plated Chest" (2).
        assert_eq!(out[0], Value::Bool(false));
        assert_eq!(out.len(), 1 + (18 + 10) + (18 + 20));
        assert_eq!(out[1 + 2], Value::String("Blue Saber".into()));
        assert_eq!(out[1 + 17], Value::Number(1.0));
        assert_eq!(out[1 + 18 + 1], Value::Number(ICON_TYPE_ITEM));
        let second = 1 + 18 + 10;
        assert_eq!(out[second + 2], Value::String("Plated Chest".into()));
        assert_eq!(out[second + 17], Value::Number(2.0));
        assert_eq!(out[second + 14], Value::Number(2.0));
    }

    #[test]
    fn text_filter_and_paging() {
        let c = sample();
        assert_eq!(c.filtered(1, "SABER", STATUS_ALL).len(), 1);
        assert_eq!(c.filtered(1, "legs", STATUS_ALL).len(), 1, "a piece's name");
        assert_eq!(c.filtered(1, "", STATUS_ALL).len(), 3);
        assert_eq!(c.filtered(1, "", STATUS_UNCOLLECTED).len(), 0);
        let page2 = c.category_items(1, "", STATUS_ALL, 3, 12);
        assert_eq!(
            page2.len(),
            1 + 18 + 20,
            "the third by name is the two-piece chest"
        );
    }

    #[test]
    fn plate_picture_names_resolve_to_the_icon() {
        let c = sample();
        let id = c.items.iter().find(|i| i.key_name == "a_saber").unwrap().id;
        assert_eq!(
            c.plate_icon_for(&format!("gfx/mtxstore/col{id}_90x90.dds")),
            Some("icon_9".into())
        );
        assert_eq!(c.plate_icon_for("gfx/icons/x.dds"), None);
    }
}
