use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::OnceLock;

use fmt_swtor::appearance::{Index, IndexEntry, Slot};
use fmt_swtor::gom::outfits::{AppColorDef, AppColorsTable, BackgroundRow, RgbaColor};
use fmt_swtor::rules::{
    ColorScheme, ColorSchemeIndex, ColorSchemeSlot, DynamicCharacterSpec, SlotAssetTags,
    SlotTagIndex, TestRules, parse_test_rules,
};
use swtor_world::assembly::{Gender, OutfitAssemblyRequest, OutfitSlot, assemble_outfit};
use swtor_world::creator::Undersuit;
use swtor_world::designer_catalog::{
    CatalogAppearance, CatalogCrystal, CatalogDye, CatalogItem, CatalogSlot, CatalogTuning,
    DesignerCatalog,
};
use swtor_world::pcs::{Body, Choice, Sliders};
use tor_vfs::Install;

fn game_dir() -> Option<PathBuf> {
    if let Ok(env) = std::env::var("OPENHERO_GAME_DIR") {
        let p = PathBuf::from(env);
        if p.exists() {
            return Some(p);
        }
    }
    let steam = PathBuf::from(
        "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
    );
    if steam.exists() {
        return Some(steam);
    }
    None
}

static LIVE_INSTALL_AND_CATALOG: OnceLock<Option<(Install, DesignerCatalog)>> = OnceLock::new();

fn live_catalog() -> Option<&'static (Install, DesignerCatalog)> {
    LIVE_INSTALL_AND_CATALOG
        .get_or_init(|| {
            let root = game_dir()?;
            let install = Install::open(&root).ok()?;
            let catalog = DesignerCatalog::load(&install).ok()?;
            Some((install, catalog))
        })
        .as_ref()
}

#[test]
fn synthetic_outfit_assembly_covers_undersuit_unify_single_channel_dyes_rules_and_clamping() {
    // Build a tiny synthetic install + DesignerCatalog so core M2 assembly logic
    // is always exercised even when live archives are outside the test sandbox.
    let tmp =
        std::env::temp_dir().join(format!("openhero_m2_synthetic_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let assets_dir = tmp.join("Assets");
    std::fs::create_dir_all(&assets_dir).unwrap();
    let install = Install::open(&tmp).unwrap();

    let mut catalog = DesignerCatalog::default();

    // Backgrounds for Zabrak faction split and Human Female Jedi Knight.
    catalog.backgrounds = vec![
        BackgroundRow {
            id: 1,
            name: "bgd.jedi_knight.human".into(),
            origin: "jedi_knight".into(),
            species: "human".into(),
            female_pcs: Some(100),
            male_pcs: Some(101),
            ..Default::default()
        },
        BackgroundRow {
            id: 2,
            name: "bgd.jedi_knight.zabrak_rep".into(),
            origin: "jedi_knight".into(),
            species: "zabrak_rep".into(),
            female_pcs: Some(200),
            male_pcs: Some(201),
            ..Default::default()
        },
        BackgroundRow {
            id: 3,
            name: "bgd.sith_warrior.zabrak_imp".into(),
            origin: "sith_warrior".into(),
            species: "zabrak_imp".into(),
            female_pcs: Some(300),
            male_pcs: Some(301),
            ..Default::default()
        },
    ];

    // PCS sliders for Human Female (pcs 100): 4 body types, 2 heads, 7 variable sliders.
    let mut options = BTreeMap::new();
    let mut insert_opt = |id: u32, slot: &str, model: u32| {
        options.insert(
            id,
            Choice {
                slot: Slot {
                    slot: slot.into(),
                    model,
                    material: None,
                    attachments: vec![],
                    hues: vec![],
                },
                weight: 1,
            },
        );
    };
    insert_opt(1, "head", 101);
    insert_opt(2, "head", 102);
    // 7 variable sliders (`count > 1`), leaving out `facehair` (`count == 0`).
    for (idx, slot) in [
        "age",
        "complexion",
        "eyecolor",
        "facepaint",
        "hair",
        "haircolor",
        "skincolor",
    ]
    .iter()
    .enumerate()
    {
        let base = (idx as u32 + 1) * 100;
        for j in 0..12 {
            insert_opt(base + j, slot, base + j);
        }
    }
    let mut per_head_slots = HashMap::new();
    for (idx, slot) in ["age", "complexion", "eyecolor", "facepaint"]
        .iter()
        .enumerate()
    {
        let base = (idx as u32 + 1) * 100;
        per_head_slots.insert((*slot).to_string(), (0..12).map(|j| base + j).collect());
    }
    let mut per_head = HashMap::new();
    per_head.insert(1, per_head_slots.clone());
    per_head.insert(2, per_head_slots);

    let pcs_human_female = Sliders {
        bodies: vec![
            Body {
                code: "bfs".into(),
                heads: vec![1, 2],
                weight: 1,
            },
            Body {
                code: "bfn".into(),
                heads: vec![1, 2],
                weight: 1,
            },
            Body {
                code: "bfa".into(),
                heads: vec![1, 2],
                weight: 1,
            },
            Body {
                code: "bfb".into(),
                heads: vec![1, 2],
                weight: 1,
            },
        ],
        options,
        per_head,
        names: HashMap::new(),
    };
    catalog.pcs_sliders.insert(100, pcs_human_female);
    catalog.pcs_sliders.insert(
        200,
        Sliders {
            bodies: vec![Body {
                code: "bfn".into(),
                heads: vec![1],
                weight: 1,
            }],
            ..Default::default()
        },
    );
    catalog.pcs_sliders.insert(
        301,
        Sliders {
            bodies: vec![Body {
                code: "bmn".into(),
                heads: vec![1],
                weight: 1,
            }],
            ..Default::default()
        },
    );

    // DYC skeleton for `bfn`.
    catalog.dyc_specs.insert(
        "bfn".into(),
        DynamicCharacterSpec {
            version: Some(2),
            skeleton: Some("bfnnew_skeleton.gr2".into()),
            ..Default::default()
        },
    );

    // Undersuit for empty chest/hand/leg/boot.
    catalog.undersuit = vec![
        Undersuit {
            slot: "chest".into(),
            male: (901, Some(1)),
            female: (902, Some(2)),
        },
        Undersuit {
            slot: "boot".into(),
            male: (903, Some(1)),
            female: (904, Some(2)),
        },
    ];

    // ColorSchemes: base item scheme 1717265 + dye schemes 8001 (dual), 8002 (primary-only).
    catalog.colorschemes = ColorSchemeIndex::parse_str(
        r#"<Assets>
          <Asset><ID>1717265</ID><ArtName>cs_knight</ArtName><CustomData><ColorScheme>
            <Name>cs_knight</Name><Guid>1717265</Guid>
            <slot name="chest" primary="1000673" secondary="1717295" />
            <slot name="leg" primary="1702691" secondary="1717295" />
          </ColorScheme></CustomData></Asset>
          <Asset><ID>8001</ID><ArtName>dye_matte_black</ArtName><CustomData><ColorScheme>
            <Name>dye_matte_black</Name><Guid>8001</Guid>
            <slot name="chest" primary="555001" secondary="555002" />
          </ColorScheme></CustomData></Asset>
          <Asset><ID>8002</ID><ArtName>dye_primary_red</ArtName><CustomData><ColorScheme>
            <Name>dye_primary_red</Name><Guid>8002</Guid>
            <slot name="chest" primary="777001" secondary="777999" />
          </ColorScheme></CustomData></Asset>
        </Assets>"#,
    );
    let _ = (ColorScheme::default(), ColorSchemeSlot::default());

    catalog.app_colors = AppColorsTable {
        defs: vec![
            AppColorDef {
                list_index: 0,
                color_id: 9001,
                bit_index: Some(413),
                armor_scheme: Some(8001),
                primary_rep: Some(RgbaColor {
                    r: 0.05,
                    g: 0.05,
                    b: 0.05,
                    a: 1.0,
                }),
                secondary_rep: Some(RgbaColor {
                    r: 0.1,
                    g: 0.1,
                    b: 0.1,
                    a: 1.0,
                }),
                disable_primary: false,
                disable_secondary: false,
                ..Default::default()
            },
            AppColorDef {
                list_index: 1,
                color_id: 9002,
                bit_index: Some(414),
                armor_scheme: Some(8002),
                primary_rep: Some(RgbaColor {
                    r: 0.9,
                    g: 0.1,
                    b: 0.1,
                    a: 1.0,
                }),
                secondary_rep: None,
                disable_primary: false,
                disable_secondary: true, // primary-only dye MUST preserve existing secondary!
                ..Default::default()
            },
            AppColorDef {
                list_index: 2,
                color_id: 9003,
                bit_index: Some(220),
                weapon_color: Some("RED".into()),
                ..Default::default()
            },
        ],
        by_bit_index: HashMap::from([(413, 0), (414, 1), (220, 2)]),
        by_color_id: HashMap::from([(9001, 0), (9002, 1), (9003, 2)]),
    };

    // Chest (10), Legs (11), Closed Helmet (12), Dye Dual (50), Dye Primary-Only (51),
    // Saber (60), Crystal (70), Tuning (80).
    catalog.appearances.insert(
        1010,
        CatalogAppearance {
            id: 1010,
            fqn: "ipp.chest".into(),
            slot: Some(Slot {
                slot: "chest".into(),
                model: 3001,
                material: Some(1),
                attachments: vec![99],
                hues: vec![],
            }),
            color_scheme: Some(1717265),
            fx_spec: None,
            fx_default_color: None,
        },
    );
    catalog.appearances.insert(
        1011,
        CatalogAppearance {
            id: 1011,
            fqn: "ipp.leg".into(),
            slot: Some(Slot {
                slot: "leg".into(),
                model: 3002,
                material: Some(1),
                attachments: vec![],
                hues: vec![],
            }),
            color_scheme: Some(1717265),
            fx_spec: None,
            fx_default_color: None,
        },
    );
    catalog.appearances.insert(
        1012,
        CatalogAppearance {
            id: 1012,
            fqn: "ipp.closed_helm".into(),
            slot: Some(Slot {
                slot: "face".into(),
                model: 3003,
                material: Some(1),
                attachments: vec![],
                hues: vec![],
            }),
            color_scheme: Some(1717265),
            fx_spec: None,
            fx_default_color: None,
        },
    );

    let mk_item =
        |id: u64, slot: Option<CatalogSlot>, ipp: Option<u64>, bit: Option<i32>| CatalogItem {
            id,
            fqn: format!("itm.test.{id}"),
            name: format!("Test Item {id}"),
            icon: String::new(),
            slot,
            con_slots: vec![],
            weapon_type: None,
            quality: 4,
            appearance_spec: ipp,
            appearance_by_class: vec![],
            weapon_appearance_spec: None,
            fx_spec: None,
            bone_name: None,
            color_bit_index: bit,
            enhancement_type: None,
            tuning_spec: None,
            legacy_color: None,
        };
    catalog
        .items
        .insert(10, mk_item(10, Some(CatalogSlot::Chest), Some(1010), None));
    catalog
        .items
        .insert(11, mk_item(11, Some(CatalogSlot::Legs), Some(1011), None));
    catalog
        .items
        .insert(12, mk_item(12, Some(CatalogSlot::Head), Some(1012), None));
    catalog.items.insert(50, mk_item(50, None, None, Some(413)));
    catalog.items.insert(51, mk_item(51, None, None, Some(414)));
    catalog.dyes.insert(
        50,
        CatalogDye {
            item_id: 50,
            fqn: "itm.dye.dual".into(),
            name: "Matte Black / Vulcan Black".into(),
            icon: String::new(),
            bit_index: 413,
            armor_scheme: Some(8001),
            primary_rep: None,
            secondary_rep: None,
            disable_primary: false,
            disable_secondary: false,
        },
    );
    catalog.dyes.insert(
        51,
        CatalogDye {
            item_id: 51,
            fqn: "itm.dye.primary_only".into(),
            name: "Primary Red Dye".into(),
            icon: String::new(),
            bit_index: 414,
            armor_scheme: Some(8002),
            primary_rep: None,
            secondary_rep: None,
            disable_primary: false,
            disable_secondary: true,
        },
    );

    let mut saber_item = mk_item(60, Some(CatalogSlot::MainHand), None, None);
    saber_item.weapon_appearance_spec = Some("saber_valiant".into());
    catalog.items.insert(60, saber_item);
    catalog.weapon_datatable.insert(
        "saber_valiant".into(),
        fmt_swtor::gom::outfits::WeaponAppearanceEntry {
            key: "saber_valiant".into(),
            weapon_type: Some(1),
            model: Some("\\art\\dynamic\\weapon\\model\\saber_high04_a01_v01.gr2".into()),
            fx_spec: Some("all_lightsaber_dynamic".into()),
            bone_name: Some("socket_saber".into()),
            default_color: Some("BLUE".into()),
            combat_stance: Some("Saber".into()),
            ..Default::default()
        },
    );
    catalog.crystals.insert(
        70,
        CatalogCrystal {
            item_id: 70,
            fqn: "itm.crystal.red".into(),
            name: "Red Crystal".into(),
            icon: String::new(),
            bit_index: Some(220),
            weapon_color: Some("RED".into()),
            primary_rep: None,
            legacy_color: None,
        },
    );
    catalog.tunings.insert(
        80,
        CatalogTuning {
            item_id: 80,
            fqn: "itm.tuning.creep".into(),
            name: "Creep Tuning".into(),
            icon: String::new(),
            epp_id: 999,
            epp_name: Some("epp.mtx.tuning.creep".into()),
        },
    );

    // Slot indexes & testrules.rul: closed helm suppresses hair & chest hoodup.
    catalog.slot_indexes.insert(
        "chest".into(),
        Index {
            folder: "resources/art/dynamic/chest".into(),
            entries: vec![IndexEntry {
                model: 3001,
                mesh: "chest.gr2".into(),
                materials: vec![(0, "chest.mat".into())],
                overrides: vec![],
                skin_material: None,
                skin_materials: vec![],
            }],
            attachments: vec![(99, "hoodup.gr2".into())],
        },
    );
    catalog.slot_tags.insert(
        "face".into(),
        SlotTagIndex {
            by_model: HashMap::from([(
                3003,
                SlotAssetTags {
                    id: 3003,
                    art_name: "jkhelmet15".into(),
                    tags: vec![],
                    attachments: vec![],
                },
            )]),
            attachment_names: HashMap::new(),
        },
    );
    catalog.slot_tags.insert(
        "chest".into(),
        SlotTagIndex {
            by_model: HashMap::new(),
            attachment_names: HashMap::from([(99, "hoodup".into())]),
        },
    );
    catalog.testrules = parse_test_rules(
        br#"<Rules>
          <Rule Slot="hair" Tags="helmetclosed"/>
          <Rule Slot="head" Tags="helmetclosed"/>
          <Rule Slot="chest" AttachmentName="hoodup" Tags="helmetclosed"/>
          <Group Name="helmetclosed" Tags="jkhelmet15"/>
        </Rules>"#,
    )
    .unwrap();
    let _ = TestRules::default();

    // Case A: Unify + chest dual dye + legs primary-only dye -> legs keep chest's secondary 555002!
    let mut slots = BTreeMap::new();
    slots.insert(OutfitSlot::Chest, Some(10));
    slots.insert(OutfitSlot::Legs, Some(11));
    slots.insert(OutfitSlot::Feet, Some(0)); // cleared -> undersuit boot 904
    slots.insert(OutfitSlot::MainHand, Some(60));

    let mut dyes = BTreeMap::new();
    dyes.insert(OutfitSlot::Chest, 50);
    dyes.insert(OutfitSlot::Legs, 51); // primary-only red (disable_secondary = true)

    let req = OutfitAssemblyRequest {
        origin: "jedi_knight".into(),
        species: "human".into(),
        gender: Gender::Female,
        look: vec![2, 1, 1, 1, 4, 3, 12, 3, 8],
        slots,
        dyes,
        mainhand_crystal: Some(70),
        mainhand_tuning: Some(80),
        unify_colors: true,
        hide_head: false,
        ..Default::default()
    };
    let res = assemble_outfit(&install, &catalog, &req).unwrap();
    assert_eq!(res.body_type, "bfn");
    assert_eq!(res.skeleton.as_deref(), Some("bfnnew_skeleton.gr2"));
    assert_eq!(res.slider_picks.len(), 9); // body + head + 7 sliders
    let chest = res.slots.iter().find(|s| s.app_slot == "chest").unwrap();
    assert_eq!(chest.color.primary_hue, Some(555001));
    assert_eq!(chest.color.secondary_hue, Some(555002));
    let legs = res.slots.iter().find(|s| s.app_slot == "leg").unwrap();
    assert_eq!(legs.color.primary_hue, Some(777001)); // replaced by primary-only dye
    assert_eq!(legs.color.secondary_hue, Some(555002)); // preserved unified secondary!
    let boots = res.slots.iter().find(|s| s.app_slot == "boot").unwrap();
    assert_eq!(boots.model, 904); // undersuit fallback!
    assert_eq!(
        res.mainhand.as_ref().unwrap().crystal_color_name.as_deref(),
        Some("RED")
    );
    assert_eq!(
        res.mainhand.as_ref().unwrap().tuning_fx_spec.as_deref(),
        Some("epp.mtx.tuning.creep")
    );

    // Case B: Closed helmet suppresses hair, head, and chest hoodup attachment; out-of-range look clamps!
    let mut helm_slots = BTreeMap::new();
    helm_slots.insert(OutfitSlot::Chest, Some(10));
    helm_slots.insert(OutfitSlot::Head, Some(12));
    let res_helm = assemble_outfit(
        &install,
        &catalog,
        &OutfitAssemblyRequest {
            origin: "jedi_knight".into(),
            species: "human".into(),
            gender: Gender::Female,
            look: vec![99, 99, 999, 0, 500, 1, 2, 3, 4],
            slots: helm_slots,
            hide_head: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(res_helm.body_type, "bfb"); // clamped to last body type
    assert!(res_helm.slots.iter().all(|s| s.app_slot != "hair"));
    assert!(res_helm.slots.iter().all(|s| s.app_slot != "head"));
    let chest_with_helm = res_helm
        .slots
        .iter()
        .find(|s| s.app_slot == "chest")
        .unwrap();
    assert!(!chest_with_helm.attachments.contains(&99)); // hoodup stripped!

    // Case C: `hide_head: true` keeps hair and biological head while hiding `"face"`.
    let mut hidden_helm_slots = BTreeMap::new();
    hidden_helm_slots.insert(OutfitSlot::Head, Some(12));
    let res_hidden = assemble_outfit(
        &install,
        &catalog,
        &OutfitAssemblyRequest {
            slots: hidden_helm_slots,
            hide_head: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(res_hidden.slots.iter().all(|s| s.app_slot != "face"));
    assert!(res_hidden.slots.iter().any(|s| s.app_slot == "head"));
    assert!(res_hidden.slots.iter().any(|s| s.app_slot == "hair"));

    // Case D: Zabrak faction split (`zabrak_rep` vs `zabrak_imp`).
    let zab_rep = assemble_outfit(
        &install,
        &catalog,
        &OutfitAssemblyRequest {
            origin: "jedi_knight".into(),
            species: "zabrak".into(),
            gender: Gender::Female,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(zab_rep.pcs_id, Some(200));

    let zab_imp = assemble_outfit(
        &install,
        &catalog,
        &OutfitAssemblyRequest {
            origin: "sith_warrior".into(),
            species: "zabrak".into(),
            gender: Gender::Male,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(zab_imp.pcs_id, Some(301));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn live_collection_set_valiant_jedi_and_chest_color_scheme() {
    let Some((_, catalog)) = live_catalog() else {
        eprintln!("skipping live archive test: OPENHERO_GAME_DIR not accessible");
        return;
    };

    // s17461397668971130108 -> Valiant Jedi Armor Set
    let set = catalog
        .collection_set(17_461_397_668_971_130_108)
        .expect("Valiant Jedi collection set present");
    let set_name = catalog.collection_set_name(set).unwrap_or_default();
    assert!(
        set_name.to_ascii_lowercase().contains("valiant jedi"),
        "expected Valiant Jedi name, got {set_name:?}"
    );
    assert!(
        set.associated_item_ids
            .contains(&16_140_959_299_840_032_755),
        "Valiant Jedi set should contain chest 16140959299840032755"
    );

    // 16140959299840032755 -> colorScheme 1717265
    let chest_item = catalog
        .item(16_140_959_299_840_032_755)
        .expect("Valiant Jedi chest present");
    assert_eq!(chest_item.slot, Some(CatalogSlot::Chest));
    let chest_ipp = catalog
        .item_appearance(chest_item.id, catalog.class_id("jedi_knight"))
        .expect("Valiant Jedi chest ipp.* present");
    assert_eq!(chest_ipp.color_scheme, Some(1_717_265));
    assert!(catalog.colorschemes.get(1_717_265).is_some());
}

#[test]
fn live_dye_matte_black_vulcan_black_and_look_sliders() {
    let Some((install, catalog)) = live_catalog() else {
        eprintln!("skipping live archive test: OPENHERO_GAME_DIR not accessible");
        return;
    };

    // 16140927905248648793 -> Matte Black / Vulcan Black dye
    let dye = catalog
        .dye(16_140_927_905_248_648_793)
        .expect("Matte Black / Vulcan Black dye present");
    assert!(
        dye.name.to_ascii_lowercase().contains("matte black")
            || dye.fqn.contains("matteblack_vulcanblack"),
        "unexpected dye name={} fqn={}",
        dye.name,
        dye.fqn
    );
    assert!(dye.armor_scheme.is_some());

    // Reference URL outfit assembly: look=2.1.1.1.4.3.12.3.8 + Human Female Jedi Knight + set + chest dye + unify + crystal + tuning
    let mut dyes = BTreeMap::new();
    dyes.insert(OutfitSlot::Chest, 16_140_927_905_248_648_793);

    let mut slots = BTreeMap::new();
    slots.insert(OutfitSlot::MainHand, Some(16_140_959_299_840_032_755)); // overridden below if weapon found

    // Pick a real lightsaber item from catalog for weapon/crystal/tuning verification.
    let saber_id = catalog
        .items
        .values()
        .find(|i| {
            i.slot == Some(CatalogSlot::MainHand)
                && i.weapon_appearance_spec
                    .as_deref()
                    .is_some_and(|s| s.contains("saber"))
        })
        .map(|i| i.id);
    if let Some(sid) = saber_id {
        slots.insert(OutfitSlot::MainHand, Some(sid));
    } else {
        slots.remove(&OutfitSlot::MainHand);
    }

    let tuning_id = catalog
        .tunings
        .get(&16_140_981_583_919_789_031)
        .filter(|t| t.epp_name.is_some())
        .map(|t| t.item_id)
        .or_else(|| {
            catalog
                .tunings
                .values()
                .find(|t| t.epp_name.is_some())
                .map(|t| t.item_id)
        });

    let req = OutfitAssemblyRequest {
        origin: "jedi_knight".into(),
        species: "human".into(),
        gender: Gender::Female,
        look: vec![2, 1, 1, 1, 4, 3, 12, 3, 8],
        set_id: Some(17_461_397_668_971_130_108),
        slots,
        dyes,
        mainhand_crystal: Some(16_141_025_974_960_682_219),
        mainhand_tuning: tuning_id,
        unify_colors: true,
        hide_head: false,
        drawn: true,
        ..Default::default()
    };

    let res = assemble_outfit(install, catalog, &req).expect("assemble reference outfit");
    assert_eq!(res.body_type, "bfn");
    assert!(res.head_model_id.is_some());
    assert_eq!(res.slider_picks.len(), 9);
    assert_eq!(res.skeleton.as_deref(), Some("bfnnew_skeleton.gr2"));

    let chest = res.slots.iter().find(|s| s.app_slot == "chest").unwrap();
    let leg = res.slots.iter().find(|s| s.app_slot == "leg").unwrap();
    assert_eq!(chest.color.dye_item_id, Some(16_140_927_905_248_648_793));
    assert_eq!(leg.color.primary_hue, chest.color.primary_hue);
    assert_eq!(leg.color.secondary_hue, chest.color.secondary_hue);

    if let Some(mh) = &res.mainhand {
        assert_eq!(mh.crystal_item_id, Some(16_141_025_974_960_682_219));
        assert!(mh.crystal_color_name.is_some());
        if let Some(tid) = tuning_id {
            assert_eq!(mh.tuning_item_id, Some(tid));
            assert!(mh.tuning_fx_spec.is_some());
        }
    }

    // hide_head removes `"face"` and preserves `"head"`.
    let hidden = assemble_outfit(
        install,
        catalog,
        &OutfitAssemblyRequest {
            hide_head: true,
            ..req.clone()
        },
    )
    .unwrap();
    assert!(hidden.slots.iter().all(|s| s.app_slot != "face"));
    assert!(hidden.slots.iter().any(|s| s.app_slot == "head"));

    // Out-of-range sliders clamp cleanly with zero panics.
    let clamped = assemble_outfit(
        install,
        catalog,
        &OutfitAssemblyRequest {
            look: vec![99, 99, 999, 999, 999, 999, 999, 999, 999],
            ..req
        },
    )
    .unwrap();
    assert_eq!(clamped.body_type, "bfb");

    // Closed helmet from testrules suppresses hair & facehair.
    if let Some(closed_tag_group) = catalog.testrules.groups.get("helmetclosed")
        && let Some(face_tags) = catalog.slot_tags.get("face")
        && let Some((&closed_model, _)) = face_tags
            .by_model
            .iter()
            .find(|(_, info)| closed_tag_group.contains(&info.art_name))
        && let Some(closed_item) = catalog.items.values().find(|item| {
            item.slot == Some(CatalogSlot::Head)
                && catalog
                    .item_appearance(item.id, None)
                    .and_then(|a| a.slot.as_ref())
                    .is_some_and(|s| s.model == closed_model)
        })
    {
        let mut helm_slots = BTreeMap::new();
        helm_slots.insert(OutfitSlot::Head, Some(closed_item.id));
        let helm_res = assemble_outfit(
            install,
            catalog,
            &OutfitAssemblyRequest {
                origin: "jedi_knight".into(),
                species: "human".into(),
                gender: Gender::Female,
                look: vec![2, 1, 1, 1, 4, 3, 12, 3, 8],
                slots: helm_slots,
                hide_head: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(helm_res.hidden_slots.contains("hair"));
        assert!(helm_res.slots.iter().all(|s| s.app_slot != "hair"));
        assert!(helm_res.slots.iter().all(|s| s.app_slot != "facehair"));
    }
}

#[test]
fn regression_npc_npp_nested_candidates_class_aliases_wearer_vs_npc_and_unify_no_chest() {
    use fmt_swtor::appearance::Appearance;
    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use swtor_world::designer_catalog::{
        CatalogNpc, NpcEquipmentEntry, extract_npc_npp_candidates,
    };

    let tmp = std::env::temp_dir().join(format!(
        "openhero_m2_regression_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("Assets")).unwrap();
    let install = Install::open(&tmp).unwrap();

    // 1. Regression: `npc.* -> npp.*` resolution when a non-appearance Ref precedes
    //    a nested `npp.*` Ref inside List/Object fields, and skipping IDs < 0xe000_...
    let non_gom_id = 42u64;
    let non_npp_gom_id = 0xe000_0000_0000_0001u64;
    let real_npp_id = 0xe000_0000_0000_0002u64;
    let npc_id = 0xe000_0000_0000_0003u64;

    let npc_fields = Fields {
        header_ids: vec![],
        class: 0,
        fields: vec![
            Field {
                id: 1,
                kind: 0,
                value: Value::Ref(non_gom_id),
            },
            Field {
                id: 2,
                kind: 0,
                value: Value::Ref(non_npp_gom_id),
            },
            Field {
                id: 3,
                kind: 0,
                value: Value::List(vec![Value::Object(vec![Field {
                    id: 4,
                    kind: 0,
                    value: Value::Ref2(real_npp_id),
                }])]),
            },
        ],
    };
    let candidates = extract_npc_npp_candidates(&npc_fields);

    let mut catalog = DesignerCatalog::default();
    catalog.npcs.insert(
        non_npp_gom_id,
        CatalogNpc {
            id: non_npp_gom_id,
            fqn: "class.pc.other".into(),
            is_npp: false,
            npp_candidates: vec![],
            appearance: None,
            equipment: vec![],
        },
    );
    catalog.npcs.insert(
        real_npp_id,
        CatalogNpc {
            id: real_npp_id,
            fqn: "npp.companion.test".into(),
            is_npp: true,
            npp_candidates: vec![],
            appearance: Some(Box::new(Appearance {
                body_type: "bma".into(),
                slots: vec![
                    Slot {
                        slot: "head".into(),
                        model: 8001,
                        material: None,
                        attachments: vec![],
                        hues: vec![],
                    },
                    Slot {
                        slot: "hair".into(),
                        model: 8002,
                        material: None,
                        attachments: vec![],
                        hues: vec![],
                    },
                    Slot {
                        slot: "chest".into(),
                        model: 9010,
                        material: Some(2),
                        attachments: vec![],
                        hues: vec![111, 222],
                    },
                    Slot {
                        slot: "leg".into(),
                        model: 9011,
                        material: Some(3),
                        attachments: vec![],
                        hues: vec![333, 444],
                    },
                ],
            })),
            equipment: vec![],
        },
    );
    catalog.npcs.insert(
        npc_id,
        CatalogNpc {
            id: npc_id,
            fqn: "npc.companion.test".into(),
            is_npp: false,
            npp_candidates: candidates,
            appearance: None,
            equipment: vec![NpcEquipmentEntry {
                body_type: None,
                melee: Some(777),
                melee_offhand: None,
                ranged: None,
                ranged_offhand: None,
            }],
        },
    );

    let (resolved_npc_app, resolved_equip) = catalog
        .npc_appearance(npc_id)
        .expect("nested npp.* candidate should resolve past non-npp Ref");
    assert_eq!(resolved_npc_app.body_type, "bma");
    assert_eq!(resolved_equip.len(), 1);

    // 2. Regression: `class_id` maps `sith_inquisitor` -> `class.pc.sith_sorcerer`
    //    and `agent` -> `class.pc.spy`.
    catalog
        .class_ids
        .insert("class.pc.sith_sorcerer".into(), 501);
    catalog.class_ids.insert("class.pc.spy".into(), 502);
    assert_eq!(catalog.class_id("sith_inquisitor"), Some(501));
    assert_eq!(catalog.class_id("agent"), Some(502));
    assert_eq!(catalog.class_id("imperial_agent"), Some(502));

    // Per-class `itmAppearanceSpecByPlayerClass` check with `sith_inquisitor` and `agent`.
    catalog.appearances.insert(
        6001,
        CatalogAppearance {
            id: 6001,
            fqn: "ipp.default_leg".into(),
            slot: Some(Slot {
                slot: "leg".into(),
                model: 4001,
                material: Some(1),
                attachments: vec![],
                hues: vec![],
            }),
            color_scheme: Some(1717265),
            fx_spec: None,
            fx_default_color: None,
        },
    );
    catalog.appearances.insert(
        6002,
        CatalogAppearance {
            id: 6002,
            fqn: "ipp.inquisitor_leg".into(),
            slot: Some(Slot {
                slot: "leg".into(),
                model: 4002,
                material: Some(1),
                attachments: vec![],
                hues: vec![],
            }),
            color_scheme: Some(1717265),
            fx_spec: None,
            fx_default_color: None,
        },
    );
    catalog.appearances.insert(
        6003,
        CatalogAppearance {
            id: 6003,
            fqn: "ipp.agent_leg".into(),
            slot: Some(Slot {
                slot: "leg".into(),
                model: 4003,
                material: Some(1),
                attachments: vec![],
                hues: vec![],
            }),
            color_scheme: Some(1717265),
            fx_spec: None,
            fx_default_color: None,
        },
    );
    catalog.items.insert(
        701,
        CatalogItem {
            id: 701,
            fqn: "itm.class_aware_leg".into(),
            name: "Class Aware Leg".into(),
            icon: String::new(),
            slot: Some(CatalogSlot::Legs),
            con_slots: vec![13],
            weapon_type: None,
            quality: 4,
            appearance_spec: Some(6001),
            appearance_by_class: vec![(501, 6002), (502, 6003)],
            weapon_appearance_spec: None,
            fx_spec: None,
            bone_name: None,
            color_bit_index: None,
            enhancement_type: None,
            tuning_spec: None,
            legacy_color: None,
        },
    );
    catalog.items.insert(
        777,
        CatalogItem {
            id: 777,
            fqn: "itm.npc_saber".into(),
            name: "NPC Saber".into(),
            icon: String::new(),
            slot: Some(CatalogSlot::MainHand),
            con_slots: vec![3],
            weapon_type: None,
            quality: 4,
            appearance_spec: None,
            appearance_by_class: vec![],
            weapon_appearance_spec: Some("saber_npc".into()),
            fx_spec: None,
            bone_name: None,
            color_bit_index: None,
            enhancement_type: None,
            tuning_spec: None,
            legacy_color: None,
        },
    );

    // 3. Regression: `npc_id: Some(..), wearer_npc: None` keeps designer's `pcs.*`
    //    body/head/hair while overlaying NPC gear slots and weapons, whereas
    //    `wearer_npc: Some(..)` replaces body/head/non-gear slots.
    catalog.backgrounds = vec![
        BackgroundRow {
            id: 1,
            name: "bgd.sith_inquisitor.human".into(),
            origin: "sith_inquisitor".into(),
            species: "human".into(),
            female_pcs: Some(100),
            male_pcs: Some(100),
            ..Default::default()
        },
        BackgroundRow {
            id: 2,
            name: "bgd.agent.human".into(),
            origin: "agent".into(),
            species: "human".into(),
            female_pcs: Some(100),
            male_pcs: Some(100),
            ..Default::default()
        },
    ];
    let mut pcs_opts = BTreeMap::new();
    pcs_opts.insert(
        1,
        Choice {
            slot: Slot {
                slot: "head".into(),
                model: 5001,
                material: None,
                attachments: vec![],
                hues: vec![],
            },
            weight: 1,
        },
    );
    pcs_opts.insert(
        10,
        Choice {
            slot: Slot {
                slot: "hair".into(),
                model: 5002,
                material: None,
                attachments: vec![],
                hues: vec![],
            },
            weight: 1,
        },
    );
    pcs_opts.insert(
        11,
        Choice {
            slot: Slot {
                slot: "hair".into(),
                model: 5003,
                material: None,
                attachments: vec![],
                hues: vec![],
            },
            weight: 1,
        },
    );
    catalog.pcs_sliders.insert(
        100,
        Sliders {
            bodies: vec![
                Body {
                    code: "bfs".into(),
                    heads: vec![1],
                    weight: 1,
                },
                Body {
                    code: "bfn".into(),
                    heads: vec![1],
                    weight: 1,
                },
            ],
            options: pcs_opts,
            per_head: HashMap::new(),
            names: HashMap::new(),
        },
    );

    let npc_gear_only = assemble_outfit(
        &install,
        &catalog,
        &OutfitAssemblyRequest {
            origin: "sith-inquisitor".into(),
            species: "human".into(),
            gender: Gender::Female,
            look: vec![2, 1, 2],
            npc_id: Some(npc_id),
            wearer_npc: None,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(npc_gear_only.body_type, "bfn");
    assert_eq!(npc_gear_only.head_model_id, Some(5001));
    assert_eq!(
        npc_gear_only
            .slots
            .iter()
            .find(|s| s.app_slot == "hair")
            .map(|s| s.model),
        Some(5003)
    );
    assert_eq!(
        npc_gear_only
            .slots
            .iter()
            .find(|s| s.app_slot == "chest")
            .map(|s| s.model),
        Some(9010)
    );
    assert_eq!(
        npc_gear_only.mainhand.as_ref().map(|w| w.item_id),
        Some(777)
    );

    let wearer_override = assemble_outfit(
        &install,
        &catalog,
        &OutfitAssemblyRequest {
            origin: "sith-inquisitor".into(),
            species: "human".into(),
            gender: Gender::Female,
            look: vec![2, 1, 2],
            npc_id: None,
            wearer_npc: Some(npc_id),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(wearer_override.body_type, "bma");
    assert_eq!(wearer_override.head_model_id, Some(8001));
    assert_eq!(
        wearer_override
            .slots
            .iter()
            .find(|s| s.app_slot == "hair")
            .map(|s| s.model),
        Some(8002)
    );

    // 4. Regression: `unify_colors: true` with no equipped chest armor item
    //    skips unification and preserves each armor slot's natural `colorScheme`
    //    (also verifying `sith_inquisitor` and `agent` per-class `ipp.*` selection!).
    catalog.undersuit = vec![Undersuit {
        slot: "chest".into(),
        male: (901, Some(1)),
        female: (902, Some(2)),
    }];
    catalog.colorschemes = ColorSchemeIndex::parse_str(
        r#"<Assets>
          <Asset><ID>1717265</ID><ArtName>cs_leg</ArtName><CustomData><ColorScheme>
            <Name>cs_leg</Name><Guid>1717265</Guid>
            <slot name="leg" primary="1702691" secondary="1717295" />
          </ColorScheme></CustomData></Asset>
        </Assets>"#,
    );

    let mut slots_no_chest = BTreeMap::new();
    slots_no_chest.insert(OutfitSlot::Legs, Some(701));

    let res_inq = assemble_outfit(
        &install,
        &catalog,
        &OutfitAssemblyRequest {
            origin: "sith_inquisitor".into(),
            species: "human".into(),
            gender: Gender::Female,
            slots: slots_no_chest.clone(),
            unify_colors: true,
            ..Default::default()
        },
    )
    .unwrap();
    let leg_inq = res_inq.slots.iter().find(|s| s.app_slot == "leg").unwrap();
    assert_eq!(leg_inq.model, 4002);
    assert!(!leg_inq.color.unified_from_chest);
    assert_eq!(leg_inq.color.primary_hue, Some(1702691));
    assert_eq!(leg_inq.color.secondary_hue, Some(1717295));

    let res_agent = assemble_outfit(
        &install,
        &catalog,
        &OutfitAssemblyRequest {
            origin: "agent".into(),
            species: "human".into(),
            gender: Gender::Female,
            slots: slots_no_chest,
            unify_colors: true,
            ..Default::default()
        },
    )
    .unwrap();
    let leg_agent = res_agent
        .slots
        .iter()
        .find(|s| s.app_slot == "leg")
        .unwrap();
    assert_eq!(leg_agent.model, 4003);

    let _ = std::fs::remove_dir_all(&tmp);
}
