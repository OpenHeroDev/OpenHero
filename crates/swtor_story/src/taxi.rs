//! An area's taxi network, as the game's own data lays it out.
//!
//! Each taxi pad is a map note (`mapnotes.not`) whose template is a
//! `mpn.….taxi.*` record. That record names its pad's terminal, a `tax.*`
//! record, and the terminal lists its routes: the terminal each leads to,
//! the fare, and the area path (`pth.….taxi.*` in `area.dat`) the speeder
//! flies, possibly backwards.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::TaxiRecord;

use swtor_world::catalog::{PrototypeCatalog, as_id, field};

/// A map note template's terminal (`mpn.….taxi.jeditemple` names
/// `tax.tython.poi_jedi_temple`).
const MPN_TAXI: u64 = 0x4000_0030_6768_8080;

/// A terminal's vehicle: a key of `spnVehicleProtoData`.
const TAX_VEHICLE: u64 = 0x4000_001c_c29b_7480;
/// A vehicle's name (`veh.taxi.speeder_bike`) and its appearance: a key of
/// `vehAppearanceProtoData`.
const VEH_NAME: u64 = 0x4000_000b_7f53_df1e;
const VEH_APPEARANCE: u64 = 0x4000_0007_ca75_b6c0;
/// An appearance's model (a `.mag` spec or a `.gr2`) and the clips its
/// rider plays getting on, riding and getting off.
const APP_MODEL: u64 = 0x4000_000a_246c_3181;
const APP_SCALE: u64 = 0x4000_000a_2bc8_a757;
const APP_ENTER: u64 = 0x4000_000a_2bc8_a758;
const APP_RIDE: u64 = 0x4000_000a_2bc8_a759;
const APP_EXIT: u64 = 0x4000_000a_2bc8_a75b;

/// What a terminal's taxi is: its model and its rider's clips, as the
/// game's vehicle tables give them. On Tython the Jedi Retreat's is the
/// air speeder and the rest are speeder bikes.
#[derive(Debug, Clone, PartialEq)]
pub struct Vehicle {
    /// `veh.taxi.speeder_bike`.
    pub name: String,
    /// The model's install path (`/resources/art/dynamic/mag/model/….gr2`).
    pub model: String,
    /// Clip names, without the `_1` a body's folder may add.
    pub enter: Option<String>,
    pub ride: Option<String>,
    pub exit: Option<String>,
    /// How many times its own size the model is drawn (a thranta is 4.25).
    pub scale: f32,
    /// The skeleton the model hangs on and the idle clip that holds it, as
    /// install paths, when its spec names them. The idle clip is what puts
    /// the air speeder's seat under its rider.
    pub skeleton: Option<String>,
    pub idle: Option<String>,
    /// The animation network that names the idle clip's bones.
    pub network: Option<String>,
}

/// One taxi terminal: where its pad's map note is, what it is called, and
/// where it flies.
#[derive(Debug, Clone, PartialEq)]
pub struct Terminal {
    /// The `tax.*` record's id.
    pub id: u64,
    /// The `tax.*` record's name (`tax.tython.poi_jedi_temple`).
    pub record: String,
    /// What the game calls it (`Jedi Temple`).
    pub name: String,
    /// The pad's map note, in the area's own units (a tenth of a metre).
    pub at: [f32; 3],
    pub routes: Vec<Route>,
    /// The area path a taxi lands along here (`pth.….taxi.arrival_*`).
    pub arrival: Option<String>,
    /// The taxi that leaves from here.
    pub vehicle: Option<Vehicle>,
}

/// One flight from a terminal.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// The terminal it lands at.
    pub to: u64,
    /// The fare, in credits.
    pub cost: i64,
    /// The area path the speeder flies (`pth.….taxi.*`).
    pub path: Option<String>,
    /// Whether the path is flown from its end to its start.
    pub reversed: bool,
}

/// The area's taxi terminals, each once, in map note order. An area with no
/// taxi pads has none.
pub fn terminals(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    area_id: &str,
) -> Vec<Terminal> {
    let path = format!("{}/mapnotes.not", swtor_world::areas::area_folder(area_id));
    let Some(Ok(bytes)) = install.read(&path) else {
        return Vec::new();
    };
    let Ok(notes) = fmt_swtor::mapnotes::read(&bytes) else {
        return Vec::new();
    };
    // A terminal's name is an id in `str.tax.terminals` ("Jedi Temple
    // Speeder").
    let names = install
        .read(&fmt_swtor::stb::path("en-us", "tax.terminals"))
        .and_then(Result::ok);
    let entries = names
        .as_deref()
        .and_then(|bytes| fmt_swtor::stb::read(bytes).ok())
        .unwrap_or_default();
    let mut out: Vec<Terminal> = Vec::new();
    let vehicles = catalog.fields_by_name(install, "spnVehicleProtoData").ok();
    let looks = catalog
        .fields_by_name(install, "vehAppearanceProtoData")
        .ok();
    let mut known: HashMap<i64, Option<Vehicle>> = HashMap::new();
    for note in &notes {
        let (Some(at), Some(template)) = (note.position, note.template_fqn.as_deref()) else {
            continue;
        };
        let Some(mpn) = template_record(template) else {
            continue;
        };
        let Ok(fields) = catalog.fields_by_name(install, &mpn) else {
            continue;
        };
        let Some(id) = field(&fields, MPN_TAXI).and_then(as_id) else {
            continue;
        };
        if out.iter().any(|t| t.id == id) {
            continue;
        }
        let Ok((record, tax_fields)) = catalog.fields_and_name_by_id(install, id) else {
            continue;
        };
        let tax = TaxiRecord::from_fields(&tax_fields);
        let name = tax
            .name_id
            .and_then(|n| u64::try_from(n).ok())
            .and_then(|id| {
                fmt_swtor::stb::exact(&entries, id)
                    .first()
                    .map(|e| e.text.trim().to_string())
            })
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| words(&record));
        let vehicle = match field(&tax_fields, TAX_VEHICLE) {
            Some(Value::Int(key)) => known
                .entry(*key)
                .or_insert_with(|| vehicle(install, vehicles.as_ref()?, looks.as_ref()?, *key))
                .clone(),
            _ => None,
        };
        out.push(Terminal {
            id,
            record,
            name,
            at,
            vehicle,
            arrival: tax.arrival_point.clone(),
            routes: tax
                .routes
                .iter()
                .filter_map(|r| {
                    Some(Route {
                        to: r.destination_id?,
                        cost: r.cost.unwrap_or(0),
                        path: r.path_fqn.clone(),
                        reversed: r.reversed,
                    })
                })
                .collect(),
        });
    }
    out
}

/// The entry under `key` in a table record: its maps are keyed by signed
/// ids.
fn table_entry(table: &Fields, key: i64) -> Option<&[fmt_swtor::gom::fields::Field]> {
    table.fields.iter().find_map(|f| match &f.value {
        Value::Map(entries) => entries.iter().find_map(|(k, v)| match (k, v) {
            (Value::Int(k), Value::Object(fields)) if *k == key => Some(fields.as_slice()),
            _ => None,
        }),
        _ => None,
    })
}

fn text_of(fields: &[fmt_swtor::gom::fields::Field], id: u64) -> Option<String> {
    fields
        .iter()
        .find(|f| f.id == id)
        .and_then(|f| match &f.value {
            Value::Str(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            _ => None,
        })
}

/// A vehicle by its `spnVehicleProtoData` key, through its appearance to
/// its model and rider clips.
pub fn vehicle(
    install: &tor_vfs::Install,
    vehicles: &Fields,
    looks: &Fields,
    key: i64,
) -> Option<Vehicle> {
    let veh = table_entry(vehicles, key)?;
    let name = text_of(veh, VEH_NAME).unwrap_or_default();
    let look = veh
        .iter()
        .find(|f| f.id == VEH_APPEARANCE)
        .and_then(|f| match f.value {
            Value::Int(k) => Some(k),
            _ => None,
        })?;
    let look = table_entry(looks, look)?;
    let drawn = drawn_model(install, &text_of(look, APP_MODEL)?)?;
    let scale = look
        .iter()
        .find(|f| f.id == APP_SCALE)
        .and_then(|f| match f.value {
            Value::Float(s) if s > 0.0 => Some(s),
            _ => None,
        })
        .unwrap_or(1.0);
    Some(Vehicle {
        name,
        model: drawn.model,
        scale,
        skeleton: drawn.skeleton,
        idle: drawn.idle,
        network: drawn.network,
        enter: text_of(look, APP_ENTER),
        ride: text_of(look, APP_RIDE),
        exit: text_of(look, APP_EXIT),
    })
}

/// What an appearance's model is drawn from, as install paths.
struct Drawn {
    model: String,
    skeleton: Option<String>,
    idle: Option<String>,
    network: Option<String>,
}

/// An appearance's model: a `.gr2` as it is, and a `.mag` spec by the mesh
/// it names (`Mesh=art\dynamic\mag\model\….gr2`). A spec also names its
/// skeleton, through a `.dyc` file beside it (`Model=taxi.dyc`), and the
/// folder of its clips (`AnimNetworkFolder=anim\placeable\taxi\`) with the
/// name of the network there (`AnimNetworkPrefix=spacevehicle_idleonly`).
fn drawn_model(install: &tor_vfs::Install, named: &str) -> Option<Drawn> {
    let path = |p: &str| {
        let p = p.trim().replace('\\', "/").to_ascii_lowercase();
        let p = p.trim_start_matches('/');
        if p.starts_with("resources/") {
            format!("/{p}")
        } else {
            format!("/resources/{p}")
        }
    };
    let file = path(named);
    if file.ends_with(".gr2") {
        return Some(Drawn {
            model: file,
            skeleton: None,
            idle: None,
            network: None,
        });
    }
    let text = |file: &str| {
        let bytes = install.read(file)?.ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };
    let value = |text: &str, key: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(key)?.trim().strip_prefix('='))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let spec = text(&file)?;
    let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
    let skeleton = value(&spec, "Model")
        .and_then(|dyc| text(&format!("{folder}/{}", dyc.to_ascii_lowercase())))
        .and_then(|dyc| value(&dyc, "Skeleton"))
        .map(|gr2| format!("{folder}/{}", gr2.to_ascii_lowercase()));
    let clips =
        value(&spec, "AnimNetworkFolder").map(|dir| path(&dir).trim_end_matches('/').to_string());
    let idle = clips.as_ref().map(|dir| format!("{dir}/idle.jba"));
    let network = clips
        .zip(value(&spec, "AnimNetworkPrefix"))
        .map(|(dir, prefix)| format!("{dir}/{}.mph", prefix.to_ascii_lowercase()));
    Some(Drawn {
        model: path(&value(&spec, "Mesh")?),
        skeleton,
        idle,
        network,
    })
}

/// The `mpn.*` record a map note's template file names:
/// `\server\mpn\location\tython\taxi\jeditemple.mpn` is
/// `mpn.location.tython.taxi.jeditemple`. Only taxi templates.
fn template_record(template: &str) -> Option<String> {
    let path = template.replace('\\', "/").to_ascii_lowercase();
    let rest = path.trim_start_matches('/').strip_prefix("server/mpn/")?;
    let stem = rest.strip_suffix(".mpn")?;
    if !stem.split('/').any(|part| part == "taxi") {
        return None;
    }
    Some(format!("mpn.{}", stem.replace('/', ".")))
}

/// A record name's last word as words: `poi_jedi_temple` is `Jedi Temple`.
fn words(record: &str) -> String {
    let last = record.rsplit('.').next().unwrap_or(record);
    last.split('_')
        .filter(|w| !w.is_empty() && !w.starts_with("poi"))
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The terminals a flight from `from` to `to` lands at on the way, both
/// ends included: the fewest legs, then the lowest fare. `None` when the
/// network does not join them.
pub fn route(terminals: &[Terminal], from: u64, to: u64) -> Option<Vec<u64>> {
    let by_id: HashMap<u64, &Terminal> = terminals.iter().map(|t| (t.id, t)).collect();
    by_id.get(&from)?;
    // Breadth first, the cheaper leg kept on a tie.
    let mut best: HashMap<u64, (usize, i64, u64)> = HashMap::new();
    best.insert(from, (0, 0, from));
    let mut frontier = vec![from];
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for at in frontier {
            let (legs, fare, _) = best[&at];
            let Some(t) = by_id.get(&at) else { continue };
            for r in &t.routes {
                let cand = (legs + 1, fare + r.cost, at);
                let better = match best.get(&r.to) {
                    None => true,
                    Some(old) => (cand.0, cand.1) < (old.0, old.1),
                };
                if better {
                    best.insert(r.to, cand);
                    next.push(r.to);
                }
            }
        }
        frontier = next;
    }
    best.get(&to)?;
    let mut out = vec![to];
    let mut at = to;
    while at != from {
        at = best[&at].2;
        out.push(at);
    }
    out.reverse();
    Some(out)
}

/// The fare from `from` to `to` along [`route`].
pub fn fare(terminals: &[Terminal], legs: &[u64]) -> i64 {
    legs.windows(2)
        .map(|w| {
            terminals
                .iter()
                .find(|t| t.id == w[0])
                .and_then(|t| t.routes.iter().find(|r| r.to == w[1]))
                .map_or(0, |r| r.cost)
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: u64, routes: &[(u64, i64)]) -> Terminal {
        Terminal {
            id,
            record: format!("tax.test.poi_{id}"),
            name: String::new(),
            at: [0.0; 3],
            arrival: None,
            vehicle: None,
            routes: routes
                .iter()
                .map(|&(to, cost)| Route {
                    to,
                    cost,
                    path: None,
                    reversed: false,
                })
                .collect(),
        }
    }

    #[test]
    fn a_template_names_its_record() {
        assert_eq!(
            template_record(r"\server\mpn\location\tython\taxi\jeditemple.mpn").as_deref(),
            Some("mpn.location.tython.taxi.jeditemple")
        );
        assert_eq!(
            template_record(r"\server\mpn\location\tython\world\x.mpn"),
            None
        );
        assert_eq!(
            words("tax.tython.poi05_kalikori_village"),
            "Kalikori Village"
        );
    }

    #[test]
    fn a_route_takes_the_fewest_legs_then_the_lowest_fare() {
        let net = vec![
            t(1, &[(2, 10), (3, 5)]),
            t(2, &[(4, 10)]),
            t(3, &[(4, 1)]),
            t(4, &[]),
        ];
        assert_eq!(route(&net, 1, 4), Some(vec![1, 3, 4]));
        assert_eq!(fare(&net, &[1, 3, 4]), 6);
        assert_eq!(route(&net, 4, 1), None);
        assert_eq!(route(&net, 1, 1), Some(vec![1]));
    }
}
