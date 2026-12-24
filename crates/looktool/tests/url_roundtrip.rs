use std::collections::BTreeMap;

use fmt_swtor::appearance::{Record, Slot as LookSlot, parse};
use looktool::designer_state::{BasePreset, DesignerState, EffectiveOutfit, PreviewOverride};
use looktool::url::{
    BrowseMode, CameraCoords, DesignerQuery, Gender, OriginSlug, OutfitBase, OutfitSlot,
    OutfitSpec, ScenePreset, SpeciesSlug, WeaponStance,
};

const REFERENCE_URL: &str = "https://swtor.jedipedia.net/en/outfits?origin=jedi-knight&species=human&gender=female&look=2.1.1.1.4.3.12.3.8&slot=chest&browse=sets&outfit=s17461397668971130108~head.0~chest.16140959299840032755~hands.16140980812424315154~wrists.16140910312115699634~waist.16140992542118481890~legs.16141136373183972095~feet.16141157621991933615~mainhand.0~offhand.0&camera=-43.6685,0,0,0";

#[test]
fn reference_url_round_trips_exactly() {
    let parsed = DesignerQuery::parse(REFERENCE_URL);

    assert_eq!(parsed.origin, OriginSlug::JediKnight);
    assert_eq!(parsed.species, SpeciesSlug::Human);
    assert_eq!(parsed.gender, Gender::Female);
    assert_eq!(parsed.look, vec![2, 1, 1, 1, 4, 3, 12, 3, 8]);
    assert_eq!(parsed.slot, OutfitSlot::Chest);
    assert_eq!(parsed.browse, BrowseMode::Sets);

    assert_eq!(
        parsed.outfit.base,
        Some(OutfitBase::Set(17461397668971130108))
    );
    assert_eq!(parsed.outfit.set_id(), Some(17461397668971130108));
    assert_eq!(parsed.outfit.npc_id(), None);
    assert_eq!(parsed.outfit.slots.get(&OutfitSlot::Head), Some(&0));
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Chest),
        Some(&16140959299840032755)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Hands),
        Some(&16140980812424315154)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Wrists),
        Some(&16140910312115699634)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Waist),
        Some(&16140992542118481890)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Legs),
        Some(&16141136373183972095)
    );
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Feet),
        Some(&16141157621991933615)
    );
    assert_eq!(parsed.outfit.slots.get(&OutfitSlot::Mainhand), Some(&0));
    assert_eq!(parsed.outfit.slots.get(&OutfitSlot::Offhand), Some(&0));
    assert!(!parsed.outfit.hide_head);
    assert!(!parsed.outfit.unify_colors);

    assert_eq!(
        parsed.camera,
        Some(CameraCoords {
            turn: -43.6685,
            zoom: 0.0,
            x: 0.0,
            y: 0.0,
        })
    );

    let reserialized = parsed.to_url();
    assert_eq!(reserialized, REFERENCE_URL);
    assert!(!reserialized.contains("%7E"));
    assert!(!reserialized.contains("%2C"));
    assert_eq!(DesignerQuery::parse(&reserialized), parsed);
}

#[test]
fn bare_query_and_legacy_percent_encoding_decode_and_canonicalize() {
    let legacy_query = concat!(
        "origin=sith-inquisitor&species=zabrak&gender=male",
        "&look=3.2.5.1.7&slot=mainhand&browse=crystals",
        "&outfit=n16141066699295350032%7Echest.16140959299840032755",
        "%7Edchest.16140927905248648793%7Edhands.16140927905248648794",
        "%7Ecmainhand.16141025974960682219%7Ecoffhand.16141025974960682220",
        "%7Etmainhand.16140981583919789031%7Etoffhand.16140981583919789032",
        "%7Ehide%7Eunify",
        "&camera=12.5000%2C0.7500%2C-1.2500%2C0.0000",
        "&scene=tatooine&stance=drawn&focus=1&compare=1",
        "&wearer=npc&filter=sith+lord&like=123&sort=name&tint=black",
        "&weaponType=saber&group=heavy&model=42&match=exact"
    );

    let parsed = DesignerQuery::parse(legacy_query);
    assert_eq!(parsed.origin, OriginSlug::SithInquisitor);
    assert_eq!(parsed.species, SpeciesSlug::Zabrak);
    assert_eq!(
        parsed.species.background_species(parsed.origin),
        "zabrak_imp"
    );
    assert_eq!(parsed.gender, Gender::Male);
    assert_eq!(parsed.look, vec![3, 2, 5, 1, 7]);
    assert_eq!(parsed.slot, OutfitSlot::Mainhand);
    assert_eq!(parsed.browse, BrowseMode::Crystals);
    assert_eq!(
        parsed.outfit.base,
        Some(OutfitBase::Npc(16141066699295350032))
    );
    assert_eq!(parsed.outfit.npc_id(), Some(16141066699295350032));
    assert_eq!(
        parsed.outfit.slots.get(&OutfitSlot::Chest),
        Some(&16140959299840032755)
    );
    assert_eq!(
        parsed.outfit.dyes.get(&OutfitSlot::Chest),
        Some(&16140927905248648793)
    );
    assert_eq!(
        parsed.outfit.dyes.get(&OutfitSlot::Hands),
        Some(&16140927905248648794)
    );
    assert_eq!(
        parsed.outfit.crystals.get(&OutfitSlot::Mainhand),
        Some(&16141025974960682219)
    );
    assert_eq!(
        parsed.outfit.crystals.get(&OutfitSlot::Offhand),
        Some(&16141025974960682220)
    );
    assert_eq!(
        parsed.outfit.tunings.get(&OutfitSlot::Mainhand),
        Some(&16140981583919789031)
    );
    assert_eq!(
        parsed.outfit.tunings.get(&OutfitSlot::Offhand),
        Some(&16140981583919789032)
    );
    assert!(parsed.outfit.hide_head);
    assert!(parsed.outfit.unify_colors);
    assert_eq!(
        parsed.camera,
        Some(CameraCoords {
            turn: 12.5,
            zoom: 0.75,
            x: -1.25,
            y: 0.0,
        })
    );
    assert_eq!(parsed.scene, Some(ScenePreset::Tatooine));
    assert_eq!(parsed.stance, Some(WeaponStance::Drawn));
    assert!(parsed.focus);
    assert!(parsed.compare);
    assert_eq!(parsed.wearer.as_deref(), Some("npc"));
    assert_eq!(parsed.filter.as_deref(), Some("sith lord"));
    assert_eq!(parsed.like.as_deref(), Some("123"));
    assert_eq!(parsed.sort.as_deref(), Some("name"));
    assert_eq!(parsed.tint.as_deref(), Some("black"));
    assert_eq!(parsed.weapon_type.as_deref(), Some("saber"));
    assert_eq!(parsed.group.as_deref(), Some("heavy"));
    assert_eq!(parsed.model.as_deref(), Some("42"));
    assert_eq!(parsed.match_mode.as_deref(), Some("exact"));

    let serialized = parsed.to_query();
    assert!(!serialized.contains("%7E"));
    assert!(!serialized.contains("%2C"));
    assert!(serialized.contains("camera=12.5,0.75,-1.25,0"));
    assert!(serialized.contains("~hide~unify"));
    assert!(serialized.contains("filter=sith%20lord"));
    assert_eq!(DesignerQuery::parse(&serialized), parsed);
}

#[test]
fn all_origins_species_slots_modes_scenes_round_trip() {
    for origin in OriginSlug::ALL {
        assert_eq!(OriginSlug::from_slug(origin.as_slug()), Some(origin));
        assert!(!origin.background_key().is_empty());
        assert!(!origin.openhero_class_key().is_empty());
    }
    assert_eq!(
        OriginSlug::SithInquisitor.background_key(),
        "sith_inquisitor"
    );
    assert_eq!(OriginSlug::ImperialAgent.background_key(), "agent");
    assert_eq!(
        SpeciesSlug::Zabrak.background_species(OriginSlug::JediKnight),
        "zabrak_rep"
    );
    assert_eq!(
        SpeciesSlug::Zabrak.background_species(OriginSlug::BountyHunter),
        "zabrak_imp"
    );
    assert_eq!(
        SpeciesSlug::ZabrakImp.background_species(OriginSlug::Trooper),
        "zabrak_imp"
    );
    assert_eq!(
        SpeciesSlug::ZabrakRep.background_species(OriginSlug::SithWarrior),
        "zabrak_rep"
    );

    for species in SpeciesSlug::ALL {
        assert_eq!(SpeciesSlug::from_slug(species.as_slug()), Some(species));
    }
    for slot in OutfitSlot::ALL {
        assert_eq!(OutfitSlot::from_slug(slot.as_slug()), Some(slot));
        assert!(!slot.con_slots().is_empty());
    }
    for mode in BrowseMode::ALL {
        assert_eq!(BrowseMode::from_slug(mode.as_slug()), Some(mode));
    }
    for scene in ScenePreset::ALL {
        assert_eq!(ScenePreset::from_slug(scene.as_slug()), Some(scene));
    }
    for stance in [WeaponStance::Drawn, WeaponStance::Stowed] {
        assert_eq!(WeaponStance::from_slug(stance.as_slug()), Some(stance));
    }
}

#[test]
fn zero_camera_is_omitted_and_invalid_camera_falls_back_to_zero() {
    let zero = DesignerQuery::parse("origin=trooper&camera=0,0,0,0");
    assert_eq!(zero.camera, Some(CameraCoords::default()));
    assert!(!zero.to_query().contains("camera="));

    let neg_zero = DesignerQuery::parse("origin=trooper&camera=-0.0000,0.0000,-0,0");
    assert!(!neg_zero.to_query().contains("camera="));

    for bad in [
        "origin=trooper&camera=181,0,0,0",
        "origin=trooper&camera=-180.5,0,0,0",
        "origin=trooper&camera=0,1.5,0,0",
        "origin=trooper&camera=0,-0.1,0,0",
        "origin=trooper&camera=0,0,4.1,0",
        "origin=trooper&camera=0,0,0,-4.1",
        "origin=trooper&camera=NaN,0,0,0",
        "origin=trooper&camera=inf,0,0,0",
        "origin=trooper&camera=10,0.5,1",
        "origin=trooper&camera=10,0.5,1,2,3",
        "origin=trooper&camera=abc,def,ghi,jkl",
    ] {
        let parsed = DesignerQuery::parse(bad);
        assert_eq!(parsed.camera, Some(CameraCoords::default()), "input: {bad}");
        assert_eq!(parsed.effective_camera(), CameraCoords::default());
        assert!(!parsed.to_query().contains("camera="));
    }
}

#[test]
fn malformed_tokens_and_unknown_keys_never_panic() {
    let nasty = concat!(
        "https://swtor.jedipedia.net/en/outfits?",
        "unknown_key=123&origin=not-an-origin&species=wookiee&gender=droid",
        "&look=0.-3.2.bad.99999999&slot=earpiece&browse=galactic",
        "&outfit=~~unrecognized.123~sbad~nbad~chest.notnum~dmainhand.999~dchest.bad",
        "~cwaist.123~tlegs.456~head.0~unify~hide~%ZZbad",
        "&scene=korriban&stance=hovering&focus=maybe&compare=wat"
    );
    let parsed = DesignerQuery::parse(nasty);

    assert_eq!(parsed.origin, OriginSlug::JediKnight);
    assert_eq!(parsed.species, SpeciesSlug::Human);
    assert_eq!(parsed.gender, Gender::Female);
    // `0` and `-3` clamp to `1`; `bad` is skipped; `99999999` clamps to `u16::MAX`.
    assert_eq!(parsed.look, vec![1, 1, 2, u16::MAX]);
    assert_eq!(parsed.slot, OutfitSlot::Chest);
    assert_eq!(parsed.browse, BrowseMode::Sets);
    assert_eq!(parsed.outfit.base, None);
    assert_eq!(parsed.outfit.slots.get(&OutfitSlot::Head), Some(&0));
    assert!(!parsed.outfit.dyes.contains_key(&OutfitSlot::Mainhand));
    assert!(!parsed.outfit.crystals.contains_key(&OutfitSlot::Waist));
    assert!(!parsed.outfit.tunings.contains_key(&OutfitSlot::Legs));
    assert!(parsed.outfit.unify_colors);
    assert!(parsed.outfit.hide_head);
    assert_eq!(parsed.scene, None);
    assert_eq!(parsed.stance, None);
    assert!(!parsed.focus);
    assert!(!parsed.compare);

    // URL without query string also parses cleanly to default.
    assert_eq!(
        DesignerQuery::parse("https://swtor.jedipedia.net/en/outfits"),
        DesignerQuery::default()
    );
}

#[test]
fn effective_outfit_handles_base_overrides_unify_and_hide() {
    let mut base_items = BTreeMap::new();
    base_items.insert(OutfitSlot::Head, 100);
    base_items.insert(OutfitSlot::Chest, 200);
    base_items.insert(OutfitSlot::Hands, 300);
    base_items.insert(OutfitSlot::Legs, 400);
    let base = BasePreset::from_items(base_items);

    let spec = OutfitSpec::parse("s1~head.0~dchest.9001~dlegs.9002~unify~hide");
    let eff = EffectiveOutfit::resolve(&spec, Some(&base), &PreviewOverride::None);

    assert_eq!(eff.slot(OutfitSlot::Head).item_id, None);
    assert!(eff.slot(OutfitSlot::Head).hidden);

    assert_eq!(eff.slot(OutfitSlot::Chest).item_id, Some(200));
    assert_eq!(eff.slot(OutfitSlot::Chest).dye_id, Some(9001));
    assert!(!eff.slot(OutfitSlot::Chest).unified_to_chest);

    // Hands has no explicit dye, so unify inherits Chest dye 9001.
    assert_eq!(eff.slot(OutfitSlot::Hands).item_id, Some(300));
    assert_eq!(eff.slot(OutfitSlot::Hands).dye_id, Some(9001));
    assert!(eff.slot(OutfitSlot::Hands).unified_to_chest);

    // Legs has explicit dye 9002, breaking unify for Legs.
    assert_eq!(eff.slot(OutfitSlot::Legs).item_id, Some(400));
    assert_eq!(eff.slot(OutfitSlot::Legs).dye_id, Some(9002));
    assert!(!eff.slot(OutfitSlot::Legs).unified_to_chest);
}

#[test]
fn designer_state_undo_redo_hover_preview_compare_and_locks() {
    let mut state = DesignerState::from_url(REFERENCE_URL);
    assert!(!state.can_undo());
    assert!(!state.can_redo());

    state.equip_slot(OutfitSlot::Mainhand, 555_001);
    state.set_crystal(OutfitSlot::Mainhand, 555_002);
    state.set_tuning(OutfitSlot::Mainhand, 555_003);
    assert_eq!(state.undo_len(), 3);
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Mainhand).item_id,
        Some(555_001)
    );
    assert_eq!(
        state
            .effective_outfit()
            .slot(OutfitSlot::Mainhand)
            .crystal_id,
        Some(555_002)
    );
    assert_eq!(
        state
            .effective_outfit()
            .slot(OutfitSlot::Mainhand)
            .tuning_id,
        Some(555_003)
    );

    // Hover preview must apply visually without pushing an undo step.
    let undo_before = state.undo_len();
    state.set_hover_preview(PreviewOverride::Dye {
        slot: OutfitSlot::Chest,
        dye_id: 777_001,
    });
    assert_eq!(state.undo_len(), undo_before);
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Chest).dye_id,
        Some(777_001)
    );
    state.clear_hover_preview();
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Chest).dye_id,
        None
    );

    // Compare mode shows the original snapshot without mutating edits.
    state.set_compare(true);
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Mainhand).item_id,
        None
    );
    state.set_compare(false);
    assert_eq!(
        state.effective_outfit().slot(OutfitSlot::Mainhand).item_id,
        Some(555_001)
    );

    // Undo / Redo round-trip.
    assert!(state.undo());
    assert_eq!(
        state
            .effective_outfit()
            .slot(OutfitSlot::Mainhand)
            .tuning_id,
        None
    );
    assert!(state.can_redo());
    assert!(state.redo());
    assert_eq!(
        state
            .effective_outfit()
            .slot(OutfitSlot::Mainhand)
            .tuning_id,
        Some(555_003)
    );

    // Slider locks prevent randomize_look from modifying locked indices.
    state.set_look(vec![2, 1, 4]);
    state.set_slider_locked(0, true);
    state.set_slider_locked(2, true);
    state.randomize_look(&[4, 20, 12], 42);
    assert_eq!(state.query().look[0], 2);
    assert_eq!(state.query().look[2], 4);

    // Clearing a slot while a set base is active records explicit `<slot>.0`.
    state.clear_slot(OutfitSlot::Chest);
    assert_eq!(state.query().outfit.slots.get(&OutfitSlot::Chest), Some(&0));
}

#[test]
fn designer_state_look_record_bridge_round_trips() {
    let mut state = DesignerState::new();
    state.set_gender(Gender::Male);
    state.set_look(vec![3, 1, 2]);
    state.equip_slot(OutfitSlot::Chest, 2041);
    state.set_dye(OutfitSlot::Chest, 37);
    state.equip_slot(OutfitSlot::Wrists, 2042);
    state.set_hide_head(true);

    let look_text = state.to_look_text(Some("player.jedi"), Some("bma"));
    let parsed_look = parse(&look_text).expect("valid .look text");
    assert_eq!(parsed_look.key.as_deref(), Some("player.jedi"));
    assert_eq!(parsed_look.body.as_deref(), Some("bma"));
    assert!(parsed_look.removals.iter().any(|r| r == "face"));
    assert!(
        parsed_look
            .slots
            .iter()
            .any(|s| s.slot == "chest" && s.model == 2041 && s.hues == vec![37])
    );
    assert!(
        parsed_look
            .slots
            .iter()
            .any(|s| s.slot == "bracer" && s.model == 2042)
    );

    let mut imported = DesignerState::from_look_record(&Record {
        key: Some("npc.test".into()),
        body: Some("bfa".into()),
        slots: vec![
            LookSlot {
                slot: "chest".into(),
                model: 9001,
                material: None,
                attachments: vec![],
                hues: vec![12, 34],
            },
            LookSlot {
                slot: "boot".into(),
                model: 9002,
                material: None,
                attachments: vec![],
                hues: vec![],
            },
        ],
        removals: vec!["face".into()],
    });
    assert_eq!(imported.query().gender, Gender::Female);
    assert_eq!(imported.query().look, vec![3]);
    assert_eq!(
        imported.query().outfit.slots.get(&OutfitSlot::Chest),
        Some(&9001)
    );
    assert_eq!(
        imported.query().outfit.dyes.get(&OutfitSlot::Chest),
        Some(&12)
    );
    assert_eq!(
        imported.query().outfit.slots.get(&OutfitSlot::Feet),
        Some(&9002)
    );
    assert!(imported.query().outfit.hide_head);

    imported.apply_look_text("slot leg 9003\n").unwrap();
    assert_eq!(
        imported.query().outfit.slots.get(&OutfitSlot::Legs),
        Some(&9003)
    );
}
