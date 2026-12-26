//! What giving a companion a gift is worth, from the game's own tables.
//!
//! A gift item has a type, a quality and a rank. The companion's row says how
//! it likes each type. Three small tables turn those into influence:
//! `itmGiftMultiplierQuality` gives a quality its points,
//! `itmGiftMultiplierCategoryInterest` says how much of them a liking earns,
//! and `itmGiftMultiplierDeltaRank` lowers that for a gift ranked below the
//! influence bracket the companion is in.
//!
//! How the tables combine is not in the install. It was worked out by the
//! swtor-dx12-emu project and is not checked against the live game [verify].

use crate::companions::{AffectionRankThreshold, Companion, rank_for_affection};
use fmt_swtor::gom::fields::Value;
use fmt_swtor::gom::known::ItemRecord;
use std::collections::BTreeMap;
use swtor_world::catalog::PrototypeSource;

const QUALITY_TABLE: &str = "itmGiftMultiplierQuality";
/// `itmGiftQualityMap`: item quality to points.
const QUALITY_MAP: u64 = 0x4000_0008_54bd_7f19;
const INTEREST_TABLE: &str = "itmGiftMultiplierCategoryInterest";
/// `itmGiftCategoryInterestMap`: a companion's liking to a multiplier.
const INTEREST_MAP: u64 = 0x4000_0008_54bd_7f1a;
const DELTA_RANK_TABLE: &str = "itmGiftMultiplierDeltaRank";
/// `itmGiftDeltaRankMap`: gift rank less influence bracket to a multiplier.
const DELTA_RANK_MAP: u64 = 0x4000_0008_54bd_7f1b;

/// What makes an item a gift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gift {
    pub kind: u64,
    pub rank: i64,
    pub quality: i64,
}

impl Gift {
    /// `None` for an item that is not a gift.
    pub fn from_item(item: &ItemRecord) -> Option<Self> {
        Some(Self {
            kind: u64::try_from(item.gift_type?).ok()?,
            // A record leaves out the first rank, its field's default.
            rank: item.gift_rank.unwrap_or(1),
            quality: item.base_quality?,
        })
    }
}

/// Why a companion takes no gift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiftRefusal {
    /// It has all the influence it can have.
    AtLimit,
    /// The gift would earn nothing.
    NoGain,
}

/// The game's three gift tables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GiftTables {
    pub quality: BTreeMap<i64, f64>,
    pub interest: BTreeMap<i64, f64>,
    pub delta_rank: BTreeMap<i64, f64>,
}

impl GiftTables {
    pub fn read(source: &dyn PrototypeSource) -> Result<Self, String> {
        let table = |name: &str, id: u64| -> Result<BTreeMap<i64, f64>, String> {
            let fields = source.find_fields_by_name(name, &[id])?;
            let Some(Value::Map(rows)) = fields.first().map(|f| &f.value) else {
                return Err(format!("{name} holds no map"));
            };
            Ok(rows
                .iter()
                .filter_map(|(key, value)| {
                    let (Value::Enum(key) | Value::Int(key)) = key else {
                        return None;
                    };
                    let value = match value {
                        Value::Float(x) => f64::from(*x),
                        Value::Int(x) => *x as f64,
                        _ => return None,
                    };
                    Some((*key, value))
                })
                .collect())
        };
        Ok(Self {
            quality: table(QUALITY_TABLE, QUALITY_MAP)?,
            interest: table(INTEREST_TABLE, INTEREST_MAP)?,
            delta_rank: table(DELTA_RANK_TABLE, DELTA_RANK_MAP)?,
        })
    }

    /// The influence `gift` earns with `companion`, which has `influence` of
    /// at most `limit`. Never more than reaches the limit.
    pub fn gain(
        &self,
        gift: Gift,
        companion: &Companion,
        romanced: bool,
        influence: i64,
        limit: i64,
        brackets: &[AffectionRankThreshold],
    ) -> Result<i64, GiftRefusal> {
        if influence >= limit {
            return Err(GiftRefusal::AtLimit);
        }
        let liking = companion.gift_interest(gift.kind, romanced);
        let below = gift.rank - i64::from(rank_for_affection(brackets, influence));
        let at = |table: &BTreeMap<i64, f64>, key: i64| table.get(&key).copied().unwrap_or(0.0);
        let points = at(&self.quality, gift.quality)
            * at(&self.interest, liking)
            * at(&self.delta_rank, below)
            * companion.affection_multiplier_per_mille as f64
            / 1_000.0;
        match (points.round() as i64).min(limit - influence) {
            gain if gain > 0 => Ok(gain),
            _ => Err(GiftRefusal::NoGain),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companions::ClassSource;
    use fmt_swtor::gom::fields::{Field, Fields};

    // Made-up numbers: the tables come from the install.
    struct Fixture;

    impl PrototypeSource for Fixture {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            let (id, rows): (u64, &[(i64, f32)]) = match name {
                QUALITY_TABLE => (QUALITY_MAP, &[(2, 100.0), (4, 400.0)]),
                INTEREST_TABLE => (INTEREST_MAP, &[(1, 0.0), (2, 0.5), (4, 2.0)]),
                DELTA_RANK_TABLE => (DELTA_RANK_MAP, &[(-1, 0.25), (0, 1.0), (1, 1.0)]),
                _ => return Err(name.into()),
            };
            let rows = rows
                .iter()
                .map(|&(k, v)| (Value::Int(k), Value::Float(v)))
                .collect();
            Ok(Fields {
                header_ids: vec![],
                class: 0,
                fields: vec![Field {
                    id,
                    kind: 0,
                    value: Value::Map(rows),
                }],
            })
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            Err(format!("{id:#x}"))
        }
    }

    fn companion() -> Companion {
        Companion {
            spec: 1,
            record: "npc.companion.test".into(),
            classes: vec![],
            class_source: ClassSource::None,
            display: None,
            short: None,
            contact: None,
            tank_spec: None,
            dps_spec: None,
            heal_spec: None,
            tank_stat_pkg: None,
            dps_stat_pkg: None,
            heal_stat_pkg: None,
            portrait: None,
            gender_male: false,
            can_sell_junk: true,
            affection_multiplier_per_mille: 1_000,
            // Loves type 2, dislikes type 3, and likes type 5 once romanced.
            gift_interest_unromanced: vec![(2, 4), (3, 1), (5, 1)],
            gift_interest_romanced: vec![(5, 2)],
        }
    }

    fn gain(gift: Gift, romanced: bool, influence: i64) -> Result<i64, GiftRefusal> {
        let brackets = [(1, -1000.0), (2, 3600.0), (3, 10_000.0)].map(|(rank, min_affection)| {
            AffectionRankThreshold {
                rank,
                min_affection,
            }
        });
        GiftTables::read(&Fixture).unwrap().gain(
            gift,
            &companion(),
            romanced,
            influence,
            20_000,
            &brackets,
        )
    }

    const LOVED: Gift = Gift {
        kind: 2,
        rank: 1,
        quality: 4,
    };

    #[test]
    fn a_gift_is_worth_its_quality_times_the_liking() {
        assert_eq!(gain(LOVED, false, 0), Ok(800));
        assert_eq!(
            gain(
                Gift {
                    quality: 2,
                    ..LOVED
                },
                false,
                0
            ),
            Ok(200)
        );
        // Disliked, or of a type the companion has no row for.
        for kind in [3, 9] {
            let gift = Gift { kind, ..LOVED };
            assert_eq!(gain(gift, false, 0), Err(GiftRefusal::NoGain));
        }
    }

    #[test]
    fn romance_changes_the_liking() {
        let gift = Gift { kind: 5, ..LOVED };
        assert_eq!(gain(gift, false, 0), Err(GiftRefusal::NoGain));
        assert_eq!(gain(gift, true, 0), Ok(200));
    }

    #[test]
    fn a_low_rank_gift_earns_less_at_high_influence() {
        assert_eq!(gain(LOVED, false, 3_599), Ok(800));
        assert_eq!(gain(LOVED, false, 3_600), Ok(200));
        assert_eq!(gain(LOVED, false, 10_000), Err(GiftRefusal::NoGain));
        assert_eq!(gain(Gift { rank: 3, ..LOVED }, false, 10_000), Ok(800));
    }

    #[test]
    fn influence_stops_at_the_limit() {
        let gift = Gift { rank: 3, ..LOVED };
        assert_eq!(gain(gift, false, 19_900), Ok(100));
        assert_eq!(gain(gift, false, 20_000), Err(GiftRefusal::AtLimit));
    }

    #[test]
    fn only_an_item_with_a_gift_type_is_a_gift() {
        let mut item = ItemRecord {
            base_quality: Some(4),
            ..Default::default()
        };
        assert_eq!(Gift::from_item(&item), None);
        item.gift_type = Some(2);
        assert_eq!(Gift::from_item(&item), Some(LOVED));
        item.gift_rank = Some(6);
        assert_eq!(Gift::from_item(&item).map(|g| g.rank), Some(6));
    }
}
