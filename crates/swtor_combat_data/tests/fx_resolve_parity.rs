//! Black-box resolution parity tests for `swtor_world` FX graphs, hue tables,
//! appearance scripts, and FX material shaders.

use std::collections::HashMap;

use fmt_swtor::fxspec::{MultiTargetBehavior, parse_color_curve};
use fmt_swtor::gom::epp::{
    ActorRole, ImplicitVar, PlayFx, ProjectileTrajectory, Script, SetVarCmd,
};
use swtor_combat_data::appearance_script::{Context, Run};
use swtor_combat_data::fx::{FxTrigger, resolve_with};
use swtor_combat_data::fx_hue::{FxHueTable, gradient_light_rgb, gradient_to_particle_hues};
use swtor_world::materials::{Alpha, Files, Library, ShaderKind};

struct MemFiles(HashMap<String, Vec<u8>>);

impl MemFiles {
    fn new() -> Self {
        Self(HashMap::new())
    }

    fn file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.0.insert(path.to_string(), bytes.into());
        self
    }
}

impl Files for MemFiles {
    fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
        self.0.get(path).map(|b| Ok(b.clone()))
    }
}

fn solid_dds(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = vec![0u8; 128];
    out[0..4].copy_from_slice(b"DDS ");
    out[4..8].copy_from_slice(&124u32.to_le_bytes());
    out[12..16].copy_from_slice(&height.to_le_bytes());
    out[16..20].copy_from_slice(&width.to_le_bytes());
    out[76..80].copy_from_slice(&32u32.to_le_bytes());
    out[88..92].copy_from_slice(&32u32.to_le_bytes());
    for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
        .iter()
        .enumerate()
    {
        out[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
    }
    let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
    for _ in 0..width * height {
        out.extend_from_slice(&bgra);
    }
    out
}

fn play_fx_stub(step: usize) -> PlayFx {
    PlayFx {
        fx: "abilities/test/fx".to_string(),
        params: Vec::new(),
        implicit_bindings: Vec::new(),
        handle: None,
        is_looping: false,
        fx_priority: 2,
        fx_channel: 1,
        step,
        trigger: None,
        fx_caster: None,
        fx_target: None,
        fx_caster_role: None,
        fx_target_role: None,
        caster_bone: None,
        target_bone: None,
        caster_bone_var: None,
        target_bone_var: None,
        on_projectile_hit: false,
        on_appearance_end: false,
        projectile_speed: None,
        projectile_arc: None,
        projectile_near_distance: None,
        projectile_trajectory: ProjectileTrajectory::Default,
        projectile_name: None,
        projectile_constant_time: None,
        projectile_start_offset: 0.0,
        projectile_server_time: false,
    }
}

#[test]
fn resolve_with_preserves_unclamped_lifetimes_curves_ambient_grid_and_hue() {
    let fxspec_xml =
        br#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
        <f name='_fxMasterGroup'>
            <f name='_fxTimeOut'>0:00:02.5</f>
            <f name='_fxMultiTargetBehavior'>CHAINED</f>
        </f>
        <f name='_fxEmitterList'>
            <e>
                <f name='_fxName'>e_zero</f>
                <f name='_fxResourceName'>\art\fx\particles\zero.prt</f>
                <f name='_fxUseHue'>false</f>
                <f name='_fxHowToStop'>HIDE</f>
            </e>
            <e>
                <f name='_fxName'>e_long</f>
                <f name='_fxResourceName'>\art\fx\particles\long.prt</f>
                <f name='_fxUseHue'>true</f>
            </e>
        </f>
        <f name='_fxModelList'>
            <e>
                <f name='_fxName'>m_stage</f>
                <f name='_fxResourceName'>\art\fx\models\shield.gr2</f>
                <f name='_fxAmbientType'>STAGE</f>
                <f name='_fxAmbientColor'>#0,0,0,1</f>
                <f name='_fxFadeOutOnFxStop'>true</f>
                <f name='_fxHowToStartModel'>FADE_IN</f>
                <f name='_fxHowToStopModel'>FADE_OUT</f>
                <f name='_fxUseHue'>true</f>
            </e>
            <e>
                <f name='_fxName'>m_empty</f>
                <f name='_fxResourceName'>\art\fx\models\shield.gr2</f>
                <f name='_fxAmbientColor'>#0.1,0.1,0.1,1</f>
            </e>
            <e>
                <f name='_fxName'>m_custom</f>
                <f name='_fxResourceName'>\art\fx\models\shield.gr2</f>
                <f name='_fxAmbientType'>CUSTOM</f>
                <f name='_fxAmbientColor'>#0.2,0.4,0.8,1</f>
            </e>
        </f>
        <f name='_fxProjectorList'>
            <e>
                <f name='_fxName'>p_shield</f>
                <f name='_fxProjectionTexture'>\art\fx\texture\ring.dds</f>
                <f name='_fxProjectionColorIntensity'>[0:0.4:L][1:4.2:L]O</f>
                <f name='_fxFalloffAngleStart'>[.0:90.0:L][1.0:30.0:L]O;1.5</f>
                <f name='_fxUseExternalHue'>true</f>
                <f name='_fxHowToStart'>FADE_IN</f>
                <f name='_fxHowToStop'>FADE_OUT</f>
                <f name='_fxProjectionType'>PLANAR</f>
                <f name='_fxProjectionTexture_layer1'>\art\fx\texture\ring1.dds</f>
                <f name='_fxUseExternalHue_layer1'>true</f>
                <f name='_fxProjectionColorIntensity_layer1'>[0:1.5:L][1:7.5:L]O</f>
                <f name='_fxFalloffAngleStart_layer1'>[.0:.0:L][1.0:50.0:L]O;1.0</f>
                <f name='_fxFalloffAngleStop_layer1'>70</f>
            </e>
        </f>
        <f name='_fxLightList'>
            <e>
                <f name='_fxName'>l_omni</f>
                <f name='_fxWhenToStop'>ONFXSTOP</f>
                <f name='_fxHowToStart'>FADE_IN</f>
                <f name='_fxHowToStop'>FADE_OUT</f>
                <f name='_fxDoCharacters'>true</f>
                <f name='_fxRange'>12.0</f>
                <f name='_fxIntensity'>[0:0.25:L][1:6.5:L]O</f>
                <f name='_fxColor'>[0:#0.1,0.2,0.3,1:L][1:#0.8,0.9,1.0,1:L]O</f>
                <f name='_fxUseHue'>true</f>
            </e>
        </f>
    </node></marshalData></nodeWClasses>"#;

    let zero_prt = b"!\n! Particle Specification\n[SETTINGS]\n\
        .LifeSpan=0\n\
        .DoChildEmitter=true\n\
        .EmitAtDeathSpec=\\art\\fx\\particles\\death_burst.prt\n\
        .XScale2D=[0:3.0:L][1:6.0:L]O\n\
        .UseParticleHueing=true\n\
        .ParticleHueColors=[0:#1,0,0,1:L][1:#0,1,0,1:L]O\n\
        .RowSize=1\n\
        .ColumnSize=1\n\
        .TextureName=\\art\\fx\\texture\\flare_4x4.dds\n";
    let long_prt = b"!\n! Particle Specification\n[SETTINGS]\n.LifeSpan=25.0\n";
    let death_prt = b"!\n! Particle Specification\n[SETTINGS]\n.LifeSpan=0.5\n.NumberToEmit=6\n";

    let mut fx = resolve_with("abilities/test/resolve_parity", |path| match path {
        "/resources/art/fx/fxspec/abilities/test/resolve_parity.fxspec" => {
            Some(fxspec_xml.to_vec())
        }
        "/resources/art/fx/particles/zero.prt" => Some(zero_prt.to_vec()),
        "/resources/art/fx/particles/long.prt" => Some(long_prt.to_vec()),
        "/resources/art/fx/particles/death_burst.prt" => Some(death_prt.to_vec()),
        _ => None,
    })
    .expect("resolve synthetic fxspec");

    assert_eq!(fx.multi_target_mode, MultiTargetBehavior::Chained);

    // Emitters: unclamped lifespans in `e.tree` (`ParticleSpec`), EmitAtDeath tree,
    // DoChildEmitter, single-axis XScale2D rule, explicit 1x1 grid overriding `_4x4` filename, hue separation.
    let e0 = &fx.emitters[0];
    let leaf0 = e0.leaf_particle_spec().expect("e0 leaf ParticleSpec");
    let mut seed = 1u32;
    assert_eq!(
        leaf0.life_span.as_ref().map(|p| p.get(0.0, &mut seed, 0.0)),
        Some(0.0)
    );
    assert!(e0.tree.as_ref().unwrap().spec.do_child_emitter);
    assert_eq!(e0.how_to_stop, "HIDE");
    assert!(e0.emit_at_death_tree.is_some());
    assert!(!e0.emitter_use_hue && leaf0.use_particle_hueing);
    assert!(leaf0.particle_hue_colors.is_some());
    assert!(leaf0.x_scale_2d.is_some() && leaf0.y_scale_2d.is_none());
    assert_eq!((leaf0.row_size, leaf0.column_size), (1, 1));

    let e1 = &mut fx.emitters[1];
    let leaf1_life = e1
        .leaf_particle_spec()
        .and_then(|s| s.life_span.as_ref())
        .map(|p| p.get(0.0, &mut seed, 0.0))
        .unwrap_or(0.0);
    assert!((leaf1_life - 25.0).abs() < 1e-5);
    e1.set_lifespan_modifier(2.0);
    assert!((e1.lifespan_modifier - 2.0).abs() < 1e-5);

    // Models: infinite duration, fade_out_on_fx_stop, ambient_type gating.
    assert!(fx.models[0].duration.is_infinite());
    assert!(fx.models[0].fade_out_on_fx_stop);
    assert_eq!(fx.models[0].how_to_start, "FADE_IN");
    assert_eq!(fx.models[0].how_to_stop, "FADE_OUT");
    assert!(
        (fx.models[0].tint[0] - 1.0).abs() < 1e-6,
        "STAGE must not darken tint"
    );
    assert!(
        (fx.models[1].tint[0] - 1.0).abs() < 1e-6,
        "empty ambient type must not darken tint"
    );
    assert!(
        (fx.models[2].tint[0] - 0.2).abs() < 1e-6,
        "CUSTOM must apply _fxAmbientColor"
    );

    // Projectors: infinite duration, animated Curve<f32> intensity and falloff angles on layer 0 and layer 1.
    let p = &fx.projectors[0];
    assert!(p.duration.is_infinite());
    assert!((p.color_intensity.sample(0.0) - 0.4).abs() < 1e-5);
    assert!((p.color_intensity.sample(1.0) - 4.2).abs() < 1e-5);
    assert!((p.falloff_angle_start.sample_at(0.0, 1.5) - 90.0).abs() < 1e-5);
    assert!((p.falloff_angle_start.sample_at(1.5, 1.5) - 30.0).abs() < 1e-5);
    assert!((p.falloff_angle_stop.sample(0.0) - 180.0).abs() < 1e-5);
    let l1 = p.layer1.as_ref().expect("layer1");
    assert!((l1.color_intensity.sample(0.0) - 1.5).abs() < 1e-5);
    assert!((l1.color_intensity.sample(1.0) - 7.5).abs() < 1e-5);
    assert!((l1.falloff_angle_start.sample_at(0.0, 1.0) - 0.0).abs() < 1e-5);
    assert!((l1.falloff_angle_start.sample_at(1.0, 1.0) - 50.0).abs() < 1e-5);
    assert!((l1.falloff_angle_stop.sample(0.0) - 70.0).abs() < 1e-5);

    // Lights: infinite duration on OnFxStop with empty stop_fx_name, unclamped range_he, Curve intensity & color.
    let l = &fx.lights[0];
    assert!(l.duration.is_infinite());
    assert_eq!(l.when_to_stop, FxTrigger::OnFxStop);
    assert!(l.stop_fx_name.is_empty());
    assert!((l.range_he - 12.0).abs() < 1e-5);
    assert!((l.intensity.sample(0.0) - 0.25).abs() < 1e-5);
    assert!((l.intensity.sample(1.0) - 6.5).abs() < 1e-5);
    assert!((l.color.sample(0.0)[0] - 0.1).abs() < 1e-5);
    assert!((l.color.sample(1.0)[2] - 1.0).abs() < 1e-5);

    // Unified 4-stop hue packer and apply_hue across projectors & lights.
    let hue_curve = parse_color_curve(
        "[-1.0:#0.1,0.2,0.8,1.0:L][-0.5:#0.3,0.4,0.9,1.0:L][-0.5:#0.5,0.6,0.95,1.0:L][1.0:#1.0,1.0,1.0,1.0:L]O",
    )
    .expect("parse hue curve");
    let stops = gradient_to_particle_hues(&hue_curve);
    assert!((stops[0][3] - (-0.999)).abs() < 1e-5);
    assert!((stops[1][3] - (-0.5)).abs() < 1e-5);
    assert!((stops[2][3] - (-0.499)).abs() < 1e-5);
    assert!((stops[3][3] - 1.0).abs() < 1e-5);

    fx.apply_hue(&hue_curve);
    assert_eq!(fx.projectors[0].hue_stops, Some(stops));
    assert_eq!(
        fx.projectors[0].layer1.as_ref().unwrap().hue_stops,
        Some(stops)
    );
    let expected_rgb = gradient_light_rgb(&hue_curve);
    assert!((fx.lights[0].color.sample(0.0)[0] - expected_rgb[0]).abs() < 1e-5);
    assert!((fx.lights[0].color.sample(0.0)[1] - expected_rgb[1]).abs() < 1e-5);
    assert!((fx.lights[0].color.sample(0.0)[2] - expected_rgb[2]).abs() < 1e-5);
}

#[test]
fn appearance_script_resolves_hue_overrides_vars_and_weapon_slots() {
    let tbl_xml = br#"<Data>
        <Row><HueName>RED</HueName><HueGradient>[0:#1,0,0,1:L][1:#1,0.5,0.5,1:L]O</HueGradient></Row>
        <Row><HueName>PURPLE</HueName><HueGradient>[0:#0.6,0.1,0.9,1:L][1:#1,0.8,1,1:L]O</HueGradient></Row>
        <Row><HueName>BLUE</HueName><HueGradient>[0:#0,0.4,1,1:L][1:#0.7,0.9,1,1:L]O</HueGradient></Row>
    </Data>"#;
    let table = FxHueTable::parse(tbl_xml);

    let mut fx_var = play_fx_stub(1);
    fx_var
        .params
        .push(("fxHueOverride".into(), "$chosen_hue".into()));

    let mut fx_melee = play_fx_stub(2);
    fx_melee
        .implicit_bindings
        .push(("WEAPONCOLOR".into(), ImplicitVar::PrimaryMeleeData));

    let mut fx_ranged = play_fx_stub(3);
    fx_ranged
        .implicit_bindings
        .push(("WEAPONCOLOR".into(), ImplicitVar::PrimaryRangedData));

    let mut fx_offhand = play_fx_stub(4);
    fx_offhand
        .implicit_bindings
        .push(("WEAPONCOLOR".into(), ImplicitVar::SecondaryRangedData));

    let mut fx_ctx = play_fx_stub(5);
    fx_ctx.fx_caster_role = Some(ActorRole::CasterPrimaryRanged);

    let script = Script {
        steps: 5,
        set_vars: vec![SetVarCmd {
            var_name: "chosen_hue".into(),
            value: "purple".into(),
            step: 1,
        }],
        effects: vec![
            fx_var.clone(),
            fx_melee.clone(),
            fx_ranged.clone(),
            fx_offhand.clone(),
            fx_ctx.clone(),
        ],
        ..Default::default()
    };

    let ctx = Context {
        caster_primary_melee_hue: Some("red".into()),
        caster_primary_ranged_hue: Some("blue".into()),
        caster_secondary_ranged_hue: Some("purple".into()),
        fx_hue_override: Some("red".into()),
        ..Default::default()
    };

    let mut run = Run::new(&script);
    run.start(&script, &ctx);

    assert_eq!(
        run.resolve_play_fx_hue(&fx_var, &ctx).as_deref(),
        Some("purple")
    );
    assert_eq!(
        run.resolve_play_fx_hue(&fx_melee, &ctx).as_deref(),
        Some("red")
    );
    assert_eq!(
        run.resolve_play_fx_hue(&fx_ranged, &ctx).as_deref(),
        Some("blue")
    );
    assert_eq!(
        run.resolve_play_fx_hue(&fx_offhand, &ctx).as_deref(),
        Some("purple")
    );
    assert_eq!(
        run.resolve_play_fx_hue(&fx_ctx, &ctx).as_deref(),
        Some("red")
    );

    let curve = run
        .play_fx_hue_curve(&fx_var, &ctx, &table)
        .expect("resolve hue curve from table");
    assert!((curve.sample(0.0)[2] - 0.9).abs() < 1e-5);
}

#[test]
fn materials_library_resolves_animated_flipbook_and_expanded_anim_layers() {
    let fb_add = r#"<Material><Name>fb_add</Name><Derived>AnimatedFlipbookHueable</Derived><AlphaMode>Add</AlphaMode>
        <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\fb_d</value></input>
        <input><semantic>AnimatedFlipbookParams</semantic><type>vector4</type><value>4,4,0,16</value></input>
        <input><semantic>ParticleHue0</semantic><type>vector4</type><value>0.1,0.2,0.3,0</value></input>
        <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0.4,0.5,0.6,0.5</value></input>
        <input><semantic>ParticleHue2</semantic><type>vector4</type><value>0.9,0.95,1.0,1</value></input>
    </Material>"#;
    let fb_blend = r#"<Material><Name>fb_blend</Name><Derived>AnimatedFlipbookAlphaBlendHueable</Derived><AlphaMode>None</AlphaMode>
        <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\fb_d</value></input>
    </Material>"#;
    let uv_blend = r#"<Material><Name>uv_blend</Name><Derived>AnimatedUVAlphaBlendHueable</Derived><AlphaMode>None</AlphaMode>
        <input><semantic>AnimatedTexture1</semantic><type>texture</type><value>\art\uv_d</value></input>
        <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0.2,0.5,0.9,0.5</value></input>
    </Material>"#;

    let files = MemFiles::new()
        .file("resources/art/fb_add.mat", fb_add)
        .file("resources/art/fb_blend.mat", fb_blend)
        .file("resources/art/uv_blend.mat", uv_blend)
        .file(
            "resources/art/fb_d.dds",
            solid_dds(2, 2, [255, 255, 255, 255]),
        )
        .file(
            "resources/art/uv_d.dds",
            solid_dds(2, 2, [180, 180, 180, 255]),
        );

    let mut lib = Library::default();

    let r_fb_add = lib.named(&files, r"\art\fb_add").expect("resolve fb_add");
    assert_eq!(r_fb_add.shader, ShaderKind::AnimatedFlipbook);
    assert_eq!(r_fb_add.alpha, Alpha::Add);
    assert!(r_fb_add.unlit);
    let fb = r_fb_add.anim_flipbook.as_ref().expect("anim_flipbook");
    assert!(!fb.is_alpha_blend && fb.is_hueable);
    assert!(fb.particle_hues.is_some());

    let r_fb_blend = lib
        .named(&files, r"\art\fb_blend")
        .expect("resolve fb_blend");
    assert_eq!(r_fb_blend.shader, ShaderKind::AnimatedFlipbook);
    assert_eq!(r_fb_blend.alpha, Alpha::Blend);
    assert!(r_fb_blend.anim_flipbook.as_ref().unwrap().is_alpha_blend);

    let r_uv_blend = lib
        .named(&files, r"\art\uv_blend")
        .expect("resolve uv_blend");
    assert_eq!(r_uv_blend.alpha, Alpha::Blend);
    let layers = r_uv_blend.layers.as_ref().expect("anim_layers");
    assert!(layers.params.is_alpha_blend && layers.params.is_hueable);
    assert_eq!(
        layers.params.particle_hues.unwrap()[1],
        [0.2, 0.5, 0.9, 0.5]
    );
}
