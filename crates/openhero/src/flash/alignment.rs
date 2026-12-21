//! The character sheet's force alignment ring (`ForceAlignmentIndicator`):
//! SWTOR's tiers from its `chrForceAlignmentData` record, named from the
//! `str/gui/alignment` table, and where the player's light and dark points
//! put them.
//!
//! The ring reads `as.VariablesPlayer`'s `alignment` (light minus dark),
//! `alignmentLight`, `alignmentDark`, `alignmentTierId` (shown as its size
//! in the middle), `alignmentTier` (the tier's name) and `alignmentMax`
//! (its tooltip's next tier), and asks `getsAllAlignmentTiers` for its
//! range (the first two numbers).

use flash_hud::Value;
use fmt_swtor::gom::fields::{Fields, Value as V};

/// `chrForceAlignmentData`'s fields.
const RECORD: &str = "chrForceAlignmentData";
const LIGHT_TIERS: u64 = 0x4000_0004_e287_399a;
const DARK_TIERS: u64 = 0x4000_0004_e287_399b;
const NEUTRAL: u64 = 0x4000_0005_dbbd_bf7a;
const MAX: u64 = 0x4000_000d_aa0b_40ef;
const MIN: u64 = 0x4000_000d_aa0b_40f0;
/// A tier's points (a float: 300, 2000, ...; negative for the dark side).
const THRESHOLD: u64 = 0x4000_0004_e287_399e;
/// A tier's short name in `str/gui/alignment` ("Light I", "Dark V").
const SHORT_NAME: u64 = 0x4000_000e_bbd9_4e49;

/// One tier: the points it starts at and its name.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Tier {
    pub points: i64,
    pub name: String,
}

/// SWTOR's tiers, each side's from the smallest.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Tiers {
    pub light: Vec<Tier>,
    pub dark: Vec<Tier>,
    pub neutral: String,
    pub min: i64,
    pub max: i64,
}

/// Where a character's points put them.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Standing {
    /// Light minus dark.
    pub net: i64,
    /// The tier's rank, positive on the light side, negative on the dark
    /// side, 0 when neutral.
    pub tier_id: i64,
    pub tier: String,
    /// The points of the next tier up on the side the character leans to
    /// (the last tier's own at the top).
    pub next: i64,
}

impl Tiers {
    /// The record's tiers, named by `name` (an `str/gui/alignment` id).
    pub fn read(fields: &Fields, name: &dyn Fn(u32) -> Option<String>) -> Option<Tiers> {
        let field = |id: u64| fields.fields.iter().find(|f| f.id == id).map(|f| &f.value);
        let int = |v: Option<&V>| match v {
            Some(V::Int(n)) => Some(*n),
            _ => None,
        };
        let short = |row: &[fmt_swtor::gom::fields::Field]| {
            row.iter()
                .find(|f| f.id == SHORT_NAME)
                .and_then(|f| match f.value {
                    V::Int(id) => name(id as u32),
                    _ => None,
                })
        };
        let side = |id: u64| -> Option<Vec<Tier>> {
            let Some(V::List(rows)) = field(id) else {
                return None;
            };
            let mut tiers: Vec<Tier> = rows
                .iter()
                .filter_map(|row| {
                    let V::Object(row) = row else { return None };
                    let points = row.iter().find_map(|f| match (f.id, &f.value) {
                        (THRESHOLD, V::Float(p)) => Some(*p as i64),
                        _ => None,
                    })?;
                    Some(Tier {
                        points,
                        name: short(row)?,
                    })
                })
                .collect();
            tiers.sort_by_key(|t| t.points.abs());
            (!tiers.is_empty()).then_some(tiers)
        };
        let neutral = match field(NEUTRAL) {
            Some(V::Object(row)) => short(row)?,
            _ => return None,
        };
        Some(Tiers {
            light: side(LIGHT_TIERS)?,
            dark: side(DARK_TIERS)?,
            neutral,
            min: int(field(MIN))?,
            max: int(field(MAX))?,
        })
    }

    /// The install's tiers as this client reads them, for when the record
    /// cannot be read: 300, 2000, 4000, 6750 and 10000 points a side.
    pub fn swtor() -> Tiers {
        let side = |sign: i64, word: &str| {
            sim::progression::ALIGNMENT_THRESHOLDS
                .iter()
                .zip(["I", "II", "III", "IV", "V"])
                .map(|(p, rank)| Tier {
                    points: sign * p,
                    name: format!("{word} {rank}"),
                })
                .collect()
        };
        Tiers {
            light: side(1, "Light"),
            dark: side(-1, "Dark"),
            neutral: "Neutral".into(),
            min: -10000,
            max: 10000,
        }
    }

    /// Where `light` and `dark` points put a character.
    pub fn standing(&self, light: i64, dark: i64) -> Standing {
        let net = light - dark;
        let (tiers, sign) = if net >= 0 {
            (&self.light, 1)
        } else {
            (&self.dark, -1)
        };
        let reached = tiers
            .iter()
            .take_while(|t| net.abs() >= t.points.abs())
            .count();
        let next = tiers.get(reached).or(tiers.last()).map_or(0, |t| t.points);
        Standing {
            net,
            tier_id: sign * reached as i64,
            tier: match reached {
                0 => self.neutral.clone(),
                n => tiers[n - 1].name.clone(),
            },
            next,
        }
    }

    /// `getsAllAlignmentTiers`' answer: the range, then each tier's points
    /// and name from the dark end to the light end.
    pub fn answer(&self) -> Value {
        let mut out = vec![
            Value::Number(self.min as f64),
            Value::Number(self.max as f64),
        ];
        for t in self.dark.iter().rev().chain(&self.light) {
            out.push(Value::Number(t.points as f64));
            out.push(Value::String(t.name.clone()));
        }
        Value::List(out)
    }
}

/// SWTOR's tiers from the install, read once; [`Tiers::swtor`] when the
/// record or its names cannot be read.
pub(super) fn tiers(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> &'static Tiers {
    static TIERS: std::sync::OnceLock<Tiers> = std::sync::OnceLock::new();
    TIERS.get_or_init(|| {
        let names: std::collections::HashMap<u32, String> = install
            .read("/resources/en-us/str/gui/alignment.stb")
            .and_then(Result::ok)
            .and_then(|bytes| {
                fmt_swtor::stb::read(&bytes).ok().map(|entries| {
                    entries
                        .iter()
                        .map(|e| (e.id as u32, e.text.to_string()))
                        .collect()
                })
            })
            .unwrap_or_default();
        catalog
            .fields_by_name(install, RECORD)
            .ok()
            .and_then(|fields| Tiers::read(&fields, &|id| names.get(&id).cloned()))
            .unwrap_or_else(|| {
                eprintln!("alignment: {RECORD} not read; SWTOR's tiers as known");
                Tiers::swtor()
            })
    })
}

/// The `as.VariablesPlayer.alignmentData` fields the ring reads, for `light` and `dark`
/// points.
pub(super) fn player_fields(tiers: &Tiers, light: i64, dark: i64) -> Vec<(&'static str, Value)> {
    let s = tiers.standing(light, dark);
    let n = |v: i64| Value::Number(v as f64);
    vec![
        ("alignment", n(s.net)),
        ("alignmentLight", n(light)),
        ("alignmentDark", n(dark)),
        ("alignmentTierId", n(s.tier_id)),
        ("alignmentTier", Value::String(s.tier)),
        ("alignmentMax", n(s.next)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standing_follows_swtor_tiers() {
        let t = Tiers::swtor();
        let s = t.standing(0, 0);
        assert_eq!(
            (s.net, s.tier_id, s.tier.as_str(), s.next),
            (0, 0, "Neutral", 300)
        );
        let s = t.standing(450, 100);
        assert_eq!(
            (s.net, s.tier_id, s.tier.as_str(), s.next),
            (350, 1, "Light I", 2000)
        );
        let s = t.standing(0, 4000);
        assert_eq!(
            (s.tier_id, s.tier.as_str(), s.next),
            (-3, "Dark III", -6750)
        );
        let s = t.standing(12000, 0);
        assert_eq!((s.tier_id, s.tier.as_str(), s.next), (5, "Light V", 10000));
        let s = t.standing(0, 299);
        assert_eq!((s.tier_id, s.tier.as_str(), s.next), (0, "Neutral", -300));
    }

    #[test]
    fn answer_starts_with_the_range() {
        let Value::List(v) = Tiers::swtor().answer() else {
            panic!("not a list");
        };
        assert_eq!(v.len(), 2 + 20);
        assert_eq!(v[0], Value::Number(-10000.0));
        assert_eq!(v[1], Value::Number(10000.0));
        assert_eq!(v[3], Value::String("Dark V".into()));
    }

    #[test]
    fn alignment_tiers_match_sim_progression_ranks() {
        let t = Tiers::swtor();
        for (light, dark) in [
            (0, 0),
            (300, 0),
            (2000, 0),
            (4000, 0),
            (6750, 0),
            (10000, 0),
            (0, 300),
            (0, 2000),
            (0, 4000),
            (0, 6750),
            (0, 10000),
        ] {
            let s = t.standing(light, dark);
            let rank = sim::progression::alignment_rank(light, dark);
            assert_eq!(s.tier_id, rank.tier_id());
            assert_eq!(s.tier, rank.label());
        }
    }
}
