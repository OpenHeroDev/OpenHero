//! Black-box shader uniform, blend-key, cull-mode, Fresnel math, and WGSL
//! validation parity tests for OpenHero's FX and standard rendering paths.

use bevy::asset::AssetId;
use bevy::asset::uuid::Uuid;
use bevy::prelude::*;
use bevy::render::render_resource::DownlevelFlags;
use bevy::shader::{
    Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal, ValidateShader,
};
use fmt_swtor::mat::Material;
use viewer::animated_flipbook::{
    AnimatedFlipbookExt, AnimatedFlipbookKey, AnimatedFlipbookUniform,
};
use viewer::animated_uv::{AnimatedUvExt, AnimatedUvKey, AnimatedUvUniform};
use viewer::animated_vfx::{AnimatedVfxExt, AnimatedVfxKey, AnimatedVfxUniform};
use viewer::materials::sync_double_sided_cull_mode;
use viewer_fx::blaster::BlasterBoltExt;
use viewer_fx::fx::{
    ProjectorDecalExt, ProjectorDecalUniform, SoftParticleExt, SoftParticleUniform,
};

fn test_asset_id(n: u128) -> AssetId<Shader> {
    AssetId::Uuid {
        uuid: Uuid::from_u128(0x5078_0000_0000_4000_8000_0000_0000_0000 | n),
    }
}

fn load_stub(
    _: &(),
    source: ShaderCacheSource<'_>,
    _: &ValidateShader,
) -> Result<(), ShaderCacheError> {
    match source {
        ShaderCacheSource::Naga(_) | ShaderCacheSource::Wgsl(_) | ShaderCacheSource::SpirV(_) => {
            Ok(())
        }
    }
}

fn register_pbr_stubs(cache: &mut ShaderCache<(), ()>) {
    let stubs: &[(&str, &str)] = &[
        (
            "bevy_pbr::mesh_view_types",
            r#"
#define_import_path bevy_pbr::mesh_view_types
struct View {
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    world_position: vec3<f32>,
}
struct Globals {
    time: f32,
}
"#,
        ),
        (
            "bevy_pbr::mesh_view_bindings",
            r#"
#define_import_path bevy_pbr::mesh_view_bindings
#import bevy_pbr::mesh_view_types::{View, Globals}
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(3) var<uniform> globals: Globals;
"#,
        ),
        (
            "bevy_pbr::mesh_functions",
            r#"
#define_import_path bevy_pbr::mesh_functions
fn get_world_from_local(instance_index: u32) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(1.0, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, 1.0, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}
fn mesh_position_local_to_world(world_from_local: mat4x4<f32>, vertex_position: vec4<f32>) -> vec4<f32> {
    return world_from_local * vertex_position;
}
fn mesh_normal_local_to_world(vertex_normal: vec3<f32>, instance_index: u32) -> vec3<f32> {
    return vertex_normal;
}
fn get_tag(instance_index: u32) -> u32 {
    return 0u;
}
"#,
        ),
        (
            "bevy_pbr::view_transformations",
            r#"
#define_import_path bevy_pbr::view_transformations
fn position_world_to_clip(world_pos: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(world_pos, 1.0);
}
fn depth_ndc_to_view_z(ndc_depth: f32) -> f32 {
    return -ndc_depth;
}
"#,
        ),
        (
            "bevy_pbr::prepass_utils",
            r#"
#define_import_path bevy_pbr::prepass_utils
fn prepass_depth(frag_coord: vec4<f32>, sample_index: u32) -> f32 {
    return 0.5;
}
"#,
        ),
        (
            "bevy_pbr::pbr_types",
            r#"
#define_import_path bevy_pbr::pbr_types
const STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT: u32 = 2u;
struct StandardMaterial {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    perceptual_roughness: f32,
    metallic: f32,
    flags: u32,
    uv_transform: mat3x3<f32>,
}
struct PbrInput {
    material: StandardMaterial,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    N: vec3<f32>,
    V: vec3<f32>,
    frag_coord: vec4<f32>,
    is_orthographic: bool,
    flags: u32,
}
"#,
        ),
        (
            "bevy_pbr::forward_io",
            r#"
#define_import_path bevy_pbr::forward_io
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) world_tangent: vec4<f32>,
    @location(4) uv_b: vec2<f32>,
    @location(5) color: vec4<f32>,
    @location(6) @interpolate(flat) instance_index: u32,
}
struct FragmentOutput {
    @location(0) color: vec4<f32>,
}
"#,
        ),
        (
            "bevy_pbr::pbr_functions",
            r#"
#define_import_path bevy_pbr::pbr_functions
#import bevy_pbr::pbr_types::{PbrInput, StandardMaterial}
fn calculate_view(world_pos: vec4<f32>, is_ortho: bool) -> vec3<f32> {
    return vec3<f32>(0.0, 0.0, 1.0);
}
fn alpha_discard(mat: StandardMaterial, col: vec4<f32>) -> vec4<f32> {
    return col;
}
fn main_pass_post_lighting_processing(input: PbrInput, col: vec4<f32>) -> vec4<f32> {
    return col;
}
"#,
        ),
        (
            "bevy_pbr::pbr_bindings",
            r#"
#define_import_path bevy_pbr::pbr_bindings
#import bevy_pbr::pbr_types::StandardMaterial
#ifdef BINDLESS
struct MaterialIndices {
    material: u32,
    base_color_texture: u32,
    base_color_sampler: u32,
}
@group(2) @binding(10) var<storage> material_indices: array<MaterialIndices>;
@group(2) @binding(11) var<storage> material_array: array<StandardMaterial>;
#else
@group(2) @binding(0) var<uniform> material: StandardMaterial;
@group(2) @binding(1) var base_color_texture: texture_2d<f32>;
@group(2) @binding(2) var base_color_sampler: sampler;
#endif
"#,
        ),
        (
            "bevy_pbr::mesh_bindings",
            r#"
#define_import_path bevy_pbr::mesh_bindings
struct Mesh {
    first_vertex_index: u32,
    material_and_lightmap_bind_group_slot: u32,
}
@group(1) @binding(0) var<storage> mesh: array<Mesh>;
"#,
        ),
        (
            "bevy_render::bindless",
            r#"
#define_import_path bevy_render::bindless
@group(0) @binding(10) var bindless_samplers_filtering: binding_array<sampler>;
@group(0) @binding(11) var bindless_textures_2d: binding_array<texture_2d<f32>>;
@group(0) @binding(12) var bindless_textures_2d_array: binding_array<texture_2d_array<f32>>;
"#,
        ),
        (
            "bevy_pbr::pbr_fragment",
            r#"
#define_import_path bevy_pbr::pbr_fragment
#import bevy_pbr::forward_io::VertexOutput
#import bevy_pbr::pbr_types::PbrInput
fn pbr_input_from_standard_material(in: VertexOutput, is_front: bool) -> PbrInput {
    var out: PbrInput;
    out.world_position = in.world_position;
    out.world_normal = in.world_normal;
    out.N = in.world_normal;
    out.V = vec3<f32>(0.0, 0.0, 1.0);
    out.frag_coord = in.position;
    out.is_orthographic = false;
    out.flags = 0u;
    out.material.base_color = vec4<f32>(1.0);
    out.material.emissive = vec4<f32>(0.0);
    out.material.perceptual_roughness = 0.5;
    out.material.metallic = 0.0;
    out.material.flags = 0u;
    return out;
}
"#,
        ),
    ];
    for (idx, (name, src)) in stubs.iter().enumerate() {
        cache.set_shader(
            test_asset_id((idx + 1) as u128),
            Shader::from_wgsl(*src, *name),
        );
    }
}

/// The room fog that the effect shaders import, without the rest of the scene
/// lighting.
fn register_fog_stub(cache: &mut ShaderCache<(), ()>) {
    cache.set_shader(
        test_asset_id(99),
        Shader::from_wgsl(
            r#"
#define_import_path viewer::swtor_lighting
#ifdef BINDLESS
fn swtor_apply_fog_no_sky(lit_srgb: vec3<f32>, world_pos: vec3<f32>, ramp_tex: u32) -> vec4<f32> { return vec4<f32>(lit_srgb, 0.0); }
#else
fn swtor_apply_fog_no_sky(lit_srgb: vec3<f32>, world_pos: vec3<f32>, ramp_tex: texture_2d<f32>) -> vec4<f32> { return textureLoad(ramp_tex, vec2<i32>(0, 0), 0) + vec4<f32>(lit_srgb, 0.0); }
#endif
"#,
            "viewer/swtor_lighting.wgsl",
        ),
    );
}

#[test]
fn animated_vfx_uv_and_flipbook_uniforms_and_keys_pack_correctly() {
    let vfx_mat = Material::read(
        r#"<Material>
            <Derived>AnimatedVFXAlphaBlendHueable</Derived>
            <AlphaMode>Blend</AlphaMode>
            <input><semantic>ClockRandomOffset</semantic><type>vector4</type><value>2.25,0,0,0</value></input>
            <input><semantic>FresnelEnable</semantic><type>bool</type><value>true</value></input>
            <input><semantic>fresnelParams</semantic><type>vector4</type><value>0.8,1.5,0.2,0.4</value></input>
        </Material>"#,
    )
    .expect("parse AnimatedVFXAlphaBlendHueable");
    let vfx = vfx_mat.anim_vfx().expect("anim_vfx");
    let hues = [
        [0.0, 0.0, 0.0, 0.0],
        [0.2, 0.4, 0.8, 0.4],
        [0.5, 0.8, 1.0, 0.8],
        [1.0, 1.0, 1.0, 1.0],
    ];
    let u_vfx = AnimatedVfxUniform::from_anim_vfx(&vfx, [0.9, 0.8, 0.7, 0.6], Some(hues), true);
    assert_eq!(u_vfx.clock_offset, 2.25);
    assert_eq!(u_vfx.fresnel_params, Vec4::new(0.8, 1.5, 0.2, 0.4));
    assert_eq!(u_vfx.flags0.w, 1.0);
    assert_eq!(u_vfx.flags1.w, 1.0);
    assert_eq!(u_vfx.flags2.w, 1.0);
    assert_eq!(u_vfx.flags3.w, 1.0);
    let vfx_ext = AnimatedVfxExt {
        uniform: u_vfx,
        rotation_map1: None,
        layer2: None,
        layer3: None,
        room_ramp: None,
    };
    assert!(AnimatedVfxKey::from(&vfx_ext).is_alpha_blend);

    let uv_ext = AnimatedUvExt {
        uniform: AnimatedUvUniform {
            tint0: Vec4::ONE,
            tint1: Vec4::ZERO,
            tint2: Vec4::ONE,
            hue0: Vec4::ONE,
            hue1: Vec4::ONE,
            flat: Vec4::ONE,
            scroll01: Vec4::ZERO,
            scroll2: Vec4::ZERO,
            bloom: Vec4::new(1.0, 0.0, 0.0, 0.0),
            flags: Vec4::new(1.0, 1.0, 1.0, 0.0),
            particle_hue0: Vec4::new(0.1, 0.2, 0.3, 0.0),
            particle_hue1: Vec4::new(0.4, 0.5, 0.6, 0.5),
            particle_hue2: Vec4::new(0.7, 0.8, 0.9, 1.0),
            ..Default::default()
        },
        layer1: None,
        layer2: None,
        fresnel: None,
        room_ramp: None,
    };
    assert!(AnimatedUvKey::from(&uv_ext).is_alpha_blend);
    assert_eq!(uv_ext.uniform.flags, Vec4::new(1.0, 1.0, 1.0, 0.0));
    assert_eq!(uv_ext.uniform.particle_hue1, Vec4::new(0.4, 0.5, 0.6, 0.5));

    let fb_mat = Material::read(
        r#"<Material>
            <Derived>AnimatedFlipbookHueable</Derived>
            <AlphaMode>Add</AlphaMode>
            <input><semantic>AnimatedFlipbookParams</semantic><type>vector4</type><value>4,4,0,20</value></input>
            <input><semantic>CrossFadeBlend</semantic><type>bool</type><value>true</value></input>
            <input><semantic>ParticleHue0</semantic><type>vector4</type><value>0.1,0,0,0</value></input>
            <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0.2,0.5,1,0.5</value></input>
            <input><semantic>ParticleHue2</semantic><type>vector4</type><value>1,1,1,1</value></input>
        </Material>"#,
    )
    .expect("parse AnimatedFlipbookHueable");
    let fb = fb_mat.anim_flipbook().expect("anim_flipbook");
    let u_fb = AnimatedFlipbookUniform::from_anim_flipbook(&fb, [1.0, 0.9, 0.8, 0.7], None, 0.37);
    assert_eq!(u_fb.params, Vec4::new(4.0, 4.0, 0.0, 20.0));
    assert_eq!(u_fb.flags, Vec4::new(1.0, 0.0, 0.0, 0.0));
    assert_eq!(u_fb.hue_flags.x, 1.0);
    assert_eq!(u_fb.hue_flags.z, 0.37);
    assert!(!AnimatedFlipbookKey::from(&AnimatedFlipbookExt { uniform: u_fb }).is_alpha_blend);
}

#[test]
fn sync_double_sided_cull_mode_covers_double_sided_blend_and_additive() {
    let mut double_sided = StandardMaterial {
        double_sided: true,
        ..default()
    };
    sync_double_sided_cull_mode(&mut double_sided);
    assert_eq!(double_sided.cull_mode, None);

    let mut blend = StandardMaterial {
        alpha_mode: AlphaMode::Blend,
        ..default()
    };
    sync_double_sided_cull_mode(&mut blend);
    assert_eq!(blend.cull_mode, None);

    let mut add = StandardMaterial {
        alpha_mode: AlphaMode::Add,
        ..default()
    };
    sync_double_sided_cull_mode(&mut add);
    assert_eq!(add.cull_mode, None);

    let mut opaque = StandardMaterial::default();
    sync_double_sided_cull_mode(&mut opaque);
    assert!(opaque.cull_mode.is_some());
}

#[test]
fn animated_vfx_fresnel_signed_span_and_unnormalized_distortion_match_client() {
    let eval_fresnel = |fresnel_params: Vec4, n: Vec3, view_vec: Vec3, dist_normal: Vec3| -> f32 {
        let mut fresnel_v = view_vec.normalize();
        fresnel_v += fresnel_params.w * dist_normal;
        let raw_span = fresnel_params.z - fresnel_params.x;
        let span = if raw_span >= 0.0 {
            raw_span.max(1e-4)
        } else {
            raw_span.min(-1e-4)
        };
        let f_term = ((1.0 + fresnel_params.x - n.dot(fresnel_v).abs()) / span).clamp(0.0, 1.0);
        f_term.powf(fresnel_params.y.max(1e-4))
    };

    let n = Vec3::Z;
    let view = Vec3::new(0.0, 0.6, 0.8);
    // Forward span (z > x): grazing increases Fresnel toward 1.0.
    let f_fwd_grazing = eval_fresnel(
        Vec4::new(0.0, 1.0, 0.8, 0.0),
        n,
        Vec3::new(1.0, 0.0, 0.1),
        Vec3::ZERO,
    );
    let f_fwd_center = eval_fresnel(Vec4::new(0.0, 1.0, 0.8, 0.0), n, n, Vec3::ZERO);
    assert!(f_fwd_grazing > f_fwd_center);

    // Inverted span (x > z with negative x, e.g. -0.2 -> -0.8): negative span flips the ramp
    // so center (dot=1 -> 1 - 0.2 - 1 = -0.2 -> -0.2/-0.6 = +0.333) glows while grazing clamps to 0.
    let f_inv_center = eval_fresnel(Vec4::new(-0.2, 1.0, -0.8, 0.0), n, n, Vec3::ZERO);
    let f_inv_grazing = eval_fresnel(
        Vec4::new(-0.2, 1.0, -0.8, 0.0),
        n,
        Vec3::new(1.0, 0.0, 0.1),
        Vec3::ZERO,
    );
    assert!(
        f_inv_center > 0.3 && f_inv_center > f_inv_grazing,
        "negative span must invert Fresnel ramp (center={f_inv_center}, grazing={f_inv_grazing})"
    );

    // Unnormalized distortion shifts `dot(n, view + w * dist)` directly rather than re-normalizing.
    let dist = Vec3::new(0.0, 0.0, 0.5);
    let f_dist = eval_fresnel(Vec4::new(0.0, 1.0, 1.0, 0.5), n, view, dist);
    assert!(
        (f_dist - 0.0).abs() < 1e-4,
        "unnormalized dist pushes dot >= 1.0 -> f = 0"
    );

    // Verify shader source keeps signed span guard, unnormalized distortion, and hue-before-Fresnel order.
    let wgsl = include_str!("../../viewer/src/animated_vfx.wgsl");
    assert!(wgsl.contains("select(min(raw_span, -1e-4), max(raw_span, 1e-4), raw_span >= 0.0)"));
    assert!(wgsl.contains("fresnel_v = fresnel_v + vfx.fresnel_params.w * dist_normal;"));
    let hue_pos = wgsl
        .find("eval_particle_hue(")
        .expect("eval_particle_hue call");
    let fresnel_pos = wgsl
        .find("let raw_span = vfx.fresnel_params.z")
        .expect("fresnel block");
    assert!(
        hue_pos < fresnel_pos,
        "ParticleHue must run before flat_colour and Fresnel"
    );
}

/// The game's `AnimatedVFX` and `AnimatedFlipbook` shaders multiply by the red,
/// green and blue of the flat colour and never read its alpha. They split the
/// colour between the picture and the bloom by the two bloom numbers.
#[test]
fn layered_effects_ignore_flat_alpha_and_share_the_bloom_formula() {
    let vfx = include_str!("../../viewer/src/animated_vfx.wgsl");
    let flipbook = include_str!("../../viewer/src/animated_flipbook.wgsl");
    for (name, wgsl) in [("animated_vfx", vfx), ("animated_flipbook", flipbook)] {
        assert!(wgsl.contains("flat_colour.rgb"), "{name}");
        assert!(!wgsl.contains("flat_colour.a"), "{name}");
        // The effect's own fade is the alpha of the base colour.
        assert!(wgsl.contains("* material.base_color.a"), "{name}");
        assert!(!wgsl.contains("BLOOM_SHARE"), "{name}");
    }
    let formula = |wgsl: &'static str| {
        let start = wgsl.find("const BLOOM_RETURN").expect("bloom formula");
        let end = wgsl.find("struct Vertex {").expect("vertex input");
        wgsl[start..end].trim()
    };
    assert_eq!(formula(vfx), formula(flipbook));
    assert!(
        !vfx.contains("prepass_depth"),
        "the game's AnimatedVFX reads no scene depth"
    );
}

/// A glowing world surface shows its glow at a scale of 1, added as a display
/// value, in place of the light that falls on it.
#[test]
fn world_glow_is_added_in_display_values() {
    let wgsl = include_str!("../../viewer/src/swtor_lighting.wgsl");
    assert!(wgsl.contains("lit_srgb + lamps_srgb * (1.0 - swtor_glow_mask)"));
    assert!(wgsl.contains("swtor_add_glow(final_srgb, in.material.emissive.rgb, emissive_atten)"));
}

/// The game's fog is black while it draws an additive effect. A light cone's mask
/// is black around the cone, and fog must not light that part up again.
#[test]
fn fog_only_dims_additive_effects() {
    for (name, wgsl, define) in [
        (
            "animated_vfx",
            include_str!("../../viewer/src/animated_vfx.wgsl"),
            "#ifdef AVFX_ADDITIVE",
        ),
        (
            "animated_uv",
            include_str!("../../viewer/src/animated_uv.wgsl"),
            "#ifdef AUV_ADDITIVE",
        ),
        (
            "flat",
            include_str!("../../viewer/src/flat.wgsl"),
            "#ifdef FLAT_ADDITIVE",
        ),
    ] {
        let fog = wgsl
            .rfind("swtor_apply_fog_no_sky(")
            .expect("the shader reads the fog");
        let after = &wgsl[fog..];
        let additive = after.find(define).expect("an additive branch follows");
        let branch = &after[additive..];
        let end = branch.find("#e").expect("the branch ends");
        assert!(branch[..end].contains("* (1.0 - fogged.w)"), "{name}");
        assert!(!branch[..end].contains("fogged.rgb"), "{name}");
    }
}

#[test]
fn viewer_fx_wgsl_shaders_compile_and_validate() {
    let mut cache = ShaderCache::new((), Default::default(), DownlevelFlags::empty(), load_stub);
    register_pbr_stubs(&mut cache);
    register_fog_stub(&mut cache);

    let swtor_tex_id = test_asset_id(100);
    cache.set_shader(
        swtor_tex_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/swtor_tex.wgsl"),
            "viewer/swtor_tex.wgsl",
        ),
    );

    let vfx_id = test_asset_id(101);
    cache.set_shader(
        vfx_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/animated_vfx.wgsl"),
            "viewer/animated_vfx.wgsl",
        ),
    );
    for defs in [
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("AVFX_NORMAL".into(), true),
            ShaderDefVal::Bool("AVFX_UV0".into(), true),
            ShaderDefVal::Bool("AVFX_ALPHA_BLEND".into(), true),
        ][..],
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("AVFX_ADDITIVE".into(), true),
        ][..],
    ] {
        cache
            .get(0, vfx_id, defs)
            .expect("validate animated_vfx.wgsl");
    }

    let uv_id = test_asset_id(102);
    cache.set_shader(
        uv_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/animated_uv.wgsl"),
            "viewer/animated_uv.wgsl",
        ),
    );
    for defs in [
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("AUV_NORMAL".into(), true),
            ShaderDefVal::Bool("AUV_UV0".into(), true),
            ShaderDefVal::Bool("AUV_UV1".into(), true),
            ShaderDefVal::Bool("AUV_UV2".into(), true),
            ShaderDefVal::Bool("AUV_ALPHA_BLEND".into(), true),
        ][..],
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("AUV_ADDITIVE".into(), true),
        ][..],
    ] {
        cache
            .get(0, uv_id, defs)
            .expect("validate animated_uv.wgsl");
    }

    let fb_id = test_asset_id(103);
    cache.set_shader(
        fb_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/animated_flipbook.wgsl"),
            "viewer/animated_flipbook.wgsl",
        ),
    );
    for defs in [
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("AFB_NORMAL".into(), true),
            ShaderDefVal::Bool("AFB_UV0".into(), true),
            ShaderDefVal::Bool("AFB_ALPHA_BLEND".into(), true),
        ][..],
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("AFB_ADDITIVE".into(), true),
        ][..],
    ] {
        cache
            .get(0, fb_id, defs)
            .expect("validate animated_flipbook.wgsl");
    }

    let ghost_id = test_asset_id(105);
    cache.set_shader(
        ghost_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/force_ghost.wgsl"),
            "viewer/force_ghost.wgsl",
        ),
    );
    let char_defs = &[
        ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
        ShaderDefVal::Bool("VERTEX_UVS".into(), true),
    ];
    cache
        .get(0, ghost_id, char_defs)
        .expect("validate force_ghost.wgsl");

    let proj_id = test_asset_id(106);
    cache.set_shader(
        proj_id,
        Shader::from_wgsl(
            include_str!("../../viewer_fx/src/projector_decal.wgsl"),
            "viewer_fx/projector_decal.wgsl",
        ),
    );
    cache
        .get(
            0,
            proj_id,
            &[ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2)],
        )
        .expect("validate projector_decal.wgsl");

    let soft_id = test_asset_id(107);
    cache.set_shader(
        soft_id,
        Shader::from_wgsl(
            include_str!("../../viewer_fx/src/soft_particle.wgsl"),
            "viewer_fx/soft_particle.wgsl",
        ),
    );
    for defs in [
        &[ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2)][..],
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("VERTEX_UVS_A".into(), true),
            ShaderDefVal::Bool("VERTEX_COLORS".into(), true),
            ShaderDefVal::Bool("DEPTH_PREPASS".into(), true),
        ][..],
    ] {
        cache
            .get(0, soft_id, defs)
            .expect("validate soft_particle.wgsl");
    }

    let bolt_id = test_asset_id(108);
    cache.set_shader(
        bolt_id,
        Shader::from_wgsl(
            include_str!("../../viewer_fx/src/blaster_bolt.wgsl"),
            "viewer_fx/blaster_bolt.wgsl",
        ),
    );
    cache
        .get(
            0,
            bolt_id,
            &[ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2)],
        )
        .expect("validate blaster_bolt.wgsl");

    // Validate all migrated FX and character overlay shaders in BINDLESS mode as well.
    let mut bindless_cache = ShaderCache::new(
        (),
        bevy::render::settings::WgpuFeatures::TEXTURE_BINDING_ARRAY
            | bevy::render::settings::WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
        DownlevelFlags::empty(),
        load_stub,
    );
    register_pbr_stubs(&mut bindless_cache);
    register_fog_stub(&mut bindless_cache);
    bindless_cache.set_shader(
        swtor_tex_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/swtor_tex.wgsl"),
            "viewer/swtor_tex.wgsl",
        ),
    );
    for (id, src, path) in [
        (
            vfx_id,
            include_str!("../../viewer/src/animated_vfx.wgsl"),
            "viewer/animated_vfx.wgsl",
        ),
        (
            uv_id,
            include_str!("../../viewer/src/animated_uv.wgsl"),
            "viewer/animated_uv.wgsl",
        ),
        (
            fb_id,
            include_str!("../../viewer/src/animated_flipbook.wgsl"),
            "viewer/animated_flipbook.wgsl",
        ),
        (
            ghost_id,
            include_str!("../../viewer/src/force_ghost.wgsl"),
            "viewer/force_ghost.wgsl",
        ),
        (
            proj_id,
            include_str!("../../viewer_fx/src/projector_decal.wgsl"),
            "viewer_fx/projector_decal.wgsl",
        ),
        (
            soft_id,
            include_str!("../../viewer_fx/src/soft_particle.wgsl"),
            "viewer_fx/soft_particle.wgsl",
        ),
        (
            bolt_id,
            include_str!("../../viewer_fx/src/blaster_bolt.wgsl"),
            "viewer_fx/blaster_bolt.wgsl",
        ),
    ] {
        bindless_cache.set_shader(id, Shader::from_wgsl(src, path));
    }
    let bindless_def = ShaderDefVal::Bool("BINDLESS".into(), true);
    for (id, label, base_defs) in [
        (
            vfx_id,
            "animated_vfx.wgsl (BINDLESS)",
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AVFX_NORMAL".into(), true),
                ShaderDefVal::Bool("AVFX_UV0".into(), true),
                ShaderDefVal::Bool("AVFX_ALPHA_BLEND".into(), true),
            ][..],
        ),
        (
            uv_id,
            "animated_uv.wgsl (BINDLESS)",
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AUV_NORMAL".into(), true),
                ShaderDefVal::Bool("AUV_UV0".into(), true),
                ShaderDefVal::Bool("AUV_ALPHA_BLEND".into(), true),
            ][..],
        ),
        (
            fb_id,
            "animated_flipbook.wgsl (BINDLESS)",
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AFB_NORMAL".into(), true),
                ShaderDefVal::Bool("AFB_UV0".into(), true),
                ShaderDefVal::Bool("AFB_ALPHA_BLEND".into(), true),
            ][..],
        ),
        (
            ghost_id,
            "force_ghost.wgsl (BINDLESS)",
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("VERTEX_UVS".into(), true),
            ][..],
        ),
        (
            proj_id,
            "projector_decal.wgsl (BINDLESS)",
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("VERTEX_UVS_A".into(), true),
            ][..],
        ),
        (
            soft_id,
            "soft_particle.wgsl (BINDLESS)",
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("VERTEX_UVS_A".into(), true),
                ShaderDefVal::Bool("VERTEX_COLORS".into(), true),
                ShaderDefVal::Bool("VERTEX_OUTPUT_INSTANCE_INDEX".into(), true),
            ][..],
        ),
        (
            bolt_id,
            "blaster_bolt.wgsl (BINDLESS)",
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("VERTEX_UVS_A".into(), true),
            ][..],
        ),
    ] {
        let mut defs = base_defs.to_vec();
        defs.push(bindless_def.clone());
        bindless_cache.get(0, id, &defs).expect(label);
    }
}

#[test]
fn viewer_bodies_fx_shader_keys_and_wgsl_contracts_match_client() {
    let soft_add_one = SoftParticleExt {
        max_depth: 1.0,
        is_additive: 1,
        source_blend: 2,
        dest_blend: 2,
        sharpness: 1.0,
        blur_factor: 0.0,
        normal_curvature: 0.0,
        reflect_strength: 0.0,
        has_mask: 0,
        tex2_atlassed: 0,
        mask_uv_scale: Vec2::ONE,
        mask_uv_offset: Vec2::ZERO,
        hue0: Vec4::ZERO,
        hue1: Vec4::new(0.33, 0.33, 0.33, 0.33),
        hue2: Vec4::new(0.67, 0.67, 0.67, 0.67),
        hue3: Vec4::ONE,
        use_hue_ramp: 0,
        bloom_gain: 1.0,
        erode_threshold: 0.0,
        lit_intensity: 0.0,
        instance_count: 0,
        mask_texture: None,
        instance_data: None,
        room_ramp: None,
    };
    let u_soft = SoftParticleUniform::from(&soft_add_one);
    assert_eq!(u_soft.is_additive, 1);

    let proj_wgsl = include_str!("../../viewer_fx/src/projector_decal.wgsl");
    assert!(proj_wgsl.contains("fn eval_hue_4stop("));
    assert!(proj_wgsl.contains("let layer0_alpha = out.color.a * geom0;"));
    assert!(proj_wgsl.contains("n_proj_raw / n_proj_len"));

    let soft_wgsl = include_str!("../../viewer_fx/src/soft_particle.wgsl");
    assert!(soft_wgsl.contains("if soft_ext.is_additive == 1u"));

    let bolt_wgsl = include_str!("../../viewer_fx/src/blaster_bolt.wgsl");
    assert!(bolt_wgsl.contains("base = vec4<f32>(base.rgb * base.a, base.a);"));

    let bolt_ext = BlasterBoltExt {
        hue0: Vec4::ZERO,
        hue1: Vec4::splat(0.5),
        hue2: Vec4::ONE,
        bloom_gain: 1.0,
        alpha_cutoff: 0.0079,
        use_procedural: 1,
    };
    assert_eq!(bolt_ext.use_procedural, 1);

    // Ensure ProjectorDecalExt / ProjectorDecalUniform carries 4 stops on both layers.
    assert!(std::mem::size_of::<ProjectorDecalUniform>() >= std::mem::size_of::<Vec4>() * 12);
    let _proj_type_check = std::mem::size_of::<ProjectorDecalExt>();
}

/// An additive projector adds its colour by its alpha. An alpha-blended one
/// covers what is behind it. The second was once drawn as the first, which made
/// thin clouds glare.
#[test]
fn projectors_keep_their_blend() {
    use bevy::pbr::MeshPipelineKey;
    use bevy::render::render_resource::{
        BlendFactor, BlendState, ColorTargetState, ColorWrites, FragmentState,
        RenderPipelineDescriptor, TextureFormat, VertexState,
    };

    for (mesh_key, before, factors) in [
        (
            MeshPipelineKey::BLEND_ALPHA,
            BlendState::ALPHA_BLENDING,
            (BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha),
        ),
        (
            MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA,
            BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            (BlendFactor::SrcAlpha, BlendFactor::One),
        ),
    ] {
        let mut made = RenderPipelineDescriptor {
            vertex: VertexState::default(),
            fragment: Some(FragmentState {
                targets: vec![Some(ColorTargetState {
                    format: TextureFormat::Rgba16Float,
                    blend: Some(before),
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        };
        ProjectorDecalExt::specialize_blend(&mut made, mesh_key);
        let blend = made.fragment.unwrap().targets[0].clone().unwrap().blend;
        let color = blend.unwrap().color;
        assert_eq!((color.src_factor, color.dst_factor), factors);
    }
}

#[test]
fn prepass_pipeline_preserves_skinned_vertex_layout() {
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Indices, MeshVertexBufferLayouts, PrimitiveTopology, VertexAttributeValues};
    use bevy::pbr::{MaterialExtensionKey, MeshPipelineKey};
    use bevy::render::render_resource::{
        CompareFunction, DepthStencilState, RenderPipelineDescriptor, VertexState,
    };

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; 3]);
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_JOINT_INDEX,
        VertexAttributeValues::Uint16x4(vec![[0u16, 0, 0, 0]; 3]),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0, 0.0, 0.0, 0.0]; 3]);
    mesh.insert_indices(Indices::U32(vec![0, 1, 2]));

    let mut layouts = MeshVertexBufferLayouts::default();
    let layout = mesh.get_mesh_vertex_buffer_layout(&mut layouts);
    let skinned_buffer_layout = layout
        .0
        .get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            Mesh::ATTRIBUTE_JOINT_INDEX.at_shader_location(5),
            Mesh::ATTRIBUTE_JOINT_WEIGHT.at_shader_location(6),
        ])
        .expect("build skinned vertex buffer layout");

    let make_prepass_descriptor = || RenderPipelineDescriptor {
        label: Some("pbr_prepass_pipeline".into()),
        layout: vec![],
        immediate_size: 0,
        vertex: VertexState {
            shader: default(),
            shader_defs: vec![ShaderDefVal::Bool("PREPASS_PIPELINE".into(), true)],
            entry_point: Some("vertex".into()),
            buffers: vec![skinned_buffer_layout.clone()],
        },
        primitive: default(),
        depth_stencil: Some(DepthStencilState {
            format: bevy::render::render_resource::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::GreaterEqual),
            stencil: default(),
            bias: default(),
        }),
        multisample: default(),
        fragment: None,
        zero_initialize_workgroup_memory: false,
    };

    let mut auv_desc = make_prepass_descriptor();
    AnimatedUvExt::specialize_pipeline(
        &mut auv_desc,
        &layout,
        MaterialExtensionKey {
            mesh_key: MeshPipelineKey::BLEND_ALPHA,
            bind_group_data: AnimatedUvKey {
                is_alpha_blend: true,
            },
        },
    )
    .expect("AnimatedUvExt prepass specialize");

    let mut avfx_desc = make_prepass_descriptor();
    AnimatedVfxExt::specialize_pipeline(
        &mut avfx_desc,
        &layout,
        MaterialExtensionKey {
            mesh_key: MeshPipelineKey::BLEND_ALPHA,
            bind_group_data: AnimatedVfxKey {
                is_alpha_blend: true,
                has_layer2: false,
                has_layer3: false,
                has_distortion: false,
                has_fresnel: false,
                has_hue: false,
            },
        },
    )
    .expect("AnimatedVfxExt prepass specialize");

    let mut afb_desc = make_prepass_descriptor();
    AnimatedFlipbookExt::specialize_pipeline(
        &mut afb_desc,
        &layout,
        MaterialExtensionKey {
            mesh_key: MeshPipelineKey::BLEND_ALPHA,
            bind_group_data: AnimatedFlipbookKey {
                is_alpha_blend: true,
            },
        },
    )
    .expect("AnimatedFlipbookExt prepass specialize");

    for (name, desc) in [
        ("AnimatedUvExt", &auv_desc),
        ("AnimatedVfxExt", &avfx_desc),
        ("AnimatedFlipbookExt", &afb_desc),
    ] {
        assert_eq!(
            desc.vertex.buffers,
            vec![skinned_buffer_layout.clone()],
            "{name} modified prepass vertex buffers"
        );
        let locations: Vec<u32> = desc.vertex.buffers[0]
            .attributes
            .iter()
            .map(|a| a.shader_location)
            .collect();
        assert!(
            locations.contains(&5) && locations.contains(&6),
            "{name} stripped joint attributes from prepass layout: {locations:?}"
        );
        assert_eq!(
            desc.depth_stencil
                .as_ref()
                .and_then(|ds| ds.depth_write_enabled),
            Some(true),
            "{name} modified prepass depth_write_enabled"
        );
        assert_eq!(
            desc.vertex.shader_defs,
            vec![ShaderDefVal::Bool("PREPASS_PIPELINE".into(), true)],
            "{name} added forward shader defs to prepass pipeline"
        );
    }
}

#[test]
fn specialized_shader_permutations_validate() {
    use bevy::render::settings::WgpuFeatures;
    use bevy::shader::{ShaderCache, ShaderDefVal};

    let mut cache = ShaderCache::new(
        (),
        WgpuFeatures::empty(),
        DownlevelFlags::empty(),
        load_stub,
    );
    register_pbr_stubs(&mut cache);
    register_fog_stub(&mut cache);
    let swtor_tex_id = test_asset_id(200);
    let vfx_id = test_asset_id(201);
    let soft_id = test_asset_id(202);
    cache.set_shader(
        swtor_tex_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/swtor_tex.wgsl"),
            "viewer/swtor_tex.wgsl",
        ),
    );
    cache.set_shader(
        vfx_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/animated_vfx.wgsl"),
            "viewer/animated_vfx.wgsl",
        ),
    );
    cache.set_shader(
        soft_id,
        Shader::from_wgsl(
            include_str!("../../viewer_fx/src/soft_particle.wgsl"),
            "viewer_fx/soft_particle.wgsl",
        ),
    );

    let vfx_full_defs = [
        ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
        ShaderDefVal::Bool("AVFX_ALPHA_BLEND".into(), true),
        ShaderDefVal::Bool("AVFX_LAYER2".into(), true),
        ShaderDefVal::Bool("AVFX_LAYER3".into(), true),
        ShaderDefVal::Bool("AVFX_DISTORTION".into(), true),
        ShaderDefVal::Bool("AVFX_FRESNEL".into(), true),
        ShaderDefVal::Bool("AVFX_HUE".into(), true),
    ];
    cache
        .get(0, vfx_id, &vfx_full_defs)
        .expect("validate animated_vfx.wgsl specialized full");

    let soft_full_defs = [
        ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
        ShaderDefVal::Bool("VERTEX_UVS_A".into(), true),
        ShaderDefVal::Bool("VERTEX_COLORS".into(), true),
        ShaderDefVal::Bool("PARTICLE_HUE".into(), true),
        ShaderDefVal::Bool("PARTICLE_MASK".into(), true),
        ShaderDefVal::Bool("PARTICLE_LIT".into(), true),
    ];
    cache
        .get(0, soft_id, &soft_full_defs)
        .expect("validate soft_particle.wgsl specialized full");

    let mut bindless_cache = ShaderCache::new(
        (),
        WgpuFeatures::TEXTURE_BINDING_ARRAY
            | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
        DownlevelFlags::empty(),
        load_stub,
    );
    register_pbr_stubs(&mut bindless_cache);
    register_fog_stub(&mut bindless_cache);
    bindless_cache.set_shader(
        swtor_tex_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/swtor_tex.wgsl"),
            "viewer/swtor_tex.wgsl",
        ),
    );
    bindless_cache.set_shader(
        vfx_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/animated_vfx.wgsl"),
            "viewer/animated_vfx.wgsl",
        ),
    );
    bindless_cache.set_shader(
        soft_id,
        Shader::from_wgsl(
            include_str!("../../viewer_fx/src/soft_particle.wgsl"),
            "viewer_fx/soft_particle.wgsl",
        ),
    );

    let mut vfx_bindless = vfx_full_defs.to_vec();
    vfx_bindless.push(ShaderDefVal::Bool("BINDLESS".into(), true));
    bindless_cache
        .get(0, vfx_id, &vfx_bindless)
        .expect("validate animated_vfx.wgsl specialized full (BINDLESS)");

    let mut soft_bindless = soft_full_defs.to_vec();
    soft_bindless.push(ShaderDefVal::Bool("BINDLESS".into(), true));
    bindless_cache
        .get(0, soft_id, &soft_bindless)
        .expect("validate soft_particle.wgsl specialized full (BINDLESS)");

    let prev = viewer::uber::is_minspec_shader_tier();
    viewer::uber::set_minspec_shader_tier(true);
    assert!(viewer::uber::is_minspec_shader_tier());
    viewer::uber::set_minspec_shader_tier(prev);
}

fn register_char_stubs(cache: &mut ShaderCache<(), ()>) {
    let stubs: &[(&str, &str)] = &[
        (
            "bevy_pbr::mesh_types",
            r#"
#define_import_path bevy_pbr::mesh_types
const MESH_FLAGS_SHADOW_RECEIVER_BIT: u32 = 1u;
"#,
        ),
        (
            "bevy_pbr::mesh_view_types",
            r#"
#define_import_path bevy_pbr::mesh_view_types
const DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT: u32 = 1u;
struct View {
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    world_position: vec3<f32>,
}
struct Globals {
    time: f32,
}
struct DirectionalLight {
    direction_to_light: vec3<f32>,
    flags: u32,
    color: vec4<f32>,
}
struct Lights {
    ambient_color: vec4<f32>,
    n_directional_lights: u32,
    directional_lights: array<DirectionalLight, 4>,
}
"#,
        ),
        (
            "bevy_pbr::mesh_view_bindings",
            r#"
#define_import_path bevy_pbr::mesh_view_bindings
#import bevy_pbr::mesh_view_types::{View, Globals, Lights}
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(3) var<uniform> globals: Globals;
@group(0) @binding(4) var<uniform> lights: Lights;
"#,
        ),
        (
            "bevy_pbr::pbr_types",
            r#"
#define_import_path bevy_pbr::pbr_types
const STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT: u32 = 2u;
const STANDARD_MATERIAL_FLAGS_UNLIT_BIT: u32 = 32u;
struct StandardMaterial {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    perceptual_roughness: f32,
    metallic: f32,
    flags: u32,
    uv_transform: mat3x3<f32>,
}
struct PbrInput {
    material: StandardMaterial,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    N: vec3<f32>,
    V: vec3<f32>,
    frag_coord: vec4<f32>,
    is_orthographic: bool,
    flags: u32,
}
"#,
        ),
        (
            "bevy_pbr::pbr_functions",
            r#"
#define_import_path bevy_pbr::pbr_functions
#import bevy_pbr::pbr_types::{PbrInput, StandardMaterial}
fn calculate_view(world_pos: vec4<f32>, is_ortho: bool) -> vec3<f32> {
    return vec3<f32>(0.0, 0.0, 1.0);
}
fn alpha_discard(mat: StandardMaterial, col: vec4<f32>) -> vec4<f32> {
    return col;
}
fn main_pass_post_lighting_processing(input: PbrInput, col: vec4<f32>) -> vec4<f32> {
    return col;
}
fn prepare_world_normal(n: vec3<f32>, double_sided: bool, is_front: bool) -> vec3<f32> {
    return n;
}
"#,
        ),
        (
            "bevy_pbr::shadows",
            r#"
#define_import_path bevy_pbr::shadows
fn fetch_directional_shadow(idx: u32, pos: vec4<f32>, n: vec3<f32>, z: f32) -> f32 {
    return 1.0;
}
"#,
        ),
        (
            "bevy_pbr::prepass_io",
            r#"
#define_import_path bevy_pbr::prepass_io
#import bevy_pbr::forward_io::{VertexOutput, FragmentOutput}
"#,
        ),
        (
            "bevy_pbr::pbr_deferred_functions",
            r#"
#define_import_path bevy_pbr::pbr_deferred_functions
#import bevy_pbr::forward_io::{VertexOutput, FragmentOutput}
#import bevy_pbr::pbr_types::PbrInput
fn deferred_output(in: VertexOutput, pbr_input: PbrInput) -> FragmentOutput {
    var out: FragmentOutput;
    out.color = vec4<f32>(1.0);
    return out;
}
"#,
        ),
        (
            "viewer::swtor_char_lighting",
            r#"
#define_import_path viewer::swtor_char_lighting
#import bevy_pbr::pbr_types::PbrInput
const SWTOR_SURFACE_CHARACTER: u32 = 1u;
const SWTOR_MIN_RETURN_COLOR: f32 = 0.0;
struct SwtorLightingUniform {
    bloom_params: vec4<f32>,
}
struct SwtorLightCell {
    count: u32,
}
struct SwtorListedLightNear {
    index: u32,
    reaches: bool,
}
struct GpuSwtorLocalLight {
    color: vec3<f32>,
}
struct SwtorCssResult {
    base_weight: f32,
    key_rgb: vec3<f32>,
    amb_rgb: vec3<f32>,
}
#ifdef BINDLESS
fn swtor_read_lighting(texels: u32) -> SwtorLightingUniform {
    return SwtorLightingUniform(vec4<f32>(0.0));
}
fn swtor_light_cell(lights: u32, pos: vec3<f32>) -> SwtorLightCell {
    return SwtorLightCell(0u);
}
fn swtor_light_cell_index(lights: u32, cell: SwtorLightCell, slot: u32) -> u32 {
    return 0u;
}
fn swtor_listed_light_near(lights: u32, idx: u32, pos: vec3<f32>, surf: u32) -> SwtorListedLightNear {
    return SwtorListedLightNear(0u, false);
}
fn swtor_listed_light(lights: u32, near: SwtorListedLightNear) -> GpuSwtorLocalLight {
    return GpuSwtorLocalLight(vec3<f32>(0.0));
}
fn swtor_sample_cloud_shadow(l: SwtorLightingUniform, p: vec3<f32>, t: u32, s: u32, m: u32) -> f32 {
    return 1.0;
}
fn swtor_sample_ramp(t: u32, s: u32, u: f32, v: f32) -> vec3<f32> {
    return vec3<f32>(1.0);
}
fn swtor_eval_garment_local_light_one(pbr_input: PbrInput, N: vec3<f32>, geom_N: vec3<f32>, V: vec3<f32>, d: vec3<f32>, g: vec4<f32>, m: f32, vz: f32, light: GpuSwtorLocalLight, gobo: u32, falloff: u32, rs: u32) -> vec3<f32> {
    return vec3<f32>(0.0);
}
fn swtor_eval_hair_local_light_one(pbr_input: PbrInput, N: vec3<f32>, geom_N: vec3<f32>, V: vec3<f32>, d: vec3<f32>, ht: vec3<f32>, g: vec4<f32>, pmb: f32, hdm: bool, dmt: u32, dms: u32, vz: f32, light: GpuSwtorLocalLight, gobo: u32, falloff: u32, rs: u32) -> vec3<f32> {
    return vec3<f32>(0.0);
}
fn swtor_eval_skin_local_light_one(pbr_input: PbrInput, N: vec3<f32>, geom_N: vec3<f32>, V: vec3<f32>, sd: vec3<f32>, d: vec3<f32>, fs: vec3<f32>, fm: f32, fb: f32, g: vec4<f32>, vz: f32, light: GpuSwtorLocalLight, gobo: u32, falloff: u32, rs: u32) -> vec3<f32> {
    return vec3<f32>(0.0);
}
#else
fn swtor_read_lighting(texels: texture_2d<f32>) -> SwtorLightingUniform {
    return SwtorLightingUniform(vec4<f32>(0.0));
}
fn swtor_light_cell(lights: texture_2d<f32>, pos: vec3<f32>) -> SwtorLightCell {
    return SwtorLightCell(0u);
}
fn swtor_light_cell_index(lights: texture_2d<f32>, cell: SwtorLightCell, slot: u32) -> u32 {
    return 0u;
}
fn swtor_listed_light_near(lights: texture_2d<f32>, idx: u32, pos: vec3<f32>, surf: u32) -> SwtorListedLightNear {
    return SwtorListedLightNear(0u, false);
}
fn swtor_listed_light(lights: texture_2d<f32>, near: SwtorListedLightNear) -> GpuSwtorLocalLight {
    return GpuSwtorLocalLight(vec3<f32>(0.0));
}
fn swtor_sample_cloud_shadow(l: SwtorLightingUniform, p: vec3<f32>, t: texture_2d<f32>, s: sampler, m: texture_2d<f32>) -> f32 {
    return 1.0;
}
fn swtor_sample_ramp(t: texture_2d<f32>, s: sampler, u: f32, v: f32) -> vec3<f32> {
    return vec3<f32>(1.0);
}
fn swtor_eval_garment_local_light_one(pbr_input: PbrInput, N: vec3<f32>, geom_N: vec3<f32>, V: vec3<f32>, d: vec3<f32>, g: vec4<f32>, m: f32, vz: f32, light: GpuSwtorLocalLight, gobo: texture_2d<f32>, falloff: texture_2d<f32>, rs: sampler) -> vec3<f32> {
    return vec3<f32>(0.0);
}
fn swtor_eval_hair_local_light_one(pbr_input: PbrInput, N: vec3<f32>, geom_N: vec3<f32>, V: vec3<f32>, d: vec3<f32>, ht: vec3<f32>, g: vec4<f32>, pmb: f32, hdm: bool, dmt: texture_2d<f32>, dms: sampler, vz: f32, light: GpuSwtorLocalLight, gobo: texture_2d<f32>, falloff: texture_2d<f32>, rs: sampler) -> vec3<f32> {
    return vec3<f32>(0.0);
}
fn swtor_eval_skin_local_light_one(pbr_input: PbrInput, N: vec3<f32>, geom_N: vec3<f32>, V: vec3<f32>, sd: vec3<f32>, d: vec3<f32>, fs: vec3<f32>, fm: f32, fb: f32, g: vec4<f32>, vz: f32, light: GpuSwtorLocalLight, gobo: texture_2d<f32>, falloff: texture_2d<f32>, rs: sampler) -> vec3<f32> {
    return vec3<f32>(0.0);
}
#endif
fn swtor_set_local_specular_aa(N: vec3<f32>) {}
fn swtor_fetch_directional_shadow_ex(k: u32, wp: vec4<f32>, wn: vec3<f32>, vz: f32, fc: vec2<f32>, l: SwtorLightingUniform, d: bool, sid: u32) -> f32 { return 1.0; }
fn swtor_linear_to_srgb(c: vec3<f32>) -> vec3<f32> { return c; }
fn swtor_srgb_to_linear(c: vec3<f32>) -> vec3<f32> { return c; }
fn swtor_extract_gloss(pbr_input: PbrInput) -> vec4<f32> { return vec4<f32>(0.5); }
fn swtor_read_room_params(l: SwtorLightingUniform) -> vec4<f32> { return vec4<f32>(1.0, 0.35, 1.0, 0.0); }
fn swtor_read_diffuse_tint(l: SwtorLightingUniform) -> vec3<f32> { return vec3<f32>(1.0); }
fn swtor_resolve_character_light(l: SwtorLightingUniform, d: vec3<f32>, g: bool) -> vec4<f32> { return vec4<f32>(d, 1.0); }
fn swtor_eval_css_lighting(l: SwtorLightingUniform, N: vec3<f32>, h: bool) -> SwtorCssResult { return SwtorCssResult(1.0, vec3<f32>(0.0), vec3<f32>(0.0)); }
fn swtor_eval_garment_css_lighting(l: SwtorLightingUniform, N: vec3<f32>, V: vec3<f32>, m: f32) -> SwtorCssResult { return SwtorCssResult(1.0, vec3<f32>(0.0), vec3<f32>(0.0)); }
fn swtor_primary_dir_light_index(n_dir: u32) -> u32 { return 0u; }
fn swtor_apply_character_fog(c: vec3<f32>, wp: vec3<f32>, l: SwtorLightingUniform) -> vec4<f32> { return vec4<f32>(c, 0.0); }
fn swtor_output_bloom_alpha(flags: u32, a: f32, sb: f32, em: f32, l: SwtorLightingUniform, bp: vec2<f32>, s: f32) -> f32 { return a; }
fn swtor_spec_bloom(el: vec3<f32>, g: vec3<f32>, st: f32, s: f32, bp: vec2<f32>) -> f32 { return 0.0; }
fn swtor_player_dissolve_should_discard(fc: vec2<f32>, df: f32) -> bool { return false; }
fn swtor_fur_sheen(N: vec3<f32>, V: vec3<f32>, ndotl: f32, d: vec3<f32>) -> vec3<f32> { return vec3<f32>(0.0); }
fn swtor_sample_ssao(fc: vec2<f32>) -> f32 { return 1.0; }
fn swtor_char_ao(s: f32) -> f32 { return s; }
fn swtor_char_ao_brightness(u: f32, ao: f32, shadow: f32) -> f32 { return 1.0; }
fn swtor_sample_envmap_reflection(N: vec3<f32>, V: vec3<f32>, g: vec4<f32>, m: f32, rp: vec4<f32>) -> vec4<f32> { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
fn swtor_blend_envmap(er: vec3<f32>, el: vec3<f32>, s: f32) -> vec3<f32> { return vec3<f32>(0.0); }
"#,
        ),
    ];
    for (idx, (name, src)) in stubs.iter().enumerate() {
        cache.set_shader(
            test_asset_id((idx + 50) as u128),
            Shader::from_wgsl(*src, *name),
        );
    }
}

#[test]
fn character_palette_shaders_validate() {
    use bevy::render::settings::WgpuFeatures;
    use bevy::shader::{ShaderCache, ShaderDefVal};

    let shaders = [
        (
            "garment.wgsl",
            test_asset_id(301),
            include_str!("../../viewer/src/garment.wgsl"),
            "viewer/garment.wgsl",
        ),
        (
            "garment_scrolling.wgsl",
            test_asset_id(302),
            include_str!("../../viewer/src/garment_scrolling.wgsl"),
            "viewer/garment_scrolling.wgsl",
        ),
        (
            "hair.wgsl",
            test_asset_id(303),
            include_str!("../../viewer/src/hair.wgsl"),
            "viewer/hair.wgsl",
        ),
        (
            "skin.wgsl",
            test_asset_id(304),
            include_str!("../../viewer/src/skin.wgsl"),
            "viewer/skin.wgsl",
        ),
    ];

    for bindless in [false, true] {
        let features = if bindless {
            WgpuFeatures::TEXTURE_BINDING_ARRAY
                | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        } else {
            WgpuFeatures::empty()
        };
        let mut cache = ShaderCache::new((), features, DownlevelFlags::empty(), load_stub);
        register_pbr_stubs(&mut cache);
        register_char_stubs(&mut cache);
        cache.set_shader(
            test_asset_id(300),
            Shader::from_wgsl(
                include_str!("../../viewer/src/swtor_tex.wgsl"),
                "viewer/swtor_tex.wgsl",
            ),
        );
        for &(_, id, src, path) in &shaders {
            cache.set_shader(id, Shader::from_wgsl(src, path));
        }

        let mut defs = vec![
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("VERTEX_UVS".into(), true),
            ShaderDefVal::Bool("VERTEX_TANGENTS".into(), true),
        ];
        if bindless {
            defs.push(ShaderDefVal::Bool("BINDLESS".into(), true));
        }
        for &(name, id, _, _) in &shaders {
            cache
                .get(0, id, &defs)
                .unwrap_or_else(|e| panic!("validate {name} (bindless={bindless}): {e:?}"));
        }
    }
}

/// The game discards additive pixels by the brightness of their stored colour.
/// Testing the linear colour cut the light shafts under a holocall into hard
/// shapes.
#[test]
fn additive_discards_test_the_stored_brightness() {
    for (name, wgsl) in [
        (
            "soft_particle",
            include_str!("../../viewer_fx/src/soft_particle.wgsl"),
        ),
        (
            "projector_decal",
            include_str!("../../viewer_fx/src/projector_decal.wgsl"),
        ),
        (
            "saber_blade",
            include_str!("../../viewer_fx/src/saber_blade.wgsl"),
        ),
    ] {
        assert!(wgsl.contains("vec3<f32>(1.0 / 2.2)"), "{name}");
        assert!(
            wgsl.contains("stored_luma(out.color.rgb) < 0.0078125")
                || wgsl.contains("stored_luma(rgb) < 0.0078125"),
            "{name}"
        );
        assert!(!wgsl.contains("luma < 0.0078125"), "{name}");
    }
}
