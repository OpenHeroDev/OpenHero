//! How far an enemy's or a companion's body reaches from its centre. The sim
//! measures every range from the edge of the larger of two bodies.
//!
//! An NPC's record names its body by the name of a body spec, such as `bmn`
//! or `rancor`, beside the size that the NPC is drawn at. The body specs hold
//! the radius (`fmt_swtor::gom::known::BodySpecTable`).

use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known::{self, BodySpecTable, SpeciesTable};
use std::sync::OnceLock;
use swtor_world::catalog::{InstallSource, PrototypeSource};

/// The list of an NPC record's looks. Each look names its body, its size, its
/// `npp.` record and its weapons.
const NPC_VISUAL_DATA: u64 = 0x4000_0008_2de6_de61;
/// The name of the body spec in one look.
const VISUAL_DATA_BODY: u64 = 0x4000_0008_2de6_de58;

/// The tables that a body's radius comes from.
#[derive(Default)]
struct BodySizes {
    specs: BodySpecTable,
    species: SpeciesTable,
}

/// The tables, once an install gave them.
static BODY_SIZES: OnceLock<BodySizes> = OnceLock::new();

/// The radius of the body of the NPC whose record is `record`, in cm. A body
/// that no spec gives a radius has the usual one.
pub fn body_radius_cm(source: &InstallSource, record: &Fields) -> i32 {
    let sizes = match BODY_SIZES.get() {
        Some(sizes) => sizes,
        None => {
            let Ok(specs) = source.fields_by_name(known::CHR_SPEC_PROTOTYPE) else {
                return sim::DEFAULT_BODY_RADIUS_CM;
            };
            let species = source
                .fields_by_name(known::CHR_SPECIES_SCALE_PROTOTYPE)
                .map(|fields| SpeciesTable::from_fields(&fields))
                .unwrap_or_default();
            BODY_SIZES.get_or_init(|| BodySizes {
                specs: BodySpecTable::from_fields(&specs),
                species,
            })
        }
    };
    sizes
        .radius_cm(record)
        .unwrap_or(sim::DEFAULT_BODY_RADIUS_CM)
}

impl BodySizes {
    fn radius_cm(&self, record: &Fields) -> Option<i32> {
        // The first look is the one that the body is drawn with.
        let look = record.fields.iter().find_map(|f| match &f.value {
            Value::List(looks) if f.id == NPC_VISUAL_DATA => {
                looks.iter().find_map(|look| match look {
                    Value::Object(fields) if body_name(fields).is_some() => Some(fields),
                    _ => None,
                })
            }
            _ => None,
        })?;
        let spec = self.specs.by_name(body_name(look)?)?;
        let own = |id: u64| {
            look.iter()
                .chain(&record.fields)
                .find(|f| f.id == id)
                .map(|f| &f.value)
        };
        let scale = match own(known::NPC_SCALE_ADJUSTMENT) {
            Some(Value::Float(scale)) if *scale > 0.0 => *scale,
            _ => 1.0,
        };
        let species = match own(known::NPC_SPECIE_SCALE) {
            Some(Value::Int(id) | Value::Enum(id)) => {
                self.species.by_id(*id).map_or(1.0, |entry| entry.scale)
            }
            _ => 1.0,
        };
        spec.radius_cm(scale * species)
    }
}

fn body_name(look: &[Field]) -> Option<&str> {
    look.iter().find_map(|f| match &f.value {
        Value::Str(name) if f.id == VISUAL_DATA_BODY => Some(name.as_str()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::known::{BodySpec, SpeciesEntry};

    fn record(fields: Vec<Field>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields,
        }
    }

    fn field(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    #[test]
    fn a_body_has_its_specs_radius_at_the_size_of_the_npc() {
        let spec = |id, name: &str, metres| BodySpec {
            id,
            name: name.into(),
            melee_distance_metres: Some(metres),
        };
        let sizes = BodySizes {
            specs: BodySpecTable {
                entries: vec![spec(1, "bmn", 1.0), spec(2, "rancor", 7.0)],
            },
            species: SpeciesTable {
                entries: vec![SpeciesEntry {
                    id: 5,
                    name: "small".into(),
                    scale: 0.5,
                }],
            },
        };
        let look = |body: &str, scale: f32| {
            Value::Object(vec![
                field(VISUAL_DATA_BODY, Value::Str(body.into())),
                field(known::NPC_SCALE_ADJUSTMENT, Value::Float(scale)),
            ])
        };
        let looks = |looks| field(NPC_VISUAL_DATA, Value::List(looks));
        let of = |fields| sizes.radius_cm(&record(fields));
        assert_eq!(of(vec![looks(vec![look("Rancor", 1.2)])]), Some(840));
        // The first look counts.
        let two = vec![look("bmn", 0.9), look("rancor", 1.0)];
        assert_eq!(of(vec![looks(two)]), Some(90));
        // A species has a size of its own.
        let small = field(known::NPC_SPECIE_SCALE, Value::Int(5));
        assert_eq!(of(vec![looks(vec![look("rancor", 1.0)]), small]), Some(350));
        assert_eq!(of(vec![looks(vec![look("nobody", 1.0)])]), None);
        assert_eq!(of(vec![]), None);
    }
}
