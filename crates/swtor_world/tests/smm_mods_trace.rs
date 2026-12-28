use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fmt_swtor::gom::fields::{Field, Value};
use swtor_world::appearance::appearance_for_record;
use swtor_world::catalog::PrototypeCatalog;
use swtor_world::designer_catalog::DesignerCatalog;
use swtor_world::music::{MusicBank, clear_music_media_cache, read_track_ogg};
use swtor_world::sfx::SoundBanks;
use tor_vfs::Install;

const SMM_DIR: &str = "/run/media/system/SSD2/Games/SWTOR Mod Manager";

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}_{nanos}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn link_or_copy_zip(src: &Path, dst_dir: &Path) {
    let dst = dst_dir.join(src.file_name().unwrap());
    #[cfg(unix)]
    if std::os::unix::fs::symlink(src, &dst).is_ok() {
        return;
    }
    std::fs::copy(src, &dst).unwrap();
}

fn write_store_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut data = Vec::new();
    let mut central = Vec::new();
    for (name, body) in entries {
        let offset = data.len() as u32;
        let name_b = name.as_bytes();
        let size = body.len() as u32;
        data.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        data.extend_from_slice(&20u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&size.to_le_bytes());
        data.extend_from_slice(&size.to_le_bytes());
        data.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(name_b);
        data.extend_from_slice(body);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_b);
    }
    let cd_offset = data.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    data.extend_from_slice(&central);
    data.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&count.to_le_bytes());
    data.extend_from_slice(&count.to_le_bytes());
    data.extend_from_slice(&cd_size.to_le_bytes());
    data.extend_from_slice(&cd_offset.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    std::fs::write(path, data).unwrap();
}

fn collect_refs(fields: &[Field], out: &mut HashSet<u64>) {
    fn walk(v: &Value, out: &mut HashSet<u64>) {
        match v {
            Value::Ref(id) | Value::Ref2(id) => {
                out.insert(*id);
            }
            Value::List(items) => items.iter().for_each(|i| walk(i, out)),
            Value::Map(entries) => entries.iter().for_each(|(k, v)| {
                walk(k, out);
                walk(v, out);
            }),
            Value::Object(inner) => inner.iter().for_each(|f| walk(&f.value, out)),
            _ => {}
        }
    }
    for f in fields {
        walk(&f.value, out);
    }
}

#[test]
fn trace_emperors_guard_npp_and_npc_overrides() {
    let Some(root) = Install::find() else {
        return;
    };
    let zip = Path::new(SMM_DIR).join("Emperors Guard.zip");
    if !zip.is_file() {
        return;
    }

    let ov = TempDir::new("oh_trace_emp_guard");
    let install = Install::open(&root).unwrap();
    install.set_profile_path(None);
    install.set_override_dir(Some(ov.path().to_path_buf()));
    let catalog = PrototypeCatalog::new(&install);

    let npp_fqn = "npp.location.corellia.world_arc.imperial.industrial_collapse.commander_jastal";
    let npc_fqn =
        "npc.location.open_worlds.class.sith_warrior.chapter_3.retribution.dark_honor_guard_cine2";
    let npc_id = 16_140_916_186_593_307_571_u64;

    let base_app = appearance_for_record(&install, &catalog, npp_fqn).unwrap();
    let base_chest = base_app.slot("chest").expect("base chest slot");
    assert_eq!(base_chest.model, 1_142_778);

    let base_npc = catalog.fields_by_name(&install, npc_fqn).unwrap();
    let mut base_refs = HashSet::new();
    collect_refs(&base_npc.fields, &mut base_refs);
    assert!(base_refs.contains(&16_141_083_719_023_324_551));

    link_or_copy_zip(&zip, ov.path());
    install.rescan_overrides();
    catalog.clear_caches();

    let fqns = install.node_override_fqns();
    let npp_count = fqns.iter().filter(|f| f.starts_with("npp.")).count();
    let npc_count = fqns.iter().filter(|f| f.starts_with("npc.")).count();
    assert_eq!(npp_count, 59);
    assert_eq!(npc_count, 12);

    let mod_app = appearance_for_record(&install, &catalog, npp_fqn).unwrap();
    let mod_chest = mod_app.slot("chest").expect("mod chest slot");
    assert_eq!(mod_chest.model, 3_054_864);
    assert_eq!(mod_chest.material, Some(3_054_879));
    assert_eq!(mod_chest.attachments.len(), 5);

    let mod_npc_by_name = catalog.fields_by_name(&install, npc_fqn).unwrap();
    let (got_name, mod_npc_by_id) = catalog.fields_and_name_by_id(&install, npc_id).unwrap();
    assert_eq!(got_name, npc_fqn);

    let mut mod_refs = HashSet::new();
    collect_refs(&mod_npc_by_name.fields, &mut mod_refs);
    assert!(mod_refs.contains(&16_140_966_259_949_758_416));
    let mut mod_refs_id = HashSet::new();
    collect_refs(&mod_npc_by_id.fields, &mut mod_refs_id);
    assert!(mod_refs_id.contains(&16_140_966_259_949_758_416));
}

#[test]
fn trace_reforged_mandalorians_ipp_by_id_and_designer_catalog() {
    let Some(root) = Install::find() else {
        return;
    };
    let zip = Path::new(SMM_DIR).join("Reforged Mandalorians.zip");
    if !zip.is_file() {
        return;
    }

    let ov = TempDir::new("oh_trace_reforged_mando");
    let install = Install::open(&root).unwrap();
    install.set_profile_path(None);
    install.set_override_dir(Some(ov.path().to_path_buf()));

    let ipp_id = 16_140_974_273_438_012_663_u64;
    let ipp_fqn = "ipp.class.bh.bis.rheal.t5x2.legs";

    let catalog = PrototypeCatalog::new(&install);
    let (base_name, base_ipp_fields) = catalog.fields_and_name_by_id(&install, ipp_id).unwrap();
    assert_eq!(base_name, ipp_fqn);
    let base_slot = fmt_swtor::appearance::slot_record(&base_ipp_fields).expect("base ipp slot");

    link_or_copy_zip(&zip, ov.path());
    install.rescan_overrides();
    catalog.clear_caches();

    let fqns = install.node_override_fqns();
    let ipp_count = fqns.iter().filter(|f| f.starts_with("ipp.")).count();
    let npp_count = fqns.iter().filter(|f| f.starts_with("npp.")).count();
    assert_eq!(ipp_count, 545);
    assert_eq!(npp_count, 265);

    let (got_name, ipp_fields) = catalog.fields_and_name_by_id(&install, ipp_id).unwrap();
    assert_eq!(got_name, ipp_fqn);
    let mod_slot = fmt_swtor::appearance::slot_record(&ipp_fields).expect("mod ipp slot");
    assert_ne!(mod_slot.model, base_slot.model);

    let designer = DesignerCatalog::load(&install).unwrap();
    let app = designer
        .appearances
        .get(&ipp_id)
        .expect("ipp in DesignerCatalog");
    assert_eq!(app.fqn, ipp_fqn);
    assert_eq!(app.slot.as_ref(), Some(&mod_slot));
}

#[test]
fn trace_jedi_robes_boltstrom_and_lana_zips() {
    let Some(root) = Install::find() else {
        return;
    };
    let jedi_zip = Path::new(SMM_DIR).join("Jedi Robes Complete.zip");
    let bolt_zip = Path::new(SMM_DIR).join("BOLTSTORM_RAPIDFIRE_SWAP.zip");
    let lana_zip = Path::new(SMM_DIR).join("Lana Classic Head.zip");
    if !jedi_zip.is_file() || !bolt_zip.is_file() || !lana_zip.is_file() {
        return;
    }

    let ov = TempDir::new("oh_trace_hybrid_zips");
    link_or_copy_zip(&jedi_zip, ov.path());
    link_or_copy_zip(&bolt_zip, ov.path());
    link_or_copy_zip(&lana_zip, ov.path());

    let install = Install::open(&root).unwrap();
    install.set_profile_path(None);
    install.set_override_dir(Some(ov.path().to_path_buf()));

    let pkgs = install.packages();
    let jedi = pkgs
        .iter()
        .find(|p| p.id() == "jedi-robes-complete")
        .expect("Jedi Robes Complete package");
    assert_eq!(jedi.file_count, 108);
    assert_eq!(jedi.node_override_count, 631);

    let fqns = install.node_override_fqns();
    let jedi_npp = fqns.iter().filter(|f| f.starts_with("npp.")).count();
    let jedi_ipp = fqns.iter().filter(|f| f.starts_with("ipp.")).count();
    assert_eq!(jedi_npp, 628);
    assert_eq!(jedi_ipp, 3);

    let bolt = pkgs
        .iter()
        .find(|p| p.id() == "boltstorm_rapidfire_swap")
        .expect("BOLTSTORM_RAPIDFIRE_SWAP package");
    assert!(bolt.node_override_count > 0 || bolt.file_count > 0);

    let lana = pkgs
        .iter()
        .find(|p| p.id() == "lana-classic-head")
        .expect("Lana Classic Head package");
    assert!(lana.file_count > 0);

    let overridden = install.overridden();
    let jedi_entries: Vec<u64> = overridden
        .iter()
        .filter_map(|(h, loose)| match &loose.source {
            tor_vfs::overrides::OverrideSource::ZipEntry { zip_path, .. }
                if zip_path.file_name().and_then(|n| n.to_str())
                    == Some("Jedi Robes Complete.zip") =>
            {
                Some(*h)
            }
            _ => None,
        })
        .collect();
    assert!(
        !jedi_entries.is_empty(),
        "Jedi Robes Complete assets should resolve in install.overridden()"
    );
    assert!(!install.read_hash(jedi_entries[0]).unwrap().unwrap().is_empty());

    if bolt.file_count > 0 {
        let bolt_hash = overridden
            .iter()
            .find_map(|(h, loose)| match &loose.source {
                tor_vfs::overrides::OverrideSource::ZipEntry { zip_path, .. }
                    if zip_path.file_name().and_then(|n| n.to_str())
                        == Some("BOLTSTORM_RAPIDFIRE_SWAP.zip") =>
                {
                    Some(*h)
                }
                _ => None,
            })
            .expect("BOLTSTORM_RAPIDFIRE_SWAP asset should resolve in install.overridden()");
        assert!(!install.read_hash(bolt_hash).unwrap().unwrap().is_empty());
    }

    let lana_overridden = overridden.iter().any(|(_, loose)| {
        matches!(
            &loose.source,
            tor_vfs::overrides::OverrideSource::ZipEntry { zip_path, .. }
                if zip_path.file_name().and_then(|n| n.to_str()) == Some("Lana Classic Head.zip")
        )
    });
    assert!(
        !lana_overridden,
        "unmanifested Lana Classic Head.zip should not resolve without a filename index"
    );

    let lana_unmatched = install
        .override_notices()
        .into_iter()
        .filter(|n| {
            matches!(
                n,
                tor_vfs::Notice::OverrideUnmatched { file }
                    if file.to_string_lossy().contains("Lana Classic Head.zip")
            )
        })
        .count();
    assert_eq!(
        lana_unmatched, lana.file_count,
        "Lana Classic Head.zip should emit OverrideUnmatched for each unmapped entry"
    );
}

#[test]
fn trace_synthetic_replacehash_and_replacewem_against_live_tor() {
    let Some(root) = Install::find() else {
        return;
    };
    let ov = TempDir::new("oh_trace_synth_hash_wem");
    let install = Arc::new(Install::open(&root).unwrap());
    install.set_profile_path(None);
    install.set_override_dir(Some(ov.path().to_path_buf()));

    // 1. Pick a real archive hash to override with `replacehash`.
    let target_path = "/resources/art/dynamic/testrules.rul";
    let target_hash = tor_vfs::hash::game_path_hash(target_path);
    let ph = target_hash as u32;
    let sh = (target_hash >> 32) as u32;
    let hash_spec = format!("{ph:08X}_{sh:08X}");

    // 2. Extract two real WEMs from live music/sound banks for `replacewem`.
    let music_bank = MusicBank::load(&install).unwrap();
    let zone_tracks = music_bank.resolve_cue("playmusic_background_calm");
    let Some(&src_track) = zone_tracks.first() else {
        return;
    };
    let alt_tracks = music_bank.resolve_cue("playmusic_action_combat_default");
    let Some(&alt_track) = alt_tracks.first() else {
        return;
    };
    let alt_wem_path = format!("/resources/bnk2/streamed/{}.wem", alt_track.source_id);
    let Some(Ok(alt_wem_bytes)) = install.read(&alt_wem_path) else {
        return;
    };
    let alt_wem_bytes = alt_wem_bytes.into_owned();

    let sfx_banks = SoundBanks::load_from_install(install.clone()).unwrap();
    let sfx_choices = sfx_banks.event("play_weapon_melee_righthand_swing_normal");
    let Some(sfx_ref) = sfx_choices.into_iter().flatten().next() else {
        return;
    };

    let manifest = format!(
        "replacehash {hash_spec} files/custom.rul\n\
         replacewem {} files/alt.wem\n\
         replacewem {} {}\n",
        src_track.source_id, sfx_ref.source, alt_track.source_id
    );
    write_store_zip(
        &ov.path().join("synth_mod.zip"),
        &[
            ("settings.txt", manifest.as_bytes()),
            ("files/custom.rul", b"<TestRules/>"),
            ("files/alt.wem", &alt_wem_bytes),
        ],
    );

    install.rescan_overrides();
    sfx_banks.clear_media_cache();
    clear_music_media_cache();

    assert_eq!(
        install.read_hash(target_hash).unwrap().unwrap().as_ref(),
        b"<TestRules/>"
    );

    let music_ogg = read_track_ogg(&install, src_track).unwrap();
    assert!(music_ogg.starts_with(b"OggS"));

    let sfx_ogg = sfx_banks.ogg(&install, sfx_ref).unwrap();
    assert!(sfx_ogg.starts_with(b"OggS"));
}
