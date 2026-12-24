//! The Collections window's queries (`as.GetsGeneral.getsCollection*`),
//! answered from [`crate::collections::Collections`]. Layouts: see that
//! module.

use crate::Value;
use crate::collections::{Query, STATUS_ALL};
use crate::game::GameData;

fn number(args: &[Value], idx: usize) -> Option<f64> {
    match args.get(idx) {
        Some(Value::Number(n)) if n.is_finite() => Some(*n),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text(args: &[Value], idx: usize) -> String {
    match args.get(idx) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// Answer a Collections query; `None` for any other call.
pub fn handle(game: &GameData, name: &str, args: &[Value]) -> Option<Value> {
    match name {
        // Nothing to list before the host has read the install's records.
        "getsCollectionCategories" => Some(Value::List(
            game.collections()
                .map(|c| c.category_tuples())
                .unwrap_or_default(),
        )),
        "getsCollectionCategoryItems" => {
            let query = Query {
                node: number(args, 0).unwrap_or(0.0).max(0.0) as u32,
                text: text(args, 1),
                status: number(args, 2).map_or(STATUS_ALL, |n| n.max(0.0) as u32),
            };
            let start = number(args, 3).unwrap_or(1.0).max(1.0) as usize;
            let count = number(args, 4).unwrap_or(12.0).max(0.0) as usize;
            let out = game
                .collections()
                .map(|c| c.category_items(query.node, &query.text, query.status, start, count))
                .unwrap_or_else(|| vec![Value::Bool(false)]);
            game.set_collection_query(query);
            Some(Value::List(out))
        }
        // No arguments: the window means its last question.
        "getsFilteredCollectionItemsCount" => {
            let q = game.collection_query();
            Some(Value::Number(game.collections().map_or(0.0, |c| {
                c.filtered(q.node, &q.text, q.status).len() as f64
            })))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collections::{Category, Collections, Item, Look, NodeKind};

    fn game() -> std::sync::Arc<GameData> {
        let dir = std::env::temp_dir().join("openhero_ext_test_collections");
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        GameData::new(tor_vfs::Install::open(&dir).expect("empty test install"))
    }

    fn collection() -> Collections {
        let mut c = Collections::default();
        c.categories.push(Category {
            id: 1,
            parent: 0,
            kind: NodeKind::Root,
            fancy: false,
            name: "Pets".into(),
            key_name: String::new(),
            items: vec![0, 1],
        });
        for (n, name) in ["Mynock", "Dewback"].into_iter().enumerate() {
            c.items.push(Item {
                id: n as u32 + 1,
                mtx_id: 100 + n as u32,
                key_name: name.into(),
                pieces: vec![n as u64 + 7],
                display: vec![n as u64 + 7],
            });
            c.looks.insert(
                n as u64 + 7,
                Look {
                    name: name.into(),
                    icon: "pet".into(),
                    quality: 3,
                    description: String::new(),
                },
            );
        }
        c
    }

    #[test]
    fn answers_before_the_install_is_read_with_nothing() {
        let game = game();
        assert_eq!(
            handle(&game, "getsCollectionCategories", &[]),
            Some(Value::List(vec![]))
        );
        assert_eq!(
            handle(&game, "getsFilteredCollectionItemsCount", &[]),
            Some(Value::Number(0.0))
        );
        assert_eq!(handle(&game, "getsItemName", &[]), None);
    }

    #[test]
    fn count_follows_the_last_items_question() {
        let game = game();
        game.set_collections(collection());
        let Some(Value::List(tuples)) = handle(&game, "getsCollectionCategories", &[]) else {
            panic!("a list");
        };
        assert_eq!(tuples.len(), 9);
        let ask = |text: &str, start: f64| {
            vec![
                Value::Number(1.0),
                Value::String(text.into()),
                Value::Number(1.0),
                Value::Number(start),
                Value::Number(12.0),
            ]
        };
        let Some(Value::List(page)) = handle(&game, "getsCollectionCategoryItems", &ask("", 1.0))
        else {
            panic!("a list");
        };
        assert_eq!(page.len(), 1 + 2 * (18 + 10));
        assert_eq!(
            handle(&game, "getsFilteredCollectionItemsCount", &[]),
            Some(Value::Number(2.0))
        );
        handle(&game, "getsCollectionCategoryItems", &ask("dew", 1.0));
        assert_eq!(
            handle(&game, "getsFilteredCollectionItemsCount", &[]),
            Some(Value::Number(1.0))
        );
        // A piece's tooltip is asked for by the id its preview block gave.
        let Value::Number(piece) = page[1 + 18 + 2] else {
            panic!("a piece id");
        };
        assert_eq!(
            game.item(piece as u32).map(|i| i.name),
            Some("Dewback".into())
        );
    }
}
