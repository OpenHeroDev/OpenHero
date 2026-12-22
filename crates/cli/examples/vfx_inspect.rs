//! Inspects the exact epp -> fxspec -> prt/gr2/mat resolution for key player
//! abilities so we can see every single dropped, mis-attached, or mis-scaled FX.

use fmt_swtor::gom::epp;
use std::path::PathBuf;
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;

fn main() {
    let game_dir = PathBuf::from(std::env::var("OPENHERO_GAME_DIR").unwrap_or_else(|_| {
        "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic"
            .to_string()
    }));
    let install = Install::open(&game_dir).expect("open install");
    let catalog = PrototypeCatalog::with_abilities(&install);

    let queries = [
        "abl.jedi_consular.project",
        "abl.jedi_consular.telekinetic_throw",
        "abl.jedi_consular.force_wave",
        "abl.jedi_consular.force_quake",
        "abl.jedi_consular.double_strike",
        "abl.jedi_consular.saber_strike",
        "abl.jedi_knight.force_leap",
        "abl.jedi_knight.blade_storm",
        "abl.jedi_knight.slash",
    ];

    for q in queries {
        let Ok(fields) = catalog.fields_by_name(&install, q) else {
            println!("ABILITY {q}: NOT FOUND");
            continue;
        };
        let scripts = epp::ability_scripts(&fields.fields);
        println!("\n============================================================");
        println!("ABILITY {q} ({} epp scripts)", scripts.len());
        for sname in &scripts {
            let Ok(sf) = catalog.fields_by_name(&install, sname) else {
                println!("  EPP {sname}: NOT FOUND");
                continue;
            };
            let sc = epp::read(&sf.fields);
            println!(
                "  EPP {sname}: steps={}, actions={}, effects={}, stops={}, cond_steps={}",
                sc.steps,
                sc.actions.len(),
                sc.effects.len(),
                sc.stop_effects.len(),
                sc.step_conditions.len()
            );
            for fx in &sc.effects {
                let conds = sc.conditions_of(fx.step);
                let cond_str: Vec<String> = conds
                    .iter()
                    .map(|c| format!("c{}({:?})", c.kind, c.int_values))
                    .collect();
                let res = swtor_combat_data::fx::resolve(&install, &fx.fx, fx.on_projectile_hit);
                match res {
                    Some(r) => {
                        println!(
                            "    step={} trig={:?} hit={} fx={:?} caster={:?}/{:?} target={:?}/{:?} conds=[{}] => emit={} mod={} proj={} light={} zap={} dummy={} tr={} arc={} timeout={:.2}",
                            fx.step,
                            fx.trigger,
                            fx.on_projectile_hit,
                            fx.fx,
                            fx.fx_caster_role,
                            fx.caster_bone,
                            fx.fx_target_role,
                            fx.target_bone,
                            cond_str.join(","),
                            r.emitters.len(),
                            r.models.len(),
                            r.projectors.len(),
                            r.lights.len(),
                            r.lightning.len(),
                            r.dummies.len(),
                            r.transformers.len(),
                            r.arcs.len(),
                            r.master_timeout,
                        );
                        for e in &r.emitters {
                            let leaf = e.leaf_particle_spec();
                            let mut seed = 1u32;
                            let life = leaf
                                .and_then(|s| s.life_span.as_ref())
                                .map(|p| p.get(0.0, &mut seed, 0.0) * e.lifespan_modifier)
                                .unwrap_or(0.0);
                            let u_pivot = leaf
                                .and_then(|s| s.u_pivot.as_ref())
                                .map_or(0.0, |p| p.get(0.0, &mut seed, 0.0));
                            let v_pivot = leaf
                                .and_then(|s| s.v_pivot.as_ref())
                                .map_or(0.0, |p| p.get(0.0, &mut seed, 0.0));
                            println!(
                                "      EMIT name={:?} attach={:?}/bone={:?}/node={:?} cnt={} freq={:.3} life={:.2} scale={:?} base={:?} size0={:.3} tex={:?} add={} trail={} pivot=({:.2},{:.2})",
                                e.name,
                                e.attach_target,
                                e.attach_bone,
                                e.attach_to_node,
                                e.count,
                                e.emit_frequency,
                                life,
                                e.scale,
                                e.base_scale,
                                e.size.sample(0.0),
                                e.texture,
                                e.additive,
                                e.do_trail,
                                u_pivot,
                                v_pivot,
                            );
                        }
                        for m in &r.models {
                            println!(
                                "      MODEL name={:?} res={:?} attach={:?}/bone={:?}/node={:?} scale={:?} dur={:.2} tex={:?} blend={:?} mats={}",
                                m.name,
                                m.resource,
                                m.attach_target,
                                m.attach_bone,
                                m.attach_to_node,
                                m.scale,
                                m.duration,
                                m.diffuse_texture,
                                m.blend,
                                m.materials.len(),
                            );
                        }
                        for p in &r.projectors {
                            println!(
                                "      PROJ name={:?} shape={:?} attach={:?}/bone={:?} scale={:?} dur={:.2} tex={:?} add={}",
                                p.name,
                                p.projection_shape,
                                p.attach_target,
                                p.attach_bone,
                                p.scale,
                                p.duration,
                                p.texture,
                                p.additive,
                            );
                        }
                    }
                    None => {
                        if fx.fx != epp::SOUND_FX {
                            println!(
                                "    step={} trig={:?} fx={:?} => FAILED TO RESOLVE (proj_spd={:?})",
                                fx.step, fx.trigger, fx.fx, fx.projectile_speed
                            );
                        }
                    }
                }
            }
        }
    }
}
