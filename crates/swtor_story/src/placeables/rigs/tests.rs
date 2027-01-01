use super::*;
use crate::placeables::{
    DYN_COLLIDABLE, DYN_OBJECT_LIST, DYN_VISUAL, PLC_DISTURBED_STATE, PLC_MODEL, PLC_START_STATE,
    VisualRole, placeable_meta, role_visuals_for_placeable,
};
use fmt_swtor::gom::fields::{Field, Fields};
use fmt_swtor::gr2::{Bone, Kind, Mesh, Piece, Vertex};
use swtor_world::catalog::PrototypeSource;

const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn text(value: &str) -> Value {
    Value::Str(value.into())
}

fn object(pairs: Vec<(u64, Value)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(id, value)| Field { id, kind: 0, value })
            .collect(),
    )
}

fn fields(pairs: Vec<(u64, Value)>) -> Fields {
    let Value::Object(fields) = object(pairs) else {
        unreachable!()
    };
    Fields {
        header_ids: Vec::new(),
        class: 0,
        fields,
    }
}

/// A rig's row, with the number and the request of each of its states.
fn row(states: &[(&str, Option<i64>, Option<&str>)]) -> Value {
    let entries = states
        .iter()
        .map(|(name, flags, request)| {
            let mut entry = Vec::new();
            if let Some(flags) = flags {
                entry.push((STATE_FLAGS, Value::Int(*flags)));
            }
            if let Some(request) = request {
                entry.push((STATE_REQUEST, text(request)));
            }
            (text(name), object(entry))
        })
        .collect();
    object(vec![
        (DYN_VISUAL, text("/art/dynamic/spec/thing.mag")),
        (DYN_COLLIDABLE, Value::Bool(true)),
        (DYN_OBJECT_STATES, Value::Map(entries)),
    ])
}

fn names(poses: &[RigPose]) -> Vec<&str> {
    poses.iter().map(|p| p.pose.as_str()).collect()
}

#[test]
fn a_rig_is_seen_only_where_its_number_says_so() {
    // The ship outside the bridge: it hovers, or it is gone. A state that
    // only names an action is a hidden one.
    let ship = poses(&row(&[
        ("Arrived", Some(1), Some("SnapHover")),
        ("Departed", None, Some("SnapHidden")),
        ("Idle_Hidden", None, Some("SnapHover")),
    ]));
    assert_eq!(names(&ship), ["snaphover"]);
    assert_eq!(ship[0].states.get("arrived"), Some(&true));
    assert_eq!(ship[0].states.get("departed"), Some(&false));
    assert_eq!(ship[0].states.get("idle_hidden"), Some(&false));
    assert!(!ship[0].solid);
    // A visible state whose action hides the rig does not show it.
    assert!(poses(&row(&[("Gone", Some(1), Some("SnapHidden"))])).is_empty());
}

#[test]
fn a_door_has_a_closed_and_an_open_pose() {
    let door = poses(&row(&[
        ("Closed", Some(3), Some("SnapClose")),
        ("Locked", Some(3), Some("close")),
        ("Open", Some(1), Some("snap_open")),
        ("Off", Some(1), None),
    ]));
    assert_eq!(names(&door), [CLOSED, OPEN]);
    assert!(door[0].solid && !door[1].solid);
    let closed: Vec<bool> = ["closed", "locked", "open", "off"]
        .iter()
        .map(|state| door[0].states[*state])
        .collect();
    assert_eq!(closed, [true, true, false, true]);
}

struct Records(HashMap<String, Fields>);

impl PrototypeSource for Records {
    fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
        self.0
            .get(name)
            .cloned()
            .ok_or_else(|| format!("missing {name}"))
    }

    fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
        Err(format!("missing id {id:#x}"))
    }
}

/// A record whose model has the one rig `row`. It starts in `start`, and using
/// it opens it.
fn placeable(row: Value, start: &str) -> (Records, Fields) {
    let dynamic = fields(vec![(DYN_OBJECT_LIST, Value::List(vec![row]))]);
    let plc = fields(vec![
        (PLC_MODEL, text("dyn.test.thing")),
        (PLC_START_STATE, text(start)),
        (PLC_DISTURBED_STATE, text("Open")),
    ]);
    (
        Records(HashMap::from([("dyn.test.thing".to_string(), dynamic)])),
        plc,
    )
}

#[test]
fn a_doors_poses_take_turns_and_only_the_closed_one_blocks() {
    let (source, plc) = placeable(
        row(&[
            ("Closed", Some(3), Some("SnapClose")),
            ("Open", Some(1), Some("SnapOpen")),
        ]),
        "Closed",
    );
    let (pieces, closed, _) =
        role_visuals_for_placeable(&source, "plc.generic.door.large", &plc).unwrap();
    assert!(closed);
    let seen: Vec<_> = pieces
        .iter()
        .map(|p| (p.pose.as_deref(), p.role, p.shown, p.solid))
        .collect();
    assert_eq!(
        seen,
        [
            (Some(CLOSED), VisualRole::ClosedOnly, true, true),
            (Some(OPEN), VisualRole::OpenOnly, false, false),
        ]
    );
    // The piece's name leads back to its states and to its row.
    let meta = placeable_meta(&source, &plc);
    assert!(meta.has_rig());
    assert!(meta.shows_piece(&pieces[0].piece, Some("Closed")));
    assert!(!meta.shows_piece(&pieces[1].piece, Some("Closed")));
    assert!(meta.shows_piece(&pieces[1].piece, Some("Open")));
    assert_eq!(row_name(&pieces[1].piece), "/art/dynamic/spec/thing.mag");
    assert_eq!(row_name("/art/a@b.gr2"), "/art/a@b.gr2");
}

#[test]
fn a_hidden_ship_is_kept_for_the_state_that_brings_it_in() {
    let (source, plc) = placeable(
        row(&[
            ("Arrived", Some(1), Some("SnapHover")),
            ("Departed", None, Some("SnapHidden")),
        ]),
        "Departed",
    );
    let (pieces, ..) = role_visuals_for_placeable(&source, "plc.test.ship", &plc).unwrap();
    assert_eq!(pieces.len(), 1);
    assert!(!pieces[0].shown && pieces[0].changes);
    let meta = placeable_meta(&source, &plc);
    assert!(meta.shows_piece(&pieces[0].piece, Some("Arrived")));
    assert!(!meta.shows_piece(&pieces[0].piece, Some("Departed")));
}

const TABLE: &str = "<?xml version=\"1.0\"?>
<aam>
  <inputs>
    <input name=\"State\"><value name=\"Closed\" /><value name=\"Opened\" /></input>
  </inputs>
  <actions>
    <action name=\"SnapClose\"><in name=\"State\" value=\"Closed\" /></action>
    <action name=\"SnapOpen\"><in name=\"State\" value=\"Opened\" /></action>
    <action name=\"SnapLanded\"><in name=\"idleState\" value=\"Landed\" /></action>
    <action name=\"SnapHidden\"><in name=\"idleState\" value=\"Hidden\" /></action>
  </actions>
</aam>";

#[test]
fn an_action_leads_to_the_clip_the_rig_rests_in() {
    let table = aam::read(TABLE.as_bytes()).unwrap();
    let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let states = list(&["Closed|idle_close", "Opened|idle_open"]);
    let clips = list(&[
        "close",
        "idle_close",
        "idle_open",
        "mv_fly_out_high",
        "mv_landed_idle",
        "open",
    ]);
    let rests = |pose: &str| match resting(pose, &table, &states, &clips) {
        Rest::Clip { name, at_end } => (name, at_end),
        other => (format!("{other:?}"), false),
    };
    assert_eq!(rests(CLOSED), ("idle_close".into(), false));
    assert_eq!(rests(OPEN), ("idle_open".into(), false));
    assert_eq!(rests("snaplanded"), ("mv_landed_idle".into(), false));
    assert_eq!(rests("snaphidden").0, "Hidden");
    // A state without an action goes by the clip of its own name, and the
    // rig stays where that clip leaves it.
    assert_eq!(
        rests("state:fly_out_high"),
        ("mv_fly_out_high".into(), true)
    );
    // One no clip is named after stands as the network does at first.
    assert_eq!(rests("state:on"), ("idle_close".into(), false));
    assert_eq!(
        resting("state:on", &ActionTable::default(), &[], &[]),
        Rest::NoClip
    );
}

#[test]
fn a_rig_rests_where_its_movement_ends() {
    let table = aam::read(
        b"<aam><inputs><input name=\"State\"><value name=\"Initial\" /><value name=\"Action2\" />\
          </input></inputs><actions>\
          <action name=\"SnapToIdle2\"><in name=\"State\" value=\"Action2\" /></action>\
          <action name=\"Reset\"><in name=\"State\" value=\"Initial\" /></action>\
          </actions></aam>",
    )
    .unwrap();
    let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let states = list(&["Initial|idle", "Action2|action_2", "Idle2|action_idle_2"]);
    let clips = list(&["idle", "action_2", "action_idle_2"]);
    let rest = |pose: &str| resting(pose, &table, &states, &clips);
    let start = |name: &str| Rest::Clip {
        name: name.into(),
        at_end: false,
    };
    assert_eq!(rest("snaptoidle2"), start("action_idle_2"));
    assert_eq!(rest("reset"), start("idle"));
}

/// A mesh of one triangle that hangs from `Bip01`, and its skeleton, whose
/// rest pose turns that bone by half a turn.
fn turned_rig() -> (Model, Model) {
    let vertex = |position: [f32; 3]| Vertex {
        position,
        normal: [0.0, 0.0, 1.0],
        tangent: [1.0, 0.0, 0.0, -1.0],
        weights: [1.0, 0.0, 0.0, 0.0],
        ..Vertex::default()
    };
    let part = |kind, meshes, skeleton| Model {
        kind,
        bounds: Bounds::default(),
        meshes,
        materials: Vec::new(),
        skeleton,
        attachments: Vec::new(),
    };
    let mesh = Mesh {
        name: "hull".into(),
        vertex_size: 44,
        vertices: vec![
            vertex([1.0, 0.0, 0.0]),
            vertex([1.0, 2.0, 0.0]),
            vertex([1.0, 0.0, 3.0]),
        ],
        indices: vec![0, 1, 2],
        pieces: vec![Piece {
            first_face: 0,
            faces: 1,
            material: None,
            bounds: Bounds::default(),
        }],
        bones: vec![jba::ROOT.into()],
    };
    let bone = Bone {
        name: jba::ROOT.into(),
        parent: None,
        local: HALF_TURN_Y,
        inverse_bind: IDENTITY,
    };
    (
        part(Kind::Model, vec![mesh], Vec::new()),
        part(Kind::Skeleton, Vec::new(), vec![bone]),
    )
}

#[test]
fn a_rig_at_rest_is_half_a_turn_from_its_stored_mesh() {
    let (model, skeleton) = turned_rig();
    let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
    let out = posed(&model, Some(&skeleton), &|bone| {
        (bone == jba::ROOT).then_some((Quat::IDENTITY, V3::ZERO))
    });
    let mesh = &out.meshes[0];
    assert!(near(mesh.vertices[2].position, [-1.0, 0.0, -3.0]));
    assert!(near(mesh.vertices[0].normal, [0.0, 0.0, -1.0]));
    assert_eq!(mesh.vertices[0].tangent, [-1.0, 0.0, 0.0, -1.0]);
    assert!(mesh.bones.is_empty());
    for bounds in [out.bounds, mesh.pieces[0].bounds] {
        assert!(near(bounds.min, [-1.0, 0.0, -3.0]), "{bounds:?}");
        assert!(near(bounds.max, [-1.0, 2.0, 0.0]), "{bounds:?}");
    }
    // In the skeleton's own rest pose the mesh is as it is stored.
    let rest = posed(&model, Some(&skeleton), &|_| None);
    assert!(near(rest.meshes[0].vertices[2].position, [1.0, 0.0, 3.0]));
}

#[test]
fn the_networks_name_for_the_root_turns_the_rig() {
    let (model, skeleton) = turned_rig();
    let still = (Quat::IDENTITY, V3::ZERO);
    let keys = bone_keys([("Master", still), (jba::FILE_ROOT, still), ("Root", still)].into_iter());
    assert!(keys.contains_key(jba::ROOT));
    assert!(!keys.contains_key(jba::FILE_ROOT));
    let out = posed(&model, Some(&skeleton), &|bone| keys.get(bone).copied());
    let tip = out.meshes[0].vertices[2].position;
    assert!(
        (tip[0] + 1.0).abs() < 1e-5 && (tip[2] + 3.0).abs() < 1e-5,
        "{tip:?}"
    );
}

/// Rigs of the game's data, each read and posed as an area does it.
#[test]
fn real_rigs_rest_in_the_poses_their_records_ask_for() {
    let Some(install) =
        tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
    else {
        eprintln!("skipped: no game install");
        return;
    };
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let mut rigs = Rigs::default();
    let mut pieces_of = |record: &str| {
        let plc = source.fields_by_name(record).expect(record);
        let meta = placeable_meta(&source, &plc);
        let (pieces, ..) = role_visuals_for_placeable(&source, record, &plc).expect(record);
        let rigs: Vec<_> = pieces
            .into_iter()
            .filter_map(|piece| {
                let pose = piece.pose.clone()?;
                let made = rigs
                    .model(&install, &piece.visual.path, &pose)
                    .expect(record);
                Some((piece, made))
            })
            .collect();
        (meta, rigs)
    };

    // The cruiser outside the Esseles's bridge.
    let (meta, ship) = pieces_of(
        "plc.location.flashpoint.republic.act_one.capital.event.rep_bridge.emperors_glory",
    );
    let shown = |state: &str| {
        ship.iter()
            .filter(|(piece, _)| meta.shows_piece(&piece.piece, Some(state)))
            .collect::<Vec<_>>()
    };
    assert!(shown("Departed").is_empty());
    let arrived = shown("Arrived");
    assert_eq!(arrived.len(), 1);
    let (piece, made) = arrived[0];
    assert_eq!(piece.visual.scale, [20.0; 3]);
    let (path, model) = made.as_ref().expect("the ship is in sight");
    assert!(path.ends_with("mag_shipimpdestroyer_main.gr2"), "{path}");
    assert!(!model.materials.is_empty());
    let size = [0, 1, 2].map(|i| model.bounds.max[i] - model.bounds.min[i]);
    assert!(size.iter().all(|s| s.is_finite() && *s > 0.0), "{size:?}");
    // Its long bow points away from the spawner's front, so the hull passes
    // the whole window of the bridge.
    assert!(model.bounds.min[2] < -20.0, "{:?}", model.bounds);
    assert!(model.bounds.max[2] < 10.0, "{:?}", model.bounds);

    // The closed leaves of the Esseles's lifts curve out of the cabin. They are
    // stored on the other side of the spawner.
    let (_, door) = pieces_of("plc.generic.door.repship_elevatordoor_basic");
    let (_, closed) = door
        .iter()
        .find(|(piece, _)| piece.pose.as_deref() == Some(CLOSED))
        .expect("the door has a closed pose");
    let (_, model) = closed.as_ref().expect("the door is in sight");
    assert!(model.bounds.min[2] > -0.05, "{:?}", model.bounds);
    assert!(model.bounds.max[2] > 0.1, "{:?}", model.bounds);

    // The Imperial boarding pod. Its hatch is shut until the pod opens.
    let (meta, pod) =
        pieces_of("plc.location.flashpoint.imperial.act_one.capital.event.portwing.attack_pod");
    let hatch = |state: &str| {
        let shown: Vec<_> = pod
            .iter()
            .filter(|(piece, _)| meta.shows_piece(&piece.piece, Some(state)))
            .collect();
        assert_eq!(shown.len(), 1, "{state}");
        let (_, model) = shown[0].1.as_ref().expect("the pod is in sight");
        let places = model.meshes.iter().flat_map(|mesh| &mesh.vertices);
        places.map(|v| v.position).collect::<Vec<_>>()
    };
    let (crashed, open) = (hatch("Crash"), hatch("Open"));
    assert_eq!(crashed.len(), open.len());
    let moved = crashed
        .iter()
        .zip(&open)
        .filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| (a - b).abs() > 0.01))
        .count();
    assert!(moved > 0, "nothing about the pod opens");
}
