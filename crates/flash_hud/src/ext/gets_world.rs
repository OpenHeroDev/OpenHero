//! Binary-verified World Map, Minimap, Codex, and Currency queries
//! (`ui_hud.swf` sprites 20508, 21128, 21203, 21365).

use crate::Value;
use crate::game::GameData;

/// Handle World Map bounds, Currency, and Codex ExternalInterface queries.
pub fn handle(game: &GameData, name: &str, args: &[Value]) -> Option<Value> {
    let val = match name {
        "getsRequestMapBounds" => {
            let b = game
                .map_info()
                .bounds
                .unwrap_or([-25.0, 0.0, -25.0, 25.0, 0.0, 25.0]);
            Value::List(b.into_iter().map(Value::Number).collect())
        }
        "getsGuiCurrency" => {
            let list = game.currencies();
            let mut out = Vec::with_capacity(list.len() * 13);
            for entry in &list {
                entry.push_values(&mut out);
            }
            Value::List(out)
        }
        "getsCodexCategories" => {
            let (cats, _) = game.codex();
            let mut out = Vec::with_capacity(cats.len() * 4);
            for c in cats {
                out.push(Value::String(c.fqn));
                out.push(Value::String(c.name));
                out.push(Value::Number(f64::from(c.unlocked)));
                out.push(Value::Number(f64::from(c.total)));
            }
            Value::List(out)
        }
        "getsCodexCategoryCodices" => {
            let want = match args.first() {
                Some(Value::String(s)) => s.as_str(),
                _ => "",
            };
            let (_, entries) = game.codex();
            let mut out = Vec::new();
            for e in entries {
                if e.category_fqn == want {
                    out.push(Value::Number(f64::from(e.id)));
                    out.push(Value::String(if e.unread {
                        format!("{} (new)", e.title)
                    } else {
                        e.title
                    }));
                }
            }
            Value::List(out)
        }
        "getsCodexDetails" => {
            let want_id = match args.first() {
                Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => *n as u32,
                _ => 0,
            };
            let (_, entries) = game.codex();
            if let Some(e) = entries.into_iter().find(|e| e.id == want_id) {
                if e.unread {
                    crate::panels::note_codex_opened(e.id);
                }
                Value::List(vec![
                    Value::String(e.category_fqn),
                    Value::String(e.title),
                    Value::String(e.body),
                    Value::String(e.image),
                ])
            } else {
                Value::List(Vec::new())
            }
        }
        "getsCodexCrossTotals" | "getsCodexTotals" => {
            let (cats, _) = game.codex();
            let unlocked: u32 = cats.iter().map(|c| c.unlocked).sum();
            let total: u32 = cats.iter().map(|c| c.total).sum();
            Value::List(vec![
                Value::Number(f64::from(unlocked)),
                Value::Number(f64::from(total)),
            ])
        }
        _ => return None,
    };

    Some(val)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::{CodexCategoryEntry, CodexEntry, take_codex_opened};

    #[test]
    fn a_new_codex_entry_is_marked_until_it_is_opened() {
        let dir = std::env::temp_dir().join("openhero_gets_world_test_codex");
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        let game = GameData::new(tor_vfs::Install::open(&dir).expect("empty test install"));
        let entry = |id: u32, title: &str, unread: bool| CodexEntry {
            id,
            category_fqn: "cdx.planets".into(),
            title: title.into(),
            unread,
            ..CodexEntry::default()
        };
        game.set_codex(
            vec![CodexCategoryEntry {
                fqn: "cdx.planets".into(),
                name: "Planets".into(),
                unlocked: 2,
                total: 5,
            }],
            vec![entry(4, "Tython", true), entry(9, "Coruscant", false)],
        );
        assert_eq!(
            handle(
                &game,
                "getsCodexCategoryCodices",
                &[Value::String("cdx.planets".into())]
            ),
            Some(Value::List(vec![
                Value::Number(4.0),
                Value::String("Tython (new)".into()),
                Value::Number(9.0),
                Value::String("Coruscant".into()),
            ]))
        );
        for id in [4.0, 4.0, 9.0] {
            let _ = handle(&game, "getsCodexDetails", &[Value::Number(id)]);
        }
        assert_eq!(take_codex_opened(), [4]);
        assert!(take_codex_opened().is_empty());
    }
}
