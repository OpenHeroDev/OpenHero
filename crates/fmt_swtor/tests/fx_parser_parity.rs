//! Black-box parser parity tests for `fmt_swtor` FX specs, `.prt` emitters,
//! `.fxlightning` fields, and `AnimatedVFX*` / `AnimatedUV*` / `AnimatedFlipbook*` materials.

use std::collections::BTreeMap;

use fmt_swtor::fxlightning::LightningSpec;
use fmt_swtor::fxparam::ScalarParam;
use fmt_swtor::fxparticle::{Collision, Orientation, ParticleSpec, ParticleType, Shape};
use fmt_swtor::fxspec::{
    MultiTargetBehavior, parse, parse_color, parse_color_curve, parse_color_curve_2d,
    read_fxspec_xml,
};
use fmt_swtor::mat::Material;

#[test]
fn fxspec_parses_fade_out_on_fx_stop_multi_target_and_ignores_retired_lists() {
    let xml = r#"<nodeWClasses><marshalData><node id='0'>
        <f name='_fxMasterGroup'>
            <f name='_fxMultiTargetBehavior'>CHAINED</f>
        </f>
        <f name='_fxEmitterList'><e>
            <f name='_fxName'>emit_main</f>
            <f name='_fxHowToStop'>NORMAL</f>
        </e></f>
        <f name='_fxModelList'>
            <e>
                <f name='_fxName'>model_stop_fade</f>
                <f name='_fxFadeOutOnFxStop'>true</f>
                <f name='_fxAmbientType'>STAGE</f>
                <f name='_fxHowToStartModel'>FADEIN</f>
                <f name='_fxHowToStopModel'>FADEOUT</f>
            </e>
            <e>
                <f name='_fxName'>model_fallback_hooks</f>
                <f name='_fxFadeOutOnFxStop'>false</f>
                <f name='_fxHowToStart'>INSTANT</f>
                <f name='_fxHowToStop'>HIDE</f>
            </e>
        </f>
        <f name='_fxProjectorList'>
            <e>
                <f name='_fxName'>proj_shield</f>
                <f name='_fxProjectionShape'>STATICCUBE_PLANAR</f>
                <f name='_fxProjectionType'>ALPHABLEND</f>
                <f name='_fxUseHue'>true</f>
                <f name='_fxUseExternalHue'>true</f>
                <f name='_fxHowToStart'>FADEIN</f>
                <f name='_fxHowToStop'>FADEOUT</f>
                <f name='_fxProjectOnModelsInFxOnly'>true</f>
                <f name='_fxFalloffAngleStart'>[.0:90.0:L][1.0:20.0:L]O;1.5</f>
                <f name='_fxProjectionTexture_layer1'>\art\fx\tex\l1.dds</f>
                <f name='_fxBlendMode_layer1'>MULT</f>
                <f name='_fxFalloffAngleStart_layer1'>[.0:.0:L][1.0:50.0:L]O;1.0</f>
                <f name='_fxFalloffAngleStop_layer1'>70</f>
            </e>
        </f>
        <f name='_fxList'>
            <e><f name='_fxName'>grp_seq</f><f name='_fxMultiTargetBehavior'>SEQUENCE</f></e>
            <e><f name='_fxName'>grp_spr</f><f name='_fxMultiTargetBehavior'>SPREAD</f></e>
            <e><f name='_fxName'>grp_def</f></e>
        </f>
        <f name='_fxAnimationCmdList'><e><f name='_fxName'>retired_anim</f></e></f>
        <f name='_fxFlareList'><e><f name='_fxName'>retired_flare</f></e></f>
        <f name='_fxMirrorList'><e><f name='_fxName'>retired_mirror</f></e></f>
        <f name='_fxZapList'><e><f name='_fxName'>retired_zap</f></e></f>
    </node></marshalData></nodeWClasses>"#;

    let spec = read_fxspec_xml(xml.as_bytes()).expect("parse fxspec XML");
    assert_eq!(spec.multi_target_mode(), MultiTargetBehavior::Chained);

    assert_eq!(spec.emitters.len(), 1);
    assert_eq!(spec.emitters[0].how_to_stop, "NORMAL");
    assert!(!spec.emitters[0].hide_on_stop);

    assert_eq!(spec.models.len(), 2);
    assert!(spec.models[0].fade_out_on_fx_stop);
    assert_eq!(spec.models[0].ambient_type, "STAGE");
    assert_eq!(spec.models[0].how_to_start, "FADEIN");
    assert_eq!(spec.models[0].how_to_stop, "FADEOUT");

    assert!(!spec.models[1].fade_out_on_fx_stop);
    assert_eq!(spec.models[1].how_to_start, "INSTANT");
    assert_eq!(spec.models[1].how_to_stop, "HIDE");

    assert_eq!(spec.projectors.len(), 1);
    let p = &spec.projectors[0];
    assert_eq!(p.projection_shape, "STATICCUBE_PLANAR");
    assert_eq!(p.projection_type, "ALPHABLEND");
    assert!(!p.additive);
    assert!(p.use_hue);
    assert!(p.use_external_hue);
    assert_eq!(p.how_to_start, "FADEIN");
    assert_eq!(p.how_to_stop, "FADEOUT");
    assert!(p.project_on_models_in_fx_only);
    assert!((p.falloff_angle_start.sample_at(0.0, 1.5) - 90.0).abs() < 1e-5);
    assert!((p.falloff_angle_start.sample_at(1.5, 1.5) - 20.0).abs() < 1e-5);
    assert!((p.falloff_angle_stop.sample(0.0) - 180.0).abs() < 1e-5);
    let l1 = p.layer1.as_ref().expect("layer1");
    assert_eq!(l1.blend_mode, "MULT");
    assert!((l1.falloff_angle_start.sample_at(0.0, 1.0) - 0.0).abs() < 1e-5);
    assert!((l1.falloff_angle_start.sample_at(1.0, 1.0) - 50.0).abs() < 1e-5);
    assert!((l1.falloff_angle_stop.sample(0.0) - 70.0).abs() < 1e-5);

    assert_eq!(spec.groups.len(), 3);
    assert_eq!(
        spec.groups[0].multi_target_mode(),
        MultiTargetBehavior::Sequence
    );
    assert_eq!(
        spec.groups[1].multi_target_mode(),
        MultiTargetBehavior::Spread
    );
    assert_eq!(
        spec.groups[2].multi_target_mode(),
        MultiTargetBehavior::Normal
    );

    assert!(spec.animation_cmds.is_empty());
    assert!(spec.flares.is_empty());
    assert!(spec.mirrors.is_empty());
    assert!(spec.zaps.is_empty());
}

#[test]
fn color_curves_retain_all_2d_outer_slices_and_angle_bracket_colors() {
    assert_eq!(
        parse_color("<0.25, 0.5, 0.75, 1.0>"),
        Some([0.25, 0.5, 0.75, 1.0])
    );

    let raw_3_slices = "2[0:[0:#1,0,0,1:L][1:#1,1,0,1:L]O:L][0.5:[0:#0,1,0,1:L][1:#0,1,1,1:L]O:L][1:[0:#0,0,1,1:L][1:#1,1,1,1:L]O:L]O";

    let c2d = parse_color_curve_2d(raw_3_slices).expect("parse 2D color curve");
    assert_eq!(c2d.slices.len(), 3);
    let s_early = c2d.sample(0.0, 0.0);
    let s_mid = c2d.sample(0.5, 0.0);
    let s_late = c2d.sample(1.0, 0.0);
    assert!((s_early[0] - 1.0).abs() < 1e-5 && s_early[1].abs() < 1e-5);
    assert!((s_mid[1] - 1.0).abs() < 1e-5 && s_mid[2].abs() < 1e-5);
    assert!((s_late[2] - 1.0).abs() < 1e-5 && s_late[0].abs() < 1e-5);

    let s_mid_end = c2d.sample(0.5, 1.0);
    assert!((s_mid_end[1] - 1.0).abs() < 1e-5 && (s_mid_end[2] - 1.0).abs() < 1e-5);

    // 1D caller must retain all 3 outer slices rather than collapsing to slice 0.
    let c1d = parse_color_curve(raw_3_slices).expect("parse 1D fallback from 2D curve");
    assert_eq!(c1d.keys.len(), 3);
    assert!((c1d.sample(0.0)[0] - 1.0).abs() < 1e-5);
    assert!((c1d.sample(0.5)[1] - 1.0).abs() < 1e-5);
    assert!((c1d.sample(1.0)[2] - 1.0).abs() < 1e-5);

    // Single outer slice unwraps to its inner particle-age keyframes.
    let single = parse_color_curve("2[0:[0:#1,0,0,1:L][1:#0,0,1,1:L]O:L]O").expect("single slice");
    assert_eq!(single.keys.len(), 2);
    let mid = single.sample(0.5);
    assert!((mid[0] - 0.5).abs() < 1e-5 && (mid[2] - 0.5).abs() < 1e-5);
}

#[test]
fn materials_parse_anim_flipbook_anim_uv_variants_and_clock_random_offset() {
    let flipbook_variants = [
        ("AnimatedFlipbook", "Add", false, false, true),
        ("AnimatedFlipbookHueable", "Test", false, true, true),
        ("AnimatedFlipbookAlphaBlend", "Add", true, false, false),
        (
            "AnimatedFlipbookAlphaBlendHueable",
            "Add",
            true,
            true,
            false,
        ),
    ];

    for (derived, alpha_mode, expect_blend, expect_hue, expect_add) in flipbook_variants {
        let src = format!(
            r#"<Material>
                <Derived>{derived}</Derived>
                <AlphaMode>{alpha_mode}</AlphaMode>
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>art\fx\tex\fb_atlas</value></input>
                <input><semantic>AnimatedFlipbookParams</semantic><type>vector4</type><value>4,8,1,24</value></input>
                <input><semantic>CrossFadeBlend</semantic><type>bool</type><value>true</value></input>
                <input><semantic>FlipbookStartFrame</semantic><type>float</type><value>3</value></input>
                <input><semantic>FlipbookUsingRandomStartFrame</semantic><type>bool</type><value>true</value></input>
                <input><semantic>FlipbookEnableLooping</semantic><type>bool</type><value>true</value></input>
                <input><semantic>FlipbookUsingRangeFilter</semantic><type>bool</type><value>true</value></input>
                <input><semantic>FlipbookFilterRangeBegin</semantic><type>float</type><value>2</value></input>
                <input><semantic>FlipbookFilterRangeEnd</semantic><type>float</type><value>14</value></input>
                <input><semantic>FlipbookRenderStartTime</semantic><type>float</type><value>0.25</value></input>
                <input><semantic>FlipbookTintColor</semantic><type>vector4</type><value>0.4,0.6,0.9,0.85</value></input>
                <input><semantic>diffuseFlatColorProp</semantic><type>vector4</type><value>0.9,0.8,0.7,0.6</value></input>
                <input><semantic>AlphaRef</semantic><type>float</type><value>0.05</value></input>
                <input><semantic>DiffuseTextureAlphaMax</semantic><type>float</type><value>0.95</value></input>
                <input><semantic>BloomMaterialParams</semantic><type>vector2</type><value>0.4,1.5</value></input>
                <input><semantic>ParticleHue0</semantic><type>vector4</type><value>0,0,0,0</value></input>
                <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0.1,0.5,1.0,0.45</value></input>
                <input><semantic>ParticleHue2</semantic><type>vector4</type><value>1,1,1,1</value></input>
            </Material>"#
        );
        let mat = Material::read(&src).expect("parse flipbook material");
        assert_eq!(mat.additive(), expect_add, "{derived} additive()");
        assert!(mat.look().glows, "{derived} look().glows");
        let fb = mat.anim_flipbook().expect("anim_flipbook");
        assert_eq!(fb.is_alpha_blend, expect_blend);
        assert_eq!(fb.is_hueable, expect_hue);
        assert_eq!(
            fb.diffuse_map.as_deref(),
            Some("resources/art/fx/tex/fb_atlas.dds")
        );
        assert_eq!(fb.params, [4.0, 8.0, 1.0, 24.0]);
        assert!(fb.cross_fade_blend);
        assert_eq!(fb.start_frame, 3.0);
        assert!(fb.random_start_frame);
        assert!(fb.enable_looping);
        assert!(fb.using_range_filter);
        assert_eq!(fb.filter_range_begin, 2.0);
        assert_eq!(fb.filter_range_end, 14.0);
        assert_eq!(fb.render_start_time, 0.25);
        assert_eq!(fb.tint_color, [0.4, 0.6, 0.9, 0.85]);
        assert_eq!(fb.flat_color, [0.9, 0.8, 0.7, 0.6]);
        assert_eq!(fb.alpha_ref, 0.05);
        assert_eq!(fb.diffuse_alpha_max, 0.95);
        assert_eq!(fb.bloom, [0.4, 1.5]);
        assert!(fb.particle_hues.is_some());
    }

    let uv_variants = [
        ("AnimatedUV", "Test", false, false, true),
        ("AnimatedUVHueable", "Test", false, true, true),
        ("AnimatedUVAlphaBlend", "Add", true, false, false),
        ("AnimatedUVAlphaBlendHueable", "Add", true, true, false),
    ];

    for (derived, alpha_mode, expect_blend, expect_hue, expect_add) in uv_variants {
        let src = format!(
            r#"<Material>
                <Derived>{derived}</Derived>
                <AlphaMode>{alpha_mode}</AlphaMode>
                <input><semantic>AnimatedTexture1</semantic><type>texture</type><value>art\fx\tex\l1</value></input>
                <input><semantic>animFresnelHue0</semantic><type>vector4</type><value>0.1,0.2,0.3,0.9</value></input>
                <input><semantic>animFresnelHue1</semantic><type>vector4</type><value>0.8,0.9,1.0,1.0</value></input>
                <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0.2,0.5,0.9,0.5</value></input>
            </Material>"#
        );
        let mat = Material::read(&src).expect("parse AnimatedUV* material");
        assert_eq!(mat.additive(), expect_add, "{derived} additive()");
        let layers = mat.anim_layers().expect("anim_layers");
        assert_eq!(layers.is_alpha_blend, expect_blend);
        assert_eq!(layers.is_hueable, expect_hue);
        assert_eq!(layers.hues[0], [0.1, 0.2, 0.3, 0.9]);
        assert_eq!(layers.hues[1], [0.8, 0.9, 1.0, 1.0]);
        assert_eq!(layers.particle_hues.unwrap()[1], [0.2, 0.5, 0.9, 0.5]);
        assert!(mat.anim_uv().is_some());
    }

    let uv_none = Material::read(
        "<Material><Derived>AnimatedUV</Derived><AlphaMode>None</AlphaMode></Material>",
    )
    .expect("parse AnimatedUV AlphaMode=None");
    assert!(!uv_none.additive());

    let vfx_src = r#"<Material>
        <Derived>AnimatedVFXAlphaBlendHueable</Derived>
        <AlphaMode>Add</AlphaMode>
        <input><semantic>DiffuseMap</semantic><type>texture</type><value>art\fx\tex\core</value></input>
        <input><semantic>ClockRandomOffset</semantic><type>vector4</type><value>0.15,0.3,0.45,0.6</value></input>
    </Material>"#;
    let vfx_mat = Material::read(vfx_src).expect("parse AnimatedVFX material");
    assert!(!vfx_mat.additive());
    let vfx = vfx_mat.anim_vfx().expect("anim_vfx");
    assert!(vfx.is_alpha_blend);
    assert!(vfx.is_hueable);
    assert_eq!(vfx.clock_random_offset, [0.15, 0.3, 0.45, 0.6]);
}

#[test]
fn particle_spec_defaults_and_extended_prt_properties_match_client() {
    let defs = ParticleSpec::default();
    assert_eq!(defs.update_rate, 0.04);
    assert_eq!(defs.number_to_emit, 1);
    assert_eq!(defs.max_active_emissions, 1000);
    assert_eq!((defs.source_blend, defs.dest_blend), (5, 2));
    assert_eq!(defs.bloom_mode, 2);
    assert!(defs.back_face && defs.sort && defs.respect_fog);
    assert_eq!(defs.trail_add_rate, 0.0);
    assert_eq!(defs.run_up_cycles, 0);
    assert_eq!(defs.light_multiplier, 1.0);
    assert_eq!(defs.normal_curvature, 0.0);
    assert_eq!(defs.color_influence, 1.0);
    assert_eq!(
        defs.particle_hues,
        [[0.0; 4], [0.25; 4], [0.5; 4], [0.75; 4]]
    );

    let prt_text = "\
! Particle spec test
[SETTINGS]
.Name=test_particle
.ParticleType=BILLBOARD_POINT
.EmitSpec=child_emit.prt
.EmitFXSpec=child_fx.fxspec
.EmitAtDeathSpec=death_burst.prt
.DoChildEmitter=true
.MaxActiveEmissions=0
.SubFrameParticleDistribution=true
.MinParticlesPerMeter=4.5
.RunUp=true
.RunUpCycles=6
.LinkChildren=true
.LinkToCamera=true
.LockRotation=true
.ChildrenInheritMomentum=true
.EmitterShape=Box
.UseChaseTarget=true
.AlignToNormal=true
.DeltaRotationUseLocalSpace=true
.CollisionResponse=COLLIDE_BOUNCEDIE
.TextureName=\\art\\fx\\tex\\main.dds
.SpecifyTexturePerWeaponColor=true
.Texture_Red=sabers\\red.dds
.TextureNum_Red=3
.Texture_Purple=sabers\\purple.dds
.TextureNum_Purple=7
.TextureName2=\\art\\fx\\tex\\mask2.dds
.Texture2Atlassed=true
.Texture2AnimBlend=true
.AlphaTestReference=[0:0.1:L][1:0.9:L]O
.AlphaThresholdRange=0.2
.AlphaRefUsesEmitterLifeSpan=true
.SourceBlend=D3DBLEND_SRCALPHA
.DestBlend=D3DBLEND_INVSRCALPHA
.UseParticleHueing=true
.ParticleHueColors=[0:#1,0,0,1:L][1:#1,1,1,1:L]O
.ParticleHue0=#0.1,0.1,0.1,0
.ParticleHue1=#0.4,0.2,0.8,0.35
.ParticleHue2=#0.8,0.6,1.0,0.7
.ParticleHue3=#1,1,1,1
.AnimatedTintColor=#0.5,0.5,1,1
.UseLighting=true
.LightMultiplier=2.25
.NormalCurvature=0.75
.OrientationAxis=XYZ
.UPivotOffset=0.25
.VPivotOffset=-0.25
.SpecifyTrailTexturePerWeaponColor=true
.TrailTexture_Blue=sabers\\blue_trail.dds
.TrailColor1=#1,0,0,0
.TrailColor2=#0,1,0,0
.TrailColor3=#0,0,1,1
.TrailColor4=#1,1,1,1
.TrailLengthModifier=1.5
.SecondaryTrailVertex1=(0.05,0,0)
.SecondaryTrailVertex2=(-0.05,0,0)
";

    let parsed = parse(prt_text).expect("parse .prt text");
    assert!(parsed.nested_specs.iter().any(|s| s == "death_burst.prt"));
    let p = ParticleSpec::from_properties(&parsed.properties);

    assert_eq!(p.particle_type, ParticleType::BillboardPoint);
    assert_eq!(p.emit_spec.as_deref(), Some("child_emit.prt"));
    assert_eq!(p.emit_fx_spec.as_deref(), Some("child_fx.fxspec"));
    assert_eq!(p.emit_at_death_spec.as_deref(), Some("death_burst.prt"));
    assert!(p.do_child_emitter);
    assert_eq!(p.max_active_emissions, 0);
    assert!(p.sub_frame);
    assert_eq!(p.min_particles_per_meter, 4.5);
    assert!(p.run_up);
    assert_eq!(p.run_up_cycles, 6);
    assert!(p.link_children && p.link_to_camera && p.lock_rotation && p.children_inherit_momentum);
    assert_eq!(p.shape, Shape::Box);
    assert!(p.use_chase_target && p.align_to_normal && p.delta_rotation_use_local_space);
    assert_eq!(p.collision, Collision::BounceDie);
    assert!(p.specify_texture_per_weapon_color);
    assert_eq!(
        p.weapon_textures,
        vec![
            ("red".into(), "sabers\\red.dds".into()),
            ("purple".into(), "sabers\\purple.dds".into()),
        ]
    );
    assert_eq!(
        p.weapon_texture_numbers,
        vec![("red".into(), 3), ("purple".into(), 7)]
    );
    assert_eq!(p.texture2.as_deref(), Some("\\art\\fx\\tex\\mask2.dds"));
    assert!(p.texture2_atlassed && p.texture2_anim_blend);
    assert!(p.alpha_test_reference.is_some());
    assert!(p.alpha_threshold_range.is_some());
    assert!(p.alpha_ref_uses_emitter_lifespan);
    assert_eq!((p.source_blend, p.dest_blend), (5, 6));
    assert!(p.use_particle_hueing);
    assert!(p.particle_hue_colors.is_some());
    assert_eq!(p.particle_hues[0], [0.1, 0.1, 0.1, 0.0]);
    assert_eq!(p.particle_hues[1], [0.4, 0.2, 0.8, 0.35]);
    assert_eq!(p.particle_hues[2], [0.8, 0.6, 1.0, 0.7]);
    assert_eq!(p.particle_hues[3], [1.0, 1.0, 1.0, 1.0]);
    assert!(p.animated_tint.is_some());
    assert!(p.use_lighting);
    assert_eq!(p.light_multiplier, 2.25);
    assert_eq!(p.normal_curvature, 0.75);
    assert_eq!(p.orientation, Orientation::Xyz);
    assert!((p.u_pivot.as_ref().unwrap().get(0.0, &mut 1, 0.0) - 0.25).abs() < 1e-5);
    assert!((p.v_pivot.as_ref().unwrap().get(0.0, &mut 1, 0.0) + 0.25).abs() < 1e-5);
    assert!(p.specify_trail_texture_per_weapon_color);
    assert_eq!(
        p.weapon_trail_textures,
        vec![("blue".into(), "sabers\\blue_trail.dds".into())]
    );
    assert!(p.trail_colors.iter().all(Option::is_some));
    assert!(p.trail_length_modifier.is_some());
    assert!(p.secondary_trail_vertex[0].is_some() && p.secondary_trail_vertex[1].is_some());
}

#[test]
fn lightning_spec_parses_perlin_axes_shapes_bounds_and_hue_flags() {
    let mut m = BTreeMap::new();
    m.insert("_fxEnvelopeShape", "[0:0.2:L][1:1.0:L]O");
    m.insert(
        "_fxLightningShape",
        "P(3)<0.1,0.9,T(1.5),Z(0.4),X(0.2),0.0>",
    );
    m.insert("_fxAdditionalLightLength", "2.0");
    m.insert("_fxAdditionalLightWidth", "1.25");
    m.insert("_fxAdditionalLightHeight", "0.75");
    m.insert("_fxTileTexture", "false");
    m.insert("_fxUseAlphaBlend", "true");
    m.insert("_fxUseHue", "true");
    m.insert("_fxUseTextureHueing", "true");
    m.insert("_fxTextureHueRamp", "[0:#0,0,1,1:L][1:#1,1,1,1:L]O");

    let spec = LightningSpec::read(&m);
    assert!(spec.envelope_shape.is_some());
    match &spec.lightning_shape {
        Some(ScalarParam::Perlin(p)) => {
            assert_eq!(p.octaves, 3);
            assert_eq!(p.use_time, [true, false, false]);
            assert_eq!(p.scale, [1.5, 0.4, 0.2]);
        }
        other => panic!("expected Perlin lightning_shape, got {other:?}"),
    }
    assert_eq!(spec.additional_light, [2.0, 1.25, 0.75]);
    assert!(!spec.tile_texture);
    assert!(spec.alpha_blend);
    assert!(spec.use_hue);
    assert!(spec.texture_hueing);
    assert!(spec.hue_ramp.is_some());
}
