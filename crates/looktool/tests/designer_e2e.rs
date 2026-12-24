//! Black-box acceptance and end-to-end verification tests for `looktool`.
//!
//! Pure-Rust and headless rendering tests always execute without game files.
//! Offline archive tests resolve `$OPENHERO_GAME_DIR` or the default Steam
//! install directory via `tor_vfs::Install::open`, and skip cleanly with a
//! diagnostic message only when no SWTOR install directory is present.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use fmt_swtor::appearance::{Record, Slot as LookSlot, parse as parse_look};
use fmt_swtor::gr2::{Bone, Bounds, Kind, Model};
use looktool::anim::CharacterRigPlayer;
use looktool::designer_state::{BasePreset, DesignerState, PreviewOverride};
use looktool::gl::{CameraPreset, Preview, camera_to_coords, coords_to_camera};
use looktool::scene::{
    self, DesignerMaterial, DesignerScene, DesignerShaderKind, PaletteParams, SaberBladeSpec,
    SkinnedMeshData, SkinnedPiece, WeaponAttachment, WeaponPiece,
};
use looktool::shaders::{
    BONE_UBO_BINDING, MAX_BONE_PALETTE, ShaderProgramKind, assemble_shader, lighting_for_preset,
};
use looktool::url::{
    BrowseMode, CameraCoords, DesignerQuery, Gender, OriginSlug, OutfitBase, OutfitSlot,
    ScenePreset, SpeciesSlug, WeaponStance,
};
use swtor_world::assembly::{
    Gender as AssemblyGender, OutfitAssemblyRequest, ResolvedOutfit, assemble_outfit,
};
use swtor_world::designer_catalog::{CatalogSlot, DesignerCatalog};
use swtor_world::materials::Library;
use tor_vfs::Install;

const REFERENCE_URL: &str = "https://swtor.jedipedia.net/en/outfits?origin=jedi-knight&species=human&gender=female&look=2.1.1.1.4.3.12.3.8&slot=chest&browse=sets&outfit=s17461397668971130108~head.0~chest.16140959299840032755~hands.16140980812424315154~wrists.16140910312115699634~waist.16140992542118481890~legs.16141136373183972095~feet.16141157621991933615~mainhand.0~offhand.0&camera=-43.6685,0,0,0";

const VALIANT_JEDI_SET_ID: u64 = 17_461_397_668_971_130_108;
const VALIANT_JEDI_CHEST_ID: u64 = 16_140_959_299_840_032_755;
const VALIANT_JEDI_HANDS_ID: u64 = 16_140_980_812_424_315_154;
const VALIANT_JEDI_WRISTS_ID: u64 = 16_140_910_312_115_699_634;
const VALIANT_JEDI_WAIST_ID: u64 = 16_140_992_542_118_481_890;
const VALIANT_JEDI_LEGS_ID: u64 = 16_141_136_373_183_972_095;
const VALIANT_JEDI_FEET_ID: u64 = 16_141_157_621_991_933_615;
const MATTE_BLACK_DYE_ID: u64 = 16_140_927_905_248_648_793;
const CRYSTAL_ID: u64 = 16_141_025_974_960_682_219;
const TUNING_ID: u64 = 16_140_981_583_919_789_031;

const DEFAULT_STEAM_GAME_DIR: &str =
    "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic";

fn resolve_game_dir() -> Option<PathBuf> {
    if let Ok(env) = std::env::var("OPENHERO_GAME_DIR") {
        let p = PathBuf::from(env);
        if p.exists() {
            return Some(p);
        }
    }
    let steam = PathBuf::from(DEFAULT_STEAM_GAME_DIR);
    if steam.exists() {
        return Some(steam);
    }
    None
}

static LIVE_INSTALL_AND_CATALOG: OnceLock<Option<(Install, DesignerCatalog)>> = OnceLock::new();

fn live_install_and_catalog() -> Option<&'static (Install, DesignerCatalog)> {
    LIVE_INSTALL_AND_CATALOG
        .get_or_init(|| {
            let root = resolve_game_dir()?;
            let install = Install::open(&root).ok()?;
            let catalog = DesignerCatalog::load(&install).ok()?;
            Some((install, catalog))
        })
        .as_ref()
}

fn catalog_to_url_slot(slot: CatalogSlot) -> OutfitSlot {
    match slot {
        CatalogSlot::Head => OutfitSlot::Head,
        CatalogSlot::Chest => OutfitSlot::Chest,
        CatalogSlot::Hands => OutfitSlot::Hands,
        CatalogSlot::Waist => OutfitSlot::Waist,
        CatalogSlot::Legs => OutfitSlot::Legs,
        CatalogSlot::Feet => OutfitSlot::Feet,
        CatalogSlot::Wrists => OutfitSlot::Wrists,
        CatalogSlot::MainHand => OutfitSlot::Mainhand,
        CatalogSlot::OffHand => OutfitSlot::Offhand,
    }
}

fn build_set_preset(catalog: &DesignerCatalog, set_id: u64) -> BasePreset {
    let mut preset = BasePreset::default();
    let Some(set) = catalog.collection_set(set_id) else {
        return preset;
    };
    let piece_ids = if !set.associated_item_ids.is_empty() {
        &set.associated_item_ids
    } else {
        &set.display_item_ids
    };
    for &item_id in piece_ids {
        if let Some(item) = catalog.item(item_id)
            && let Some(cslot) = item.slot
        {
            preset
                .items
                .entry(catalog_to_url_slot(cslot))
                .or_insert(item_id);
        }
    }
    preset
}

fn build_npc_preset(catalog: &DesignerCatalog, npc_id: u64) -> BasePreset {
    let mut preset = BasePreset::default();
    let Some((_, equip)) = catalog.npc_appearance(npc_id) else {
        return preset;
    };
    if let Some(row) = equip.first() {
        if let Some(main) = row.melee.or(row.ranged) {
            preset.items.insert(OutfitSlot::Mainhand, main);
        }
        if let Some(off) = row.melee_offhand.or(row.ranged_offhand) {
            preset.items.insert(OutfitSlot::Offhand, off);
        }
    }
    preset
}

fn identity_gr2() -> fmt_swtor::gr2::Mat4 {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn translation_gr2(x: f32, y: f32, z: f32) -> fmt_swtor::gr2::Mat4 {
    let mut m = identity_gr2();
    m[3] = [x, y, z, 1.0];
    m
}

fn make_box_skinned_mesh(
    min: [f32; 3],
    max: [f32; 3],
    bones: [u16; 2],
    weights: [f32; 2],
) -> SkinnedMeshData {
    let positions = vec![
        [min[0], min[1], max[2]],
        [max[0], min[1], max[2]],
        [max[0], max[1], max[2]],
        [min[0], max[1], max[2]],
        [min[0], min[1], min[2]],
        [max[0], min[1], min[2]],
        [max[0], max[1], min[2]],
        [min[0], max[1], min[2]],
    ];
    let normals = vec![[0.0, 0.0, 1.0]; 8];
    let tangents = vec![[1.0, 0.0, 0.0, 1.0]; 8];
    let uvs = vec![[0.0, 0.0]; 8];
    let indices = vec![
        0, 1, 2, 0, 2, 3, // front
        5, 4, 7, 5, 7, 6, // back
        3, 2, 6, 3, 6, 7, // top
        4, 5, 1, 4, 1, 0, // bottom
    ];

    let mut used_bones = vec![bones[0]];
    if bones[1] != bones[0] && weights[1] > 0.0 {
        used_bones.push(bones[1]);
    }
    used_bones.sort_unstable();

    let local_0 = used_bones.iter().position(|&b| b == bones[0]).unwrap_or(0) as u16;
    let local_1 = used_bones.iter().position(|&b| b == bones[1]).unwrap_or(0) as u16;

    SkinnedMeshData {
        positions,
        normals,
        tangents,
        uvs,
        uvs1: Vec::new(),
        indices,
        bone_indices: vec![[bones[0], bones[1], 0, 0]; 8],
        bone_weights: vec![[weights[0], weights[1], 0.0, 0.0]; 8],
        used_bones,
        local_bone_indices: vec![[local_0, local_1, 0, 0]; 8],
        has_skin: true,
    }
}

fn synthetic_resolved_outfit() -> ResolvedOutfit {
    ResolvedOutfit {
        origin: "jedi_knight".to_string(),
        species: "human".to_string(),
        gender: AssemblyGender::Female,
        body_type: "bfn".to_string(),
        head_model_id: Some(1),
        pcs_id: None,
        skeleton: Some("bfnnew_skeleton.gr2".to_string()),
        skeleton_path: None,
        idle_clip_path: None,
        slider_picks: Vec::new(),
        appearance: fmt_swtor::appearance::Appearance {
            body_type: "bfn".to_string(),
            slots: Vec::new(),
        },
        outfit: fmt_swtor::appearance::Outfit {
            body_type: "bfn".to_string(),
            parts: Vec::new(),
            no_index: Vec::new(),
            unresolved: Vec::new(),
            player: true,
        },
        slots: Vec::new(),
        mainhand: None,
        offhand: None,
        hidden_slots: Default::default(),
        hidden_attachments: Default::default(),
        active_tags: Default::default(),
        excluded_tags: Default::default(),
    }
}

// ---------------------------------------------------------------------------
// 1. Pure-Rust & Headless Acceptance Tests (always execute without archives)
// ---------------------------------------------------------------------------

#[test]
fn ac2_reference_url_and_token_edge_cases() {
    let parsed = DesignerQuery::parse(REFERENCE_URL);

    assert_eq!(parsed.origin, OriginSlug::JediKnight);
    assert_eq!(parsed.species, SpeciesSlug::Human);
    assert_eq!(parsed.gender, Gender::Female);
    assert_eq!(parsed.look, vec![2, 1, 1, 1, 4, 3, 12, 3, 8]);
    assert_eq!(parsed.slot, OutfitSlot::Chest);
    assert_eq!(parsed.browse, BrowseMode::Sets);
    assert_eq!(
        parsed.outfit.base,
        Some(OutfitBase::Set(VALIANT_JEDI_SET_ID))
    );
    assert_eq!(parsed.outfit.set_id(), Some(VALIANT_JEDI_SET_ID));
    assert_eq!(parsed.outfit.slots.len(), 9);
    assert_eq!(parsed.outfit.slots.get(&OutfitSlot::Head), Some(&0));
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Chest),
        Some(&VALIANT_JEDI_CHEST_ID)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Hands),
        Some(&VALIANT_JEDI_HANDS_ID)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Wrists),
        Some(&VALIANT_JEDI_WRISTS_ID)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Waist),
        Some(&VALIANT_JEDI_WAIST_ID)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Legs),
        Some(&VALIANT_JEDI_LEGS_ID)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Feet),
        Some(&VALIANT_JEDI_FEET_ID)
    );
    assert_eq!(parsed.outfit.slots.get(&OutfitSlot::Mainhand), Some(&0));
    assert_eq!(parsed.outfit.slots.get(&OutfitSlot::Offhand), Some(&0));
    assert_eq!(
        parsed.camera,
        Some(CameraCoords {
            turn: -43.6685,
            zoom: 0.0,
            x: 0.0,
            y: 0.0,
        })
    );

    let canonical_url = parsed.to_url();
    assert_eq!(canonical_url, REFERENCE_URL);
    assert!(!canonical_url.contains("%7E"));
    assert!(!canonical_url.contains("%2C"));
    assert_eq!(DesignerQuery::parse(&canonical_url), parsed);

    // Legacy percent-encoded delimiters (%7E and %2C) decode and re-emit unencoded.
    let encoded_url = REFERENCE_URL.replace('~', "%7E").replace(',', "%2C");
    let decoded_from_legacy = DesignerQuery::parse(&encoded_url);
    assert_eq!(decoded_from_legacy, parsed);
    assert_eq!(decoded_from_legacy.to_url(), REFERENCE_URL);

    // Zero camera omits the camera parameter completely.
    let zero_cam = DesignerQuery::parse("origin=jedi-knight&camera=0,0,0,0");
    assert_eq!(zero_cam.camera, Some(CameraCoords::default()));
    assert!(!zero_cam.to_query().contains("camera="));

    // Full token set: NPC preset, dyes, crystals, tunings, hide, unify, and query flags.
    let extended_query = concat!(
        "origin=imperial-agent&species=zabrak&gender=male&look=4.2.5.1",
        "&slot=offhand&browse=tunings",
        "&outfit=n16141066699295350032~chest.16140959299840032755",
        "~dchest.16140927905248648793~dlegs.9901",
        "~cmainhand.16141025974960682219~coffhand.16141025974960682220",
        "~tmainhand.16140981583919789031~toffhand.16140981583919789032",
        "~hide~unify",
        "&camera=-12.2500,0.4500,0.5,-0.25",
        "&scene=studio&stance=drawn&focus=1&compare=1&wearer=npc"
    );
    let ext = DesignerQuery::parse(extended_query);
    assert_eq!(ext.origin, OriginSlug::ImperialAgent);
    assert_eq!(ext.origin.background_key(), "agent");
    assert_eq!(ext.species.background_species(ext.origin), "zabrak_imp");
    assert_eq!(ext.outfit.npc_id(), Some(16_141_066_699_295_350_032));
    assert_eq!(
        ext.outfit.dyes.get(&OutfitSlot::Chest),
        Some(&MATTE_BLACK_DYE_ID)
    );
    assert_eq!(ext.outfit.dyes.get(&OutfitSlot::Legs), Some(&9901));
    assert_eq!(
        ext.outfit.crystals.get(&OutfitSlot::Mainhand),
        Some(&CRYSTAL_ID)
    );
    assert_eq!(
        ext.outfit.crystals.get(&OutfitSlot::Offhand),
        Some(&16_141_025_974_960_682_220)
    );
    assert_eq!(
        ext.outfit.tunings.get(&OutfitSlot::Mainhand),
        Some(&TUNING_ID)
    );
    assert_eq!(
        ext.outfit.tunings.get(&OutfitSlot::Offhand),
        Some(&16_140_981_583_919_789_032)
    );
    assert!(ext.outfit.hide_head);
    assert!(ext.outfit.unify_colors);
    assert_eq!(ext.scene, Some(ScenePreset::Studio));
    assert_eq!(ext.stance, Some(WeaponStance::Drawn));
    assert!(ext.focus);
    assert!(ext.compare);
    assert_eq!(ext.wearer.as_deref(), Some("npc"));

    let reserialized_ext = ext.to_query();
    assert!(!reserialized_ext.contains("%7E"));
    assert!(!reserialized_ext.contains("%2C"));
    assert!(reserialized_ext.contains("camera=-12.25,0.45,0.5,-0.25"));
    assert_eq!(DesignerQuery::parse(&reserialized_ext), ext);

    // Malformed tokens and out-of-range parameters never panic and clamp cleanly.
    let malformed = DesignerQuery::parse(
        "unknown=xyz&origin=bad&species=ewok&gender=x&look=0.-99.9999999&outfit=~bad.1~dmainhand.5~cwaist.9~tchest.8~sabc~nxyz&camera=999,5,-9,NaN",
    );
    assert_eq!(malformed.origin, OriginSlug::JediKnight);
    assert_eq!(malformed.species, SpeciesSlug::Human);
    assert_eq!(malformed.look, vec![1, 1, u16::MAX]);
    assert_eq!(malformed.camera, Some(CameraCoords::default()));
    assert!(!malformed.to_query().contains("camera="));
}

#[test]
fn ac2_ac4_designer_state_full_workflow() {
    let mut state = DesignerState::new();
    assert!(!state.can_undo());
    assert!(!state.can_redo());

    // Equip and clear every one of the 9 equipment slots.
    for (idx, slot) in OutfitSlot::ALL.iter().enumerate() {
        let item_id = 10_000 + idx as u64;
        state.equip_slot(*slot, item_id);
        assert_eq!(state.effective_outfit().slot(*slot).item_id, Some(item_id));
    }
    for slot in OutfitSlot::ALL {
        state.clear_slot(slot);
        assert_eq!(state.effective_outfit().slot(slot).item_id, None);
    }

    // Apply an armor set base preset, then override slots, dyes, unify, hideHead, crystals, and tunings.
    let mut set_items = BTreeMap::new();
    set_items.insert(OutfitSlot::Head, 100);
    set_items.insert(OutfitSlot::Chest, VALIANT_JEDI_CHEST_ID);
    set_items.insert(OutfitSlot::Hands, VALIANT_JEDI_HANDS_ID);
    set_items.insert(OutfitSlot::Wrists, VALIANT_JEDI_WRISTS_ID);
    set_items.insert(OutfitSlot::Waist, VALIANT_JEDI_WAIST_ID);
    set_items.insert(OutfitSlot::Legs, VALIANT_JEDI_LEGS_ID);
    set_items.insert(OutfitSlot::Feet, VALIANT_JEDI_FEET_ID);
    state.apply_set(VALIANT_JEDI_SET_ID, Some(BasePreset::from_items(set_items)));
    assert_eq!(state.query().outfit.set_id(), Some(VALIANT_JEDI_SET_ID));
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Head).item_id,
        Some(100)
    );

    // Toggle hideHead and clear mainhand/offhand explicitly.
    state.set_hide_head(true);
    assert!(state.effective_outfit().slot(OutfitSlot::Head).hidden);

    // Equip weapons, color crystals, and tunings on both weapon slots.
    state.equip_slot(OutfitSlot::Mainhand, 500_001);
    state.equip_slot(OutfitSlot::Offhand, 500_002);
    state.set_crystal(OutfitSlot::Mainhand, CRYSTAL_ID);
    state.set_crystal(OutfitSlot::Offhand, CRYSTAL_ID + 1);
    state.set_tuning(OutfitSlot::Mainhand, TUNING_ID);
    state.set_tuning(OutfitSlot::Offhand, TUNING_ID + 1);
    assert_eq!(
        state
            .effective_outfit()
            .slot(OutfitSlot::Mainhand)
            .crystal_id,
        Some(CRYSTAL_ID)
    );
    assert_eq!(
        state
            .effective_outfit()
            .slot(OutfitSlot::Offhand)
            .crystal_id,
        Some(CRYSTAL_ID + 1)
    );
    assert_eq!(
        state
            .effective_outfit()
            .slot(OutfitSlot::Mainhand)
            .tuning_id,
        Some(TUNING_ID)
    );
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Offhand).tuning_id,
        Some(TUNING_ID + 1)
    );

    // Unify colors: non-chest armor inherits chest dye, and explicit dye overrides break unify.
    state.set_dye(OutfitSlot::Chest, MATTE_BLACK_DYE_ID);
    state.set_unify_colors(true);
    let unified = state.effective_outfit();
    assert_eq!(
        unified.slot(OutfitSlot::Hands).dye_id,
        Some(MATTE_BLACK_DYE_ID)
    );
    assert!(unified.slot(OutfitSlot::Hands).unified_to_chest);
    assert_eq!(
        unified.slot(OutfitSlot::Feet).dye_id,
        Some(MATTE_BLACK_DYE_ID)
    );
    assert!(unified.slot(OutfitSlot::Feet).unified_to_chest);

    state.set_dye(OutfitSlot::Legs, 888_001);
    let diverged = state.effective_outfit();
    assert_eq!(diverged.slot(OutfitSlot::Legs).dye_id, Some(888_001));
    assert!(!diverged.slot(OutfitSlot::Legs).unified_to_chest);
    assert!(diverged.slot(OutfitSlot::Hands).unified_to_chest);

    // Hover preview applies live without pushing undo history.
    let undo_count = state.undo_len();
    state.set_hover_preview(PreviewOverride::Dye {
        slot: OutfitSlot::Hands,
        dye_id: 999_001,
    });
    assert_eq!(state.undo_len(), undo_count);
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Hands).dye_id,
        Some(999_001)
    );
    assert!(
        !state
            .effective_outfit()
            .slot(OutfitSlot::Hands)
            .unified_to_chest
    );
    state.clear_hover_preview();
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Hands).dye_id,
        Some(MATTE_BLACK_DYE_ID)
    );

    // Compare mode displays original baseline without destroying current edits.
    state.set_compare(true);
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Chest).item_id,
        None
    );
    state.set_compare(false);
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Chest).item_id,
        Some(VALIANT_JEDI_CHEST_ID)
    );

    // Undo / Redo across edits.
    assert!(state.undo());
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Legs).dye_id,
        Some(MATTE_BLACK_DYE_ID)
    );
    assert!(state.redo());
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Legs).dye_id,
        Some(888_001)
    );

    // NPC preset application clears conflicting slot overrides.
    let mut npc_items = BTreeMap::new();
    npc_items.insert(OutfitSlot::Chest, 70_001);
    npc_items.insert(OutfitSlot::Mainhand, 70_002);
    state.apply_npc(
        16_141_066_699_295_350_032,
        Some(BasePreset::from_items(npc_items)),
    );
    assert_eq!(
        state.query().outfit.npc_id(),
        Some(16_141_066_699_295_350_032)
    );
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Chest).item_id,
        Some(70_001)
    );
    assert_eq!(state.effective_outfit().slot(OutfitSlot::Legs).dye_id, None);

    // Export and import OpenHero .look round-trip.
    state.set_gender(Gender::Male);
    state.set_look(vec![3, 1, 2]);
    state.equip_slot(OutfitSlot::Chest, 2041);
    state.set_dye(OutfitSlot::Chest, 37);
    state.set_hide_head(true);
    let look_text = state.to_look_text(Some("player.test"), Some("bma"));
    let parsed_look: Record = parse_look(&look_text).expect("valid .look export");
    let reimported = DesignerState::from_look_record(&parsed_look);
    assert_eq!(reimported.query().gender, Gender::Male);
    assert_eq!(reimported.query().look, vec![3]);
    assert_eq!(
        reimported.query().outfit.slots.get(&OutfitSlot::Chest),
        Some(&2041)
    );
    assert_eq!(
        reimported.query().outfit.dyes.get(&OutfitSlot::Chest),
        Some(&37)
    );
    assert!(reimported.query().outfit.hide_head);

    let mut target = DesignerState::new();
    target
        .apply_look_text(
            &Record {
                key: Some("npc.demo".into()),
                body: Some("bfn".into()),
                slots: vec![LookSlot {
                    slot: "boot".into(),
                    model: 4444,
                    material: None,
                    attachments: vec![],
                    hues: vec![],
                }],
                removals: vec!["face".into()],
            }
            .write(),
        )
        .expect("apply_look_text succeeds");
    assert_eq!(
        target.query().outfit.slots.get(&OutfitSlot::Feet),
        Some(&4444)
    );
    assert!(target.query().outfit.hide_head);
}

#[test]
fn ac4_camera_preview_and_shader_pipeline_math() {
    let bounds_min = [-0.4, 0.0, -0.25];
    let bounds_max = [0.4, 1.78, 0.25];
    let head_center = [0.0, 1.60, 0.0];

    let coords_samples = [
        CameraCoords {
            turn: 0.0,
            zoom: 0.0,
            x: 0.0,
            y: 0.0,
        },
        CameraCoords {
            turn: -43.6685,
            zoom: 0.0,
            x: 0.0,
            y: 0.0,
        },
        CameraCoords {
            turn: 95.25,
            zoom: 0.52,
            x: -0.25,
            y: 0.15,
        },
        CameraCoords {
            turn: 180.0,
            zoom: 1.0,
            x: 0.0,
            y: -0.1,
        },
    ];

    for expected in coords_samples {
        let cam = coords_to_camera(expected, bounds_min, bounds_max, head_center);
        assert!(cam.yaw.is_finite());
        assert!(cam.pitch.is_finite());
        assert!(cam.distance.is_finite() && cam.distance > 0.0);
        assert!(cam.target.iter().all(|v| v.is_finite()));
        assert!(cam.eye().iter().all(|v| v.is_finite()));

        let back = camera_to_coords(&cam, bounds_min, bounds_max, head_center);
        assert!(back.is_valid());
        assert!((back.zoom - expected.zoom).abs() < 1e-3);
        assert!((back.x - expected.x).abs() < 1e-3);
        assert!((back.y - expected.y).abs() < 1e-3);
    }

    // Exercise Preview state transitions across ScenePreset, CameraPreset, WeaponStance, and camera gestures.
    let preview = Preview::new();
    let scene = DesignerScene {
        pieces: Vec::new(),
        weapons: Vec::new(),
        rig: CharacterRigPlayer::empty(),
        bounds_min,
        bounds_max,
        head_center,
        diagnostics: Vec::new(),
        resolved: synthetic_resolved_outfit(),
    };
    preview.set_designer_scene(&scene);

    for preset in ScenePreset::ALL {
        preview.set_scene_preset(preset);
        assert_eq!(preview.scene_preset(), preset);
        let lighting = lighting_for_preset(preset);
        assert!(lighting.is_finite());
        assert!(lighting.exposure > 0.0);
    }

    for cam_preset in CameraPreset::ALL {
        preview.apply_camera_preset(cam_preset);
        let c = preview.camera_coords();
        assert!(c.is_valid());
        assert_eq!(c, cam_preset.coords());
    }

    for stance in [WeaponStance::Drawn, WeaponStance::Stowed] {
        preview.set_weapon_stance(stance);
        assert_eq!(preview.weapon_stance(), stance);
    }

    preview.apply_camera_preset(CameraPreset::FullBody);
    preview.turn(120.0, -30.0);
    preview.pan(40.0, 25.0);
    preview.zoom(0.7);
    let moved = preview.camera_coords();
    assert!(moved.is_valid());
    assert!(moved.turn != 0.0);
    assert!(moved.zoom > 0.0);
    preview.reset_view();
    assert!(preview.camera_coords().is_zero());

    // Verify all 9 GLSL shader programs assemble cleanly for GL 3.30 Core & GLES 3.00.
    assert_eq!(BONE_UBO_BINDING, 0);
    assert_eq!(MAX_BONE_PALETTE, 256);
    for kind in ShaderProgramKind::ALL {
        let (vert, frag) = kind.sources();
        for embedded in [false, true] {
            let vs = assemble_shader(embedded, vert);
            let fs = assemble_shader(embedded, frag);
            assert!(vs.contains("void main()"));
            assert!(fs.contains("void main()"));
            assert!(fs.contains("out_colour"));
        }
    }
    let (skin_v, skin_f) = ShaderProgramKind::SkinB.sources();
    assert!(skin_v.contains("BonePalette"));
    assert!(skin_v.contains("u_bones[256]"));
    assert!(skin_f.contains("swtor_preview_ramp"));
    assert!(skin_f.contains("u_facepaint"));
    let (_, garment_f) = ShaderProgramKind::Garment.sources();
    assert!(garment_f.contains("u_pri_hsbc"));
    assert!(garment_f.contains("u_sec_hsbc"));
    let (_, blade_f) = ShaderProgramKind::SaberBlade.sources();
    assert!(blade_f.contains("u_core_color"));
    assert!(blade_f.contains("u_glow_color"));
}

#[test]
fn ac3_synthetic_designer_scene_rig_and_palette_bounds() {
    // Build a 70-bone skeleton (>64 bones total) to verify per-submesh bone palette compaction.
    let mut bones = vec![
        Bone {
            name: "Root".into(),
            parent: None,
            local: identity_gr2(),
            inverse_bind: identity_gr2(),
        },
        Bone {
            name: "Pelvis".into(),
            parent: Some(0),
            local: translation_gr2(0.0, 0.09, 0.0),
            inverse_bind: identity_gr2(),
        },
        Bone {
            name: "Head".into(),
            parent: Some(1),
            local: translation_gr2(0.0, 0.072, 0.0),
            inverse_bind: identity_gr2(),
        },
        Bone {
            name: "RightWeapon".into(),
            parent: Some(1),
            local: translation_gr2(-0.035, 0.01, 0.015),
            inverse_bind: identity_gr2(),
        },
        Bone {
            name: "LeftWeapon".into(),
            parent: Some(1),
            local: translation_gr2(0.035, 0.01, 0.015),
            inverse_bind: identity_gr2(),
        },
    ];
    for idx in 5..70 {
        bones.push(Bone {
            name: format!("AuxBone_{idx}"),
            parent: Some(1),
            local: identity_gr2(),
            inverse_bind: identity_gr2(),
        });
    }

    let skeleton = Model {
        kind: Kind::Skeleton,
        bounds: Bounds::default(),
        meshes: Vec::new(),
        materials: Vec::new(),
        skeleton: bones,
        attachments: Vec::new(),
    };

    let mut rig = CharacterRigPlayer::from_skeleton(skeleton);
    assert_eq!(rig.bone_count(), 70);
    rig.step(0.016, true);
    assert!(rig.head.is_finite());
    assert!(rig.right_hand.is_finite());
    assert!(rig.left_hand.is_finite());
    for m in &rig.bone_matrices {
        assert!(m.is_finite());
    }

    let boots = SkinnedPiece {
        slot: "boot".into(),
        mesh_name: "synth_boot".into(),
        mesh: make_box_skinned_mesh([-0.15, 0.0, -0.12], [0.15, 0.45, 0.12], [1, 5], [0.8, 0.2]),
        shader: DesignerShaderKind::Garment,
        material: DesignerMaterial {
            shader: DesignerShaderKind::Garment,
            primary_palette: Some(PaletteParams::default()),
            ..Default::default()
        },
        overlay: false,
        weapon_attachment: None,
    };
    let chest = SkinnedPiece {
        slot: "chest".into(),
        mesh_name: "synth_chest".into(),
        mesh: make_box_skinned_mesh(
            [-0.24, 0.90, -0.15],
            [0.24, 1.45, 0.15],
            [1, 68],
            [0.7, 0.3],
        ),
        shader: DesignerShaderKind::Garment,
        material: DesignerMaterial {
            shader: DesignerShaderKind::Garment,
            ..Default::default()
        },
        overlay: false,
        weapon_attachment: None,
    };
    let head = SkinnedPiece {
        slot: "head".into(),
        mesh_name: "synth_head".into(),
        mesh: make_box_skinned_mesh([-0.10, 1.50, -0.11], [0.10, 1.72, 0.11], [2, 2], [1.0, 0.0]),
        shader: DesignerShaderKind::SkinB,
        material: DesignerMaterial {
            shader: DesignerShaderKind::SkinB,
            skin_color: Some([224, 180, 152]),
            ..Default::default()
        },
        overlay: false,
        weapon_attachment: None,
    };

    let saber = WeaponPiece {
        slot: OutfitSlot::Mainhand,
        mesh_name: "synth_saber".into(),
        mesh: make_box_skinned_mesh(
            [-0.02, -0.10, -0.02],
            [0.02, 0.15, 0.02],
            [0, 0],
            [1.0, 0.0],
        ),
        shader: DesignerShaderKind::Uber,
        material: DesignerMaterial::default(),
        attachment: WeaponAttachment {
            slot: OutfitSlot::Mainhand,
            item_id: 1,
            name: "Synthetic Lightsaber".into(),
            drawn_bone: "RightWeapon".into(),
            stowed_bone: Some("socket_saber_left".into()),
            active_bone: "RightWeapon".into(),
            drawn: true,
            blades: vec![SaberBladeSpec {
                origin: [0.0, 0.15, 0.0],
                direction: [0.0, 1.0, 0.0],
                length: 1.05,
                core_color: [1.0, 1.0, 1.0],
                glow_color: [0.2, 0.6, 1.0],
                core_radius: 0.012,
                glow_radius: 0.036,
            }],
            crystal_color_name: Some("BLUE".into()),
            crystal_rgb: Some([0.2, 0.6, 1.0]),
            tuning_item_id: None,
            tuning_epp_id: None,
            tuning_fx_spec: None,
            fx_spec: Some("all_lightsaber_dynamic".into()),
        },
    };

    let mut scene = DesignerScene {
        pieces: vec![boots, chest, head],
        weapons: vec![saber],
        rig,
        bounds_min: [0.0; 3],
        bounds_max: [0.0; 3],
        head_center: [0.0; 3],
        diagnostics: Vec::new(),
        resolved: synthetic_resolved_outfit(),
    };
    scene.recompute_bounds();

    assert!(!scene.is_empty());
    let height = scene.bounds_max[1] - scene.bounds_min[1];
    assert!(
        (1.4..=2.3).contains(&height),
        "unexpected synthetic scene height {height}"
    );
    assert!(scene.bounds_min.iter().all(|v| v.is_finite()));
    assert!(scene.bounds_max.iter().all(|v| v.is_finite()));
    assert!(scene.head_center.iter().all(|v| v.is_finite()));
    assert!((scene.head_center[1] - 1.61).abs() < 0.05);

    for piece in &scene.pieces {
        assert!(
            piece.mesh.used_bones.len() <= 64 && piece.mesh.used_bones.len() <= MAX_BONE_PALETTE,
            "submesh palette exceeded limit: {}",
            piece.mesh.used_bones.len()
        );
        let palette = piece.mesh.submesh_bone_palette(&scene.rig.bone_matrices);
        assert_eq!(palette.len(), piece.mesh.used_bones.len());
        let (skinned_pos, skinned_norm) =
            piece.skin_positions_and_normals(&scene.rig.bone_matrices);
        assert_eq!(skinned_pos.len(), piece.mesh.positions.len());
        assert_eq!(skinned_norm.len(), piece.mesh.normals.len());
        assert!(skinned_pos.iter().flatten().all(|v| v.is_finite()));
        assert!(skinned_norm.iter().flatten().all(|v| v.is_finite()));
    }

    let preview = Preview::new();
    preview.set_designer_scene(&scene);
    assert!(preview.camera_coords().is_valid());
}

// ---------------------------------------------------------------------------
// 2. Offline SWTOR Archive End-to-End Tests
// ---------------------------------------------------------------------------

#[test]
fn ac3_offline_catalog_loads_reference_ids_and_sliders() {
    let Some((install, catalog)) = live_install_and_catalog() else {
        eprintln!(
            "skipping offline SWTOR archive test ac3_offline_catalog_loads_reference_ids_and_sliders: no SWTOR install directory found in OPENHERO_GAME_DIR or {DEFAULT_STEAM_GAME_DIR}"
        );
        return;
    };

    // Set s17461397668971130108 (Valiant Jedi Armor Set)
    let set = catalog
        .collection_set(VALIANT_JEDI_SET_ID)
        .expect("Valiant Jedi set present");
    let set_name = catalog.collection_set_name(set).unwrap_or_default();
    assert!(
        set_name.to_ascii_lowercase().contains("valiant jedi"),
        "expected Valiant Jedi name, got {set_name:?}"
    );
    assert!(set.associated_item_ids.contains(&VALIANT_JEDI_CHEST_ID));

    // Chest 16140959299840032755 -> colorScheme 1717265
    let chest = catalog
        .item(VALIANT_JEDI_CHEST_ID)
        .expect("Valiant Jedi chest item present");
    assert_eq!(chest.slot, Some(CatalogSlot::Chest));
    let chest_ipp = catalog
        .item_appearance(VALIANT_JEDI_CHEST_ID, catalog.class_id("jedi_knight"))
        .expect("Valiant Jedi chest ipp present");
    assert_eq!(chest_ipp.color_scheme, Some(1_717_265));

    // Dye 16140927905248648793
    let dye = catalog
        .dye(MATTE_BLACK_DYE_ID)
        .expect("Matte Black / Vulcan Black dye present");
    assert!(dye.armor_scheme.is_some());

    // Crystal 16141025974960682219
    let crystal = catalog
        .crystals
        .get(&CRYSTAL_ID)
        .expect("reference color crystal present");
    assert!(crystal.weapon_color.is_some() || crystal.primary_rep.is_some());

    // Tuning 16140981583919789031
    let tuning = catalog
        .tunings
        .get(&TUNING_ID)
        .expect("reference weapon tuning present");
    assert!(tuning.epp_id != 0);

    // Human Female Jedi Knight sliders matching look=2.1.1.1.4.3.12.3.8
    let req = OutfitAssemblyRequest {
        origin: "jedi_knight".into(),
        species: "human".into(),
        gender: AssemblyGender::Female,
        look: vec![2, 1, 1, 1, 4, 3, 12, 3, 8],
        ..Default::default()
    };
    let resolved = assemble_outfit(install, catalog, &req).expect("assemble Human Female look");
    assert_eq!(resolved.body_type, "bfn");
    assert_eq!(resolved.slider_picks.len(), 9);
    assert_eq!(resolved.slider_picks[0].slot, "body");
    assert_eq!(resolved.slider_picks[1].slot, "head");
}

#[test]
fn ac3_offline_build_designer_reference_url_scene() {
    let Some((install, catalog)) = live_install_and_catalog() else {
        eprintln!(
            "skipping offline SWTOR archive test ac3_offline_build_designer_reference_url_scene: no SWTOR install directory found in OPENHERO_GAME_DIR or {DEFAULT_STEAM_GAME_DIR}"
        );
        return;
    };

    let mut state = DesignerState::from_url(REFERENCE_URL);
    state.set_base_preset(build_set_preset(catalog, VALIANT_JEDI_SET_ID));
    let mut library = Library::default();

    let scene = scene::build_designer(install, catalog, &mut library, &state)
        .expect("build_designer succeeds for reference URL");

    assert!(!scene.is_empty(), "reference scene should not be empty");
    assert!(scene.rig.bone_count() > 0, "skeleton rig should have bones");
    for m in &scene.rig.bone_matrices {
        assert!(m.is_finite());
    }
    assert!(scene.rig.head.is_finite());
    assert!(scene.rig.right_hand.is_finite());
    assert!(scene.rig.left_hand.is_finite());

    // Verify expected character and Valiant Jedi armor slots are present with non-empty geometry.
    for required_slot in [
        "head", "hair", "chest", "hand", "bracer", "waist", "leg", "boot",
    ] {
        assert!(
            scene
                .pieces
                .iter()
                .any(|p| p.slot == required_slot && !p.mesh.indices.is_empty()),
            "missing non-empty mesh for slot {required_slot}"
        );
    }

    // Verify eye submesh and FaceLayers / SkinB on biological head.
    assert!(
        scene
            .pieces
            .iter()
            .any(|p| p.slot == "head" && p.shader == DesignerShaderKind::Eye),
        "expected eye submesh on head"
    );
    let head_skin = scene
        .pieces
        .iter()
        .find(|p| p.slot == "head" && p.shader == DesignerShaderKind::SkinB)
        .expect("expected SkinB piece on head");
    assert!(head_skin.material.diffuse.is_some());
    assert!(
        head_skin.material.complexion.is_some()
            || head_skin.material.cosmetics.is_some()
            || head_skin.material.facepaint.is_some()
            || head_skin.material.age_map.is_some()
            || head_skin.material.skin_color.is_some(),
        "expected FaceLayers or skin tint on head"
    );

    // Verify Valiant Jedi chest colorScheme 1717265 hues and testrules.rul active tags.
    let chest_part = scene
        .resolved
        .slots
        .iter()
        .find(|s| s.app_slot == "chest")
        .expect("chest resolved part");
    assert_eq!(chest_part.color.color_scheme_id, Some(1_717_265));
    assert!(chest_part.color.primary_hue.is_some());
    assert!(
        !scene.resolved.active_tags.is_empty(),
        "testrules.rul should record active tags"
    );

    // Verify finite bounding box height in [1.4, 2.3] metres and bone palette compaction <= 64.
    assert!(scene.bounds_min.iter().all(|v| v.is_finite()));
    assert!(scene.bounds_max.iter().all(|v| v.is_finite()));
    let height = scene.bounds_max[1] - scene.bounds_min[1];
    assert!(
        (1.4..=2.3).contains(&height),
        "expected character height in 1.4..=2.3 m, got {height:.3}"
    );
    for piece in &scene.pieces {
        assert!(
            piece.mesh.used_bones.len() <= 64 && piece.mesh.used_bones.len() <= MAX_BONE_PALETTE,
            "piece {} {} exceeds submesh palette cap: {}",
            piece.slot,
            piece.mesh_name,
            piece.mesh.used_bones.len()
        );
    }
}

#[test]
fn ac4_offline_mutations_and_multi_species_rebuild() {
    let Some((install, catalog)) = live_install_and_catalog() else {
        eprintln!(
            "skipping offline SWTOR archive test ac4_offline_mutations_and_multi_species_rebuild: no SWTOR install directory found in OPENHERO_GAME_DIR or {DEFAULT_STEAM_GAME_DIR}"
        );
        return;
    };

    let mut library = Library::default();
    let mut state = DesignerState::from_url(REFERENCE_URL);
    state.set_base_preset(build_set_preset(catalog, VALIANT_JEDI_SET_ID));

    // Find a real lightsaber and another dye for mutation checks.
    let saber_id = catalog
        .items
        .values()
        .find(|i| {
            i.slot == Some(CatalogSlot::MainHand)
                && i.weapon_appearance_spec
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains("saber"))
        })
        .map(|i| i.id)
        .expect("catalog contains a lightsaber item");
    let alt_dye_id = catalog
        .dyes
        .keys()
        .copied()
        .find(|&id| id != MATTE_BLACK_DYE_ID)
        .expect("catalog contains a second dye");

    // 1. Equip lightsaber + crystal + tuning in Drawn vs Stowed stances.
    state.equip_slot(OutfitSlot::Mainhand, saber_id);
    state.set_crystal(OutfitSlot::Mainhand, CRYSTAL_ID);
    state.set_tuning(OutfitSlot::Mainhand, TUNING_ID);
    state.set_stance(Some(WeaponStance::Drawn));
    let drawn_scene = scene::build_designer(install, catalog, &mut library, &state)
        .expect("build drawn saber scene");
    assert!(!drawn_scene.weapons.is_empty());
    let drawn_w = &drawn_scene.weapons[0];
    assert!(drawn_w.attachment.drawn);
    assert_eq!(
        drawn_w.attachment.active_bone,
        drawn_w.attachment.drawn_bone
    );
    assert!(!drawn_w.attachment.blades.is_empty());
    assert_eq!(drawn_w.attachment.tuning_item_id, Some(TUNING_ID));

    state.set_stance(Some(WeaponStance::Stowed));
    let stowed_scene = scene::build_designer(install, catalog, &mut library, &state)
        .expect("build stowed saber scene");
    assert!(!stowed_scene.weapons.is_empty());
    let stowed_w = &stowed_scene.weapons[0];
    assert!(!stowed_w.attachment.drawn);
    if let Some(stowed_bone) = &stowed_w.attachment.stowed_bone {
        assert_eq!(&stowed_w.attachment.active_bone, stowed_bone);
    }

    // 2. Unify + chest dye + per-slot dye override breaking unify.
    state.set_dye(OutfitSlot::Chest, MATTE_BLACK_DYE_ID);
    state.set_unify_colors(true);
    state.set_dye(OutfitSlot::Hands, alt_dye_id);
    let dyed_scene = scene::build_designer(install, catalog, &mut library, &state)
        .expect("build unified + per-slot dyed scene");
    let chest_col = &dyed_scene
        .resolved
        .slots
        .iter()
        .find(|s| s.app_slot == "chest")
        .unwrap()
        .color;
    let leg_col = &dyed_scene
        .resolved
        .slots
        .iter()
        .find(|s| s.app_slot == "leg")
        .unwrap()
        .color;
    let hand_col = &dyed_scene
        .resolved
        .slots
        .iter()
        .find(|s| s.app_slot == "hand")
        .unwrap()
        .color;
    assert_eq!(leg_col.primary_hue, chest_col.primary_hue);
    assert!(leg_col.unified_from_chest);
    assert_eq!(hand_col.dye_item_id, Some(alt_dye_id));
    assert!(!hand_col.unified_from_chest);

    // 3. Clear every slot cleanly (undersuit fallback keeps scene valid).
    for slot in OutfitSlot::ALL {
        state.clear_slot(slot);
    }
    let cleared_scene = scene::build_designer(install, catalog, &mut library, &state)
        .expect("build cleared slots scene");
    assert!(!cleared_scene.is_empty());
    assert!(cleared_scene.weapons.is_empty());

    // 4. Closed helmet hiding hair via testrules.rul, and hideHead restoring head/hair.
    if let Some(closed_group) = catalog.testrules.groups.get("helmetclosed")
        && let Some(face_tags) = catalog.slot_tags.get("face")
        && let Some((&closed_model, _)) = face_tags
            .by_model
            .iter()
            .find(|(_, info)| closed_group.contains(&info.art_name))
        && let Some(closed_helm) = catalog.items.values().find(|item| {
            item.slot == Some(CatalogSlot::Head)
                && catalog
                    .item_appearance(item.id, None)
                    .and_then(|a| a.slot.as_ref())
                    .is_some_and(|s| s.model == closed_model)
        })
    {
        state.equip_slot(OutfitSlot::Head, closed_helm.id);
        state.set_hide_head(false);
        let helm_scene = scene::build_designer(install, catalog, &mut library, &state)
            .expect("build closed helmet scene");
        assert!(helm_scene.resolved.hidden_slots.contains("hair"));
        assert!(helm_scene.pieces.iter().all(|p| p.slot != "hair"));

        state.set_hide_head(true);
        let hidden_scene = scene::build_designer(install, catalog, &mut library, &state)
            .expect("build hideHead scene");
        assert!(hidden_scene.pieces.iter().all(|p| p.slot != "face"));
        assert!(hidden_scene.pieces.iter().any(|p| p.slot == "head"));
    }

    // 5. Multiple species with out-of-bounds look sliders clamp cleanly without panics.
    for (origin, species) in [
        (OriginSlug::JediKnight, SpeciesSlug::Human),
        (OriginSlug::Smuggler, SpeciesSlug::Twilek),
        (OriginSlug::Trooper, SpeciesSlug::Cyborg),
        (OriginSlug::SithWarrior, SpeciesSlug::ZabrakImp),
        (OriginSlug::JediConsular, SpeciesSlug::Togruta),
    ] {
        state.set_origin(origin);
        state.set_species(species);
        state.set_look(vec![99, 99, 999, 999, 999, 999, 999, 999, 999, 999]);
        let species_scene = scene::build_designer(install, catalog, &mut library, &state)
            .unwrap_or_else(|e| panic!("failed for {origin:?}/{species:?}: {e}"));
        assert!(!species_scene.is_empty());
        assert!(species_scene.bounds_min.iter().all(|v| v.is_finite()));
        assert!(species_scene.bounds_max.iter().all(|v| v.is_finite()));
    }

    // 6. Apply an NPC preset from the catalog and rebuild.
    if let Some((&npc_id, _)) = catalog
        .npcs
        .iter()
        .find(|(_, npc)| npc.appearance.as_ref().is_some_and(|a| !a.slots.is_empty()))
    {
        state.apply_npc(npc_id, Some(build_npc_preset(catalog, npc_id)));
        let npc_scene = scene::build_designer(install, catalog, &mut library, &state)
            .expect("build NPC preset scene");
        assert!(!npc_scene.is_empty());
    }
}

#[test]
fn live_dyes_change_chest_diffuse_pixels_across_set_single_slot_and_npc_layouts() {
    let Some((install, catalog)) = live_install_and_catalog() else {
        eprintln!("skipping live archive test: OPENHERO_GAME_DIR not accessible");
        return;
    };

    let mut library = Library::default();

    let chest_diffuse_bytes = |sc: &DesignerScene| -> Vec<u8> {
        sc.pieces
            .iter()
            .filter(|p| p.slot == "chest")
            .filter_map(|p| p.material.diffuse.as_ref())
            .flat_map(|t| t.rgba.iter().copied())
            .collect()
    };

    // 1. Set base: Valiant Jedi chest undyed vs Matte Black dye.
    let mut set_state = DesignerState::from_url(REFERENCE_URL);
    set_state.set_base_preset(build_set_preset(catalog, VALIANT_JEDI_SET_ID));
    let undyed_set = scene::build_designer(install, catalog, &mut library, &set_state)
        .expect("build undyed Valiant Jedi set");
    let undyed_set_rgba = chest_diffuse_bytes(&undyed_set);
    assert!(!undyed_set_rgba.is_empty());

    set_state.set_dye(OutfitSlot::Chest, MATTE_BLACK_DYE_ID);
    let dyed_set = scene::build_designer(install, catalog, &mut library, &set_state)
        .expect("build dyed Valiant Jedi set");
    let dyed_set_chest = dyed_set
        .resolved
        .slots
        .iter()
        .find(|s| s.app_slot == "chest")
        .expect("chest slot in dyed set");
    assert!(dyed_set_chest.color.primary_hue.is_some());
    assert!(dyed_set_chest.color.primary_palette.is_some());
    let dyed_set_rgba = chest_diffuse_bytes(&dyed_set);
    assert_ne!(
        undyed_set_rgba, dyed_set_rgba,
        "chest diffuse RGBA must change when Matte Black dye is applied to a set"
    );

    // 2. Single-slot character layout (no set base): equip chest + dye.
    let mut slot_state = DesignerState::new();
    slot_state.equip_slot(OutfitSlot::Chest, VALIANT_JEDI_CHEST_ID);
    let undyed_slot = scene::build_designer(install, catalog, &mut library, &slot_state)
        .expect("build undyed single-slot layout");
    let undyed_slot_rgba = chest_diffuse_bytes(&undyed_slot);
    assert!(!undyed_slot_rgba.is_empty());

    slot_state.set_dye(OutfitSlot::Chest, MATTE_BLACK_DYE_ID);
    let dyed_slot = scene::build_designer(install, catalog, &mut library, &slot_state)
        .expect("build dyed single-slot layout");
    let dyed_slot_rgba = chest_diffuse_bytes(&dyed_slot);
    assert_ne!(
        undyed_slot_rgba, dyed_slot_rgba,
        "chest diffuse RGBA must change when dye is applied to a single-slot layout"
    );

    // 3. NPC-base outfit worn on the player character (`wearer != "npc"`).
    if let Some((&npc_id, _)) = catalog.npcs.iter().find(|(_, npc)| {
        npc.appearance
            .as_ref()
            .is_some_and(|a| a.slots.iter().any(|s| s.slot.eq_ignore_ascii_case("chest")))
    }) {
        let mut npc_state = DesignerState::new();
        npc_state.apply_npc(npc_id, Some(build_npc_preset(catalog, npc_id)));
        let undyed_npc = scene::build_designer(install, catalog, &mut library, &npc_state)
            .expect("build undyed NPC outfit on player");
        npc_state.set_dye(OutfitSlot::Chest, MATTE_BLACK_DYE_ID);
        let dyed_npc = scene::build_designer(install, catalog, &mut library, &npc_state)
            .expect("build dyed NPC outfit on player");
        let npc_chest = dyed_npc
            .resolved
            .slots
            .iter()
            .find(|s| s.app_slot == "chest")
            .expect("chest slot in NPC outfit");
        assert_eq!(npc_chest.color.dye_item_id, Some(MATTE_BLACK_DYE_ID));
        assert!(npc_chest.color.primary_hue.is_some());
        assert!(npc_chest.color.primary_palette.is_some());
        let undyed_npc_rgba = chest_diffuse_bytes(&undyed_npc);
        let dyed_npc_rgba = chest_diffuse_bytes(&dyed_npc);
        if !undyed_npc_rgba.is_empty() && !dyed_npc_rgba.is_empty() {
            assert_ne!(
                undyed_npc_rgba, dyed_npc_rgba,
                "NPC chest diffuse RGBA must change when dye is applied on player wearer"
            );
        }
    }
}
