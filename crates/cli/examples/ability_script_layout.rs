//! Prints, for each named ability, every appearance script it names, where
//! it is named, and each script's steps: their triggers, conditions and
//! commands. Used to trace abilities through the appearance script runner.
//!
//! cargo run --release -p cli --example ability_script_layout -- abl.sith_inquisitor.force_lightning ...

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    for name in std::env::args().skip(1) {
        let Ok(fields) = catalog.fields_by_name(&install, &name) else {
            println!("{name}: not found");
            continue;
        };
        let ability = swtor_combat_data::abilities::Ability::from_record(&name, &fields)
            .with_effects(&source);
        println!("== {name}");
        for src in &ability.appearances {
            println!("  {} from {:?}", src.script, src.origin);
        }
        for script in &ability.scripts {
            let Ok(sf) = catalog.fields_by_name(&install, script) else {
                continue;
            };
            let s = fmt_swtor::gom::epp::read(&sf.fields);
            println!("  -- {script}: {} steps", s.steps);
            println!("     notes {:?}", s.triggers_oneshot);
            if !s.repeatable_steps.is_empty() {
                println!("     repeatable {:?}", s.repeatable_steps);
            }
            if !s.triggers_target_note.is_empty() {
                println!("     target notes {:?}", s.triggers_target_note);
            }
            if !s.guaranteed_steps.is_empty() {
                println!("     guaranteed {:?}", s.guaranteed_steps);
            }
            if !s.on_appearance_end_steps.is_empty() {
                println!("     end {:?}", s.on_appearance_end_steps);
            }
            if !s.projectile_collide_by_name.is_empty() {
                println!("     collide {:?}", s.projectile_collide_by_name);
            }
            if !s.projectile_near_by_name.is_empty() {
                println!("     near {:?}", s.projectile_near_by_name);
            }
            if !s.projectile_timeout_by_name.is_empty() {
                println!("     timeout {:?}", s.projectile_timeout_by_name);
            }
            for (st, c) in &s.step_conditions {
                let v: Vec<String> = c
                    .iter()
                    .map(|c| format!("{} {:?} {:?}", c.kind, c.int_values, c.float_values))
                    .collect();
                println!("     step {st} if {}", v.join(" & "));
            }
            for a in &s.actions {
                println!(
                    "     step {} anim {:?} {} overlay {}",
                    a.step, a.who, a.action, a.overlay
                );
            }
            for f in &s.effects {
                println!(
                    "     step {} fx {} handle {:?} loop {} caster {:?} target {:?} speed {:?} name {:?}",
                    f.step,
                    f.fx,
                    f.handle,
                    f.is_looping,
                    f.fx_caster_role,
                    f.fx_target_role,
                    f.projectile_speed,
                    f.projectile_name
                );
            }
            for st in &s.stop_effects {
                println!("     step {} stop {}", st.step, st.handle);
            }
            for h in &s.hit_notes {
                println!("     step {} hit note {}", h.step, h.note);
            }
            for c in &s.camera_shakes {
                println!("     step {} shake {} {}", c.step, c.magnitude, c.duration);
            }
            if s.replays_appearance || s.result_queue_ops > 0 {
                println!(
                    "     replays {} result ops {}",
                    s.replays_appearance, s.result_queue_ops
                );
            }
        }
    }
}
