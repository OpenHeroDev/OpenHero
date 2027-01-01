//! Unit tests for character material render states and WGSL shader compilation.

use bevy::asset::AssetId;
use bevy::asset::uuid::Uuid;
use bevy::prelude::*;
use bevy::render::render_resource::DownlevelFlags;
use bevy::render::settings::WgpuFeatures;
use bevy::shader::{
    Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal, ValidateShader,
};

fn test_asset_id(n: u128) -> AssetId<Shader> {
    AssetId::Uuid {
        uuid: Uuid::from_u128(0x5074_0000_0000_4000_8000_0000_0000_0000 | n),
    }
}

fn load_stub(
    _: &(),
    source: ShaderCacheSource<'_>,
    _: &ValidateShader,
) -> Result<(), ShaderCacheError> {
    // What the graphics API would check when the game loads the shader.
    let ShaderCacheSource::Naga(module) = source else {
        panic!("the cache is expected to hand over assembled modules");
    };
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("invalid shader: {}", e.emit_to_string("")));
    Ok(())
}

fn register_bevy_pbr_stubs(cache: &mut ShaderCache<(), ()>) {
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
const POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT: u32 = 1u;
const POINT_LIGHT_FLAGS_SPOT_LIGHT_Y_NEGATIVE: u32 = 2u;

struct DirectionalCascade {
    clip_from_world: mat4x4<f32>,
    texel_size: f32,
    far_bound: f32,
}

struct DirectionalLight {
    direction_to_light: vec3<f32>,
    flags: u32,
    color: vec4<f32>,
    num_cascades: u32,
    cascades_overlap_proportion: f32,
    depth_texture_base_index: u32,
    shadow_depth_bias: f32,
    shadow_normal_bias: f32,
    cascades: array<DirectionalCascade, 4>,
}

struct Lights {
    directional_lights: array<DirectionalLight, 4>,
    ambient_color: vec4<f32>,
    n_directional_lights: u32,
    spot_light_shadowmap_offset: i32,
}

struct ClusterLight {
    position_radius: vec4<f32>,
    color_inverse_square_range: vec4<f32>,
    light_custom_data: vec4<f32>,
    flags: u32,
    shadow_depth_bias: f32,
    shadow_normal_bias: f32,
    spot_light_tan_angle: f32,
    shadow_map_near_z: f32,
}

struct ClusteredLights {
    data: array<ClusterLight>,
}

struct View {
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    clip_from_world: mat4x4<f32>,
    world_position: vec3<f32>,
    viewport: vec4<f32>,
    main_pass_viewport: vec4<f32>,
}

struct Globals {
    time: f32,
    frame_count: u32,
}

struct LightProbes {
    view_rotation: vec4<f32>,
    view_cubemap_index: i32,
    smallest_specular_mip_level_for_view: u32,
}
"#,
        ),
        (
            "bevy_pbr::mesh_view_bindings",
            r#"
#define_import_path bevy_pbr::mesh_view_bindings
#import bevy_pbr::mesh_view_types::{View, Lights, ClusteredLights, Globals, LightProbes}
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> lights: Lights;
@group(0) @binding(2) var<storage, read> clustered_lights: ClusteredLights;
@group(0) @binding(3) var<uniform> globals: Globals;
@group(0) @binding(4) var directional_shadow_textures: texture_depth_2d_array;
#ifdef SURFACE_LAMPS_ARE_USABLE
@group(0) @binding(41) var<storage> surface_lamps: array<vec4<f32>>;
#endif
#ifdef SCREEN_SPACE_AMBIENT_OCCLUSION
@group(0) @binding(17) var screen_space_ambient_occlusion_texture: texture_2d<f32>;
#endif
#ifdef ENVIRONMENT_MAP
@group(0) @binding(5) var<uniform> light_probes: LightProbes;
@group(0) @binding(6) var environment_map_sampler: sampler;
#ifdef MULTIPLE_LIGHT_PROBES_IN_ARRAY
@group(0) @binding(7) var specular_environment_maps: binding_array<texture_cube<f32>, 8u>;
#else
@group(0) @binding(7) var specular_environment_map: texture_cube<f32>;
#endif
#endif
"#,
        ),
        (
            "bevy_pbr::utils",
            r#"
#define_import_path bevy_pbr::utils
fn one_at_a_time(own: u32) -> u32 { return own; }
"#,
        ),
        (
            "bevy_pbr::pbr_types",
            r#"
#define_import_path bevy_pbr::pbr_types
const STANDARD_MATERIAL_FLAGS_UNLIT_BIT: u32 = 1u;
const STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT: u32 = 2u;
const STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT: u32 = 256u;

struct StandardMaterial {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    uv_transform: mat3x3<f32>,
    perceptual_roughness: f32,
    metallic: f32,
    flags: u32,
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
            "bevy_pbr::clustered_forward",
            r#"
#define_import_path bevy_pbr::clustered_forward
struct ClusterRanges {
    first_point_light_index_offset: u32,
    first_spot_light_index_offset: u32,
    first_reflection_probe_index_offset: u32,
}
fn view_fragment_cluster_index(xy: vec2<f32>, view_z: f32, is_ortho: bool) -> u32 { return 0u; }
fn unpack_clusterable_object_index_ranges(idx: u32) -> ClusterRanges {
    return ClusterRanges(0u, 0u, 0u);
}
fn get_clusterable_object_id(i: u32) -> u32 { return i; }
"#,
        ),
        (
            "bevy_pbr::shadows",
            r#"
#define_import_path bevy_pbr::shadows
fn fetch_directional_shadow(id: u32, wp: vec4<f32>, wn: vec3<f32>, vz: f32, fc: vec2<f32>) -> f32 { return 1.0; }
fn fetch_point_shadow(id: u32, wp: vec4<f32>, wn: vec3<f32>, fc: vec2<f32>) -> f32 { return 1.0; }
fn fetch_spot_shadow(id: u32, wp: vec4<f32>, wn: vec3<f32>, near_z: f32, fc: vec2<f32>) -> f32 { return 1.0; }
fn world_to_directional_light_local(light_id: u32, cascade_index: u32, offset_position: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(0.5, 0.5, 0.5, 1.0);
}
"#,
        ),
        (
            "bevy_pbr::shadow_sampling",
            r#"
#define_import_path bevy_pbr::shadow_sampling
fn sample_shadow_map_hardware(light_local: vec2<f32>, depth: f32, array_index: i32) -> f32 { return 1.0; }
fn sample_shadow_map_castano_thirteen(light_local: vec2<f32>, depth: f32, array_index: i32) -> f32 { return 1.0; }
"#,
        ),
        (
            "bevy_pbr::spot_shadow",
            r#"
#define_import_path bevy_pbr::spot_shadow
struct SpotShadowView {
    clip_from_world: mat4x4<f32>,
    atlas: vec4<f32>,
    params: vec4<f32>,
}
struct SpotShadowPoint {
    uv: vec2<f32>,
    depth: f32,
    valid: bool,
}
fn spot_shadow_view(light_id: u32) -> SpotShadowView {
    var shadow: SpotShadowView;
    shadow.params = vec4<f32>(1.0 / 2048.0, 0.0, f32(light_id), 1.0);
    return shadow;
}
fn spot_shadow_project(shadow: SpotShadowView, world_position: vec3<f32>) -> SpotShadowPoint {
    return SpotShadowPoint(world_position.xy, world_position.z, true);
}
fn spot_shadow_compare(shadow: SpotShadowView, uv: vec2<f32>, depth: f32) -> f32 { return 1.0; }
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
    @location(5) @interpolate(flat) instance_index: u32,
}
struct FragmentOutput {
    @location(0) color: vec4<f32>,
}
"#,
        ),
        (
            "bevy_pbr::prepass_io",
            r#"
#define_import_path bevy_pbr::prepass_io
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) world_tangent: vec4<f32>,
    @location(4) previous_world_position: vec4<f32>,
    @location(5) @interpolate(flat) instance_index: u32,
}
struct FragmentOutput {
    @location(0) color: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) motion_vector: vec2<f32>,
}
"#,
        ),
        (
            "bevy_pbr::pbr_prepass_functions",
            r#"
#define_import_path bevy_pbr::pbr_prepass_functions
#import bevy_pbr::prepass_io::VertexOutput
fn prepass_alpha_discard(in: VertexOutput) {}
fn calculate_motion_vector(world_pos: vec4<f32>, prev_world_pos: vec4<f32>) -> vec2<f32> {
    return vec2<f32>(0.0, 0.0);
}
"#,
        ),
        (
            "bevy_render::view",
            r#"
#define_import_path bevy_render::view
struct View {
    clip_from_view: mat4x4<f32>,
    main_pass_viewport: vec4<f32>,
}
"#,
        ),
        (
            "bevy_core_pipeline::fullscreen_vertex_shader",
            r#"
#define_import_path bevy_core_pipeline::fullscreen_vertex_shader
struct FullscreenVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
"#,
        ),
        (
            "bevy_pbr::pbr_deferred_functions",
            r#"
#define_import_path bevy_pbr::pbr_deferred_functions
#import bevy_pbr::prepass_io::{VertexOutput, FragmentOutput}
#import bevy_pbr::pbr_types::PbrInput
fn deferred_output(in: VertexOutput, pbr_input: PbrInput) -> FragmentOutput {
    var out: FragmentOutput;
    out.color = vec4<f32>(0.0);
    return out;
}
"#,
        ),
        (
            "bevy_pbr::pbr_functions",
            r#"
#define_import_path bevy_pbr::pbr_functions
#import bevy_pbr::pbr_types::{PbrInput, StandardMaterial}
fn prepare_world_normal(n: vec3<f32>, double_sided: bool, is_front: bool) -> vec3<f32> { return n; }
fn calculate_view(world_pos: vec4<f32>, is_ortho: bool) -> vec3<f32> { return vec3<f32>(0.0, 0.0, 1.0); }
fn alpha_discard(mat: StandardMaterial, col: vec4<f32>) -> vec4<f32> { return col; }
fn main_pass_post_lighting_processing(input: PbrInput, col: vec4<f32>) -> vec4<f32> { return col; }
#ifdef PREMULTIPLY_ALPHA
fn premultiply_alpha(flags: u32, col: vec4<f32>) -> vec4<f32> { return col; }
#endif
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
    normal_map_texture: u32,
    normal_map_sampler: u32,
}
@group(2) @binding(10) var<storage> material_indices: array<MaterialIndices>;
@group(2) @binding(11) var<storage> material_array: array<StandardMaterial>;
#else
@group(2) @binding(0) var<uniform> material: StandardMaterial;
@group(2) @binding(1) var base_color_texture: texture_2d<f32>;
@group(2) @binding(2) var base_color_sampler: sampler;
@group(2) @binding(3) var normal_map_texture: texture_2d<f32>;
@group(2) @binding(4) var normal_map_sampler: sampler;
#endif
"#,
        ),
        (
            "bevy_pbr::pbr_fragment",
            r#"
#define_import_path bevy_pbr::pbr_fragment
#ifdef PREPASS_PIPELINE
#import bevy_pbr::prepass_io::VertexOutput
#else
#import bevy_pbr::forward_io::VertexOutput
#endif
#import bevy_pbr::pbr_types::{PbrInput, StandardMaterial}
fn pbr_input_from_standard_material(in: VertexOutput, is_front: bool) -> PbrInput {
    return pbr_input_from_material_slot(in, is_front, 0u);
}
fn pbr_input_from_material_slot(in: VertexOutput, is_front: bool, slot: u32) -> PbrInput {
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
        (
            "bevy_pbr::prepass_utils",
            r#"
#define_import_path bevy_pbr::prepass_utils
fn prepass_depth(frag_coord: vec4<f32>, sample_index: u32) -> f32 { return 0.5; }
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
fn mesh_position_local_to_world(m: mat4x4<f32>, p: vec4<f32>) -> vec4<f32> { return m * p; }
fn mesh_normal_local_to_world(n: vec3<f32>, instance_index: u32) -> vec3<f32> { return n; }
fn mesh_tangent_local_to_world(m: mat4x4<f32>, t: vec4<f32>, instance_index: u32) -> vec4<f32> { return t; }
"#,
        ),
        (
            "bevy_pbr::skinning",
            r#"
#define_import_path bevy_pbr::skinning
"#,
        ),
        (
            "bevy_pbr::mesh_bindings",
            r#"
#define_import_path bevy_pbr::mesh_bindings
struct Mesh {
    material_and_lightmap_bind_group_slot: u32,
}
@group(1) @binding(0) var<storage> mesh: array<Mesh>;
"#,
        ),
        (
            "bevy_render::bindless",
            r#"
#define_import_path bevy_render::bindless
#ifdef BINDLESS
@group(#{MATERIAL_BIND_GROUP}) @binding(51) var bindless_samplers_filtering: binding_array<sampler>;
@group(#{MATERIAL_BIND_GROUP}) @binding(55) var bindless_textures_2d: binding_array<texture_2d<f32>>;
@group(#{MATERIAL_BIND_GROUP}) @binding(56) var bindless_textures_2d_array: binding_array<texture_2d_array<f32>>;
@group(#{MATERIAL_BIND_GROUP}) @binding(57) var bindless_textures_3d: binding_array<texture_3d<f32>>;
#endif
"#,
        ),
        (
            "bevy_render::maths",
            r#"
#define_import_path bevy_render::maths
fn orthonormalize(z_basis: vec3<f32>) -> mat3x3<f32> {
    return mat3x3<f32>(
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, 1.0, 0.0),
        z_basis,
    );
}
"#,
        ),
        (
            "bevy_pbr::view_transformations",
            r#"
#define_import_path bevy_pbr::view_transformations
fn depth_ndc_to_view_z(ndc_depth: f32) -> f32 { return -1.0; }
fn position_world_to_clip(p: vec3<f32>) -> vec4<f32> { return vec4<f32>(p, 1.0); }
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

#[test]
fn double_sided_hair_and_cloth_disable_backface_culling() {
    let mut cloth = StandardMaterial {
        double_sided: true,
        ..default()
    };
    assert!(cloth.cull_mode.is_some());
    viewer::materials::sync_double_sided_cull_mode(&mut cloth);
    assert_eq!(cloth.cull_mode, None);

    let mut hair = StandardMaterial::default();
    hair.double_sided = true;
    viewer::materials::sync_double_sided_cull_mode(&mut hair);
    assert_eq!(hair.cull_mode, None);

    let mut single_sided = StandardMaterial::default();
    viewer::materials::sync_double_sided_cull_mode(&mut single_sided);
    assert!(single_sided.cull_mode.is_some());

    assert_eq!(
        viewer::materials::material_emissive_color(),
        LinearRgba::WHITE
    );
}

#[test]
fn modified_character_wgsl_shaders_compile_and_validate() {
    let mut cache = ShaderCache::new(
        (),
        WgpuFeatures::TEXTURE_BINDING_ARRAY
            | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
        DownlevelFlags::empty(),
        load_stub,
    );
    register_bevy_pbr_stubs(&mut cache);

    let lighting_src = include_str!("../../viewer/src/swtor_lighting.wgsl");
    cache.set_shader(
        test_asset_id(100),
        Shader::from_wgsl(lighting_src, "viewer/swtor_lighting.wgsl"),
    );
    // The character shaders import their lighting from its own module.
    let char_lighting_src = include_str!("../../viewer/src/swtor_char_lighting.wgsl");
    cache.set_shader(
        test_asset_id(99),
        Shader::from_wgsl(char_lighting_src, "viewer/swtor_char_lighting.wgsl"),
    );

    cache.set_shader(
        test_asset_id(98),
        Shader::from_wgsl(
            include_str!("../../viewer/src/swtor_tex.wgsl"),
            "viewer/swtor_tex.wgsl",
        ),
    );
    // Plants and painted terrain each have their light in a module of its own.
    cache.set_shader(
        test_asset_id(97),
        Shader::from_wgsl(
            include_str!("../../viewer/src/swtor_foliage_lighting.wgsl"),
            "viewer/swtor_foliage_lighting.wgsl",
        ),
    );
    cache.set_shader(
        test_asset_id(96),
        Shader::from_wgsl(
            include_str!("../../viewer/src/swtor_terrain_lighting.wgsl"),
            "viewer/swtor_terrain_lighting.wgsl",
        ),
    );

    // The materials that share a bind group where the graphics card can
    // (`viewer::bindless`): their shaders must build both ways.
    let shared = [
        "viewer/uber.wgsl",
        "viewer/skin.wgsl",
        "viewer/hair.wgsl",
        "viewer/eye.wgsl",
        "viewer/garment.wgsl",
        "viewer/garment_scrolling.wgsl",
        "viewer/creature.wgsl",
        "viewer/uber_hueable.wgsl",
        "viewer/vegetation.wgsl",
        "viewer/terrain_splat.wgsl",
        "viewer/glass.wgsl",
        "viewer/ice.wgsl",
        "viewer/waterfall.wgsl",
        "viewer/water.wgsl",
        "viewer/flat.wgsl",
        "viewer/hologram.wgsl",
        "viewer/force_ghost.wgsl",
        "viewer/opacity_fade.wgsl",
    ];

    let prepass_capable = [
        "viewer/uber.wgsl",
        "viewer/skin.wgsl",
        "viewer/hair.wgsl",
        "viewer/eye.wgsl",
        "viewer/garment.wgsl",
        "viewer/atlas_char.wgsl",
        "viewer/garment_scrolling.wgsl",
        "viewer/uber_hueable.wgsl",
        "viewer/vegetation.wgsl",
        "viewer/glass.wgsl",
        "viewer/ice.wgsl",
        "viewer/terrain_splat.wgsl",
        "viewer/skydome.wgsl",
    ];

    let shaders: &[(&str, &str, u128)] = &[
        (
            "viewer/uber.wgsl",
            include_str!("../../viewer/src/uber.wgsl"),
            1001,
        ),
        (
            "viewer/skin.wgsl",
            include_str!("../../viewer/src/skin.wgsl"),
            101,
        ),
        (
            "viewer/hair.wgsl",
            include_str!("../../viewer/src/hair.wgsl"),
            102,
        ),
        (
            "viewer/eye.wgsl",
            include_str!("../../viewer/src/eye.wgsl"),
            103,
        ),
        (
            "viewer/garment.wgsl",
            include_str!("../../viewer/src/garment.wgsl"),
            104,
        ),
        (
            "viewer/atlas_char.wgsl",
            include_str!("../../viewer/src/atlas_char.wgsl"),
            105,
        ),
        (
            "viewer/garment_scrolling.wgsl",
            include_str!("../../viewer/src/garment_scrolling.wgsl"),
            106,
        ),
        (
            "viewer/creature.wgsl",
            include_str!("../../viewer/src/creature.wgsl"),
            107,
        ),
        (
            "viewer/uber_hueable.wgsl",
            include_str!("../../viewer/src/uber_hueable.wgsl"),
            108,
        ),
        (
            "viewer/vegetation.wgsl",
            include_str!("../../viewer/src/vegetation.wgsl"),
            1002,
        ),
        (
            "viewer/glass.wgsl",
            include_str!("../../viewer/src/glass.wgsl"),
            1003,
        ),
        (
            "viewer/ice.wgsl",
            include_str!("../../viewer/src/ice.wgsl"),
            1004,
        ),
        (
            "viewer/terrain_hms.wgsl",
            include_str!("../../viewer/src/terrain_hms.wgsl"),
            1005,
        ),
        (
            "viewer/terrain_splat.wgsl",
            include_str!("../../viewer/src/terrain_splat.wgsl"),
            1006,
        ),
        (
            "viewer/water.wgsl",
            include_str!("../../viewer/src/water.wgsl"),
            1007,
        ),
        (
            "viewer/skydome.wgsl",
            include_str!("../../viewer/src/skydome.wgsl"),
            1008,
        ),
        (
            "viewer/hologram.wgsl",
            include_str!("../../viewer/src/hologram.wgsl"),
            109,
        ),
        (
            "viewer_fx/saber_blade.wgsl",
            include_str!("../../viewer_fx/src/saber_blade.wgsl"),
            1010,
        ),
        (
            "viewer/force_ghost.wgsl",
            include_str!("../../viewer/src/force_ghost.wgsl"),
            110,
        ),
        (
            "viewer/opacity_fade.wgsl",
            include_str!("../../viewer/src/opacity_fade.wgsl"),
            1010,
        ),
        (
            "viewer/waterfall.wgsl",
            include_str!("../../viewer/src/waterfall.wgsl"),
            1011,
        ),
        (
            "viewer/flat.wgsl",
            include_str!("../../viewer/src/flat.wgsl"),
            1012,
        ),
    ];

    let def_sets: &[&[ShaderDefVal]] = &[
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("VERTEX_UVS".into(), true),
            ShaderDefVal::Bool("VERTEX_UVS_A".into(), true),
            ShaderDefVal::Bool("VERTEX_UVS_B".into(), true),
            ShaderDefVal::Bool("VERTEX_TANGENTS".into(), true),
        ],
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("VERTEX_UVS".into(), true),
        ],
    ];

    for &(name, src, id_num) in shaders {
        let id = test_asset_id(id_num);
        cache.set_shader(id, Shader::from_wgsl(src, name));
        for (variant_idx, defs) in def_sets.iter().enumerate() {
            for use_palette in [false, true] {
                for minspec in [false, true] {
                    let mut vdefs = defs.to_vec();
                    if use_palette {
                        vdefs.push(ShaderDefVal::Bool("USE_PALETTE".into(), true));
                    }
                    if minspec {
                        vdefs.push(ShaderDefVal::Bool("MINSPEC".into(), true));
                    }
                    if let Err(err) = cache.get(0, id, &vdefs) {
                        panic!(
                            "WGSL validation failed for {name} (variant {variant_idx}, palette {use_palette}, minspec {minspec}): {err:?}"
                        );
                    }
                    if shared.contains(&name) {
                        let mut bdefs = vdefs.clone();
                        bdefs.push(ShaderDefVal::Bool("BINDLESS".into(), true));
                        // A graphics card that can share also has the buffer
                        // with the lamps.
                        bdefs.push(ShaderDefVal::Bool("SURFACE_LAMPS_ARE_USABLE".into(), true));
                        if let Err(err) = cache.get(0, id, &bdefs) {
                            panic!(
                                "WGSL validation failed for {name} (shared, variant {variant_idx}, palette {use_palette}, minspec {minspec}): {err:?}"
                            );
                        }
                    }
                }
            }
        }
        // With the ambient occlusion picture bound.
        for bindless in [false, true] {
            if bindless && !shared.contains(&name) {
                continue;
            }
            let mut odefs = def_sets[0].to_vec();
            odefs.push(ShaderDefVal::Bool(
                "SCREEN_SPACE_AMBIENT_OCCLUSION".into(),
                true,
            ));
            if bindless {
                odefs.push(ShaderDefVal::Bool("BINDLESS".into(), true));
            }
            if let Err(err) = cache.get(0, id, &odefs) {
                panic!(
                    "WGSL validation failed for {name} (ambient occlusion, shared {bindless}): {err:?}"
                );
            }
        }
        if prepass_capable.contains(&name) {
            let mut pdefs = def_sets[0].to_vec();
            pdefs.push(ShaderDefVal::Bool("PREPASS_PIPELINE".into(), true));
            pdefs.push(ShaderDefVal::Bool("PREPASS_FRAGMENT".into(), true));
            pdefs.push(ShaderDefVal::Bool("NORMAL_PREPASS".into(), true));
            if let Err(err) = cache.get(0, id, &pdefs) {
                panic!("WGSL prepass validation failed for {name}: {err:?}");
            }
        }
    }

    // The world shaders with an environment map, held alone and in an array,
    // and each kind of surface the `Uber` shader draws.
    for (name, id_num, kinds) in [
        (
            "viewer/uber.wgsl",
            1001,
            &["", "UBER_ENV_BLEND", "UBER_SCROLLING", "UBER_ROCK"][..],
        ),
        ("viewer/creature.wgsl", 107, &[""][..]),
        ("viewer/uber_hueable.wgsl", 108, &[""][..]),
        ("viewer/glass.wgsl", 1003, &[""][..]),
        ("viewer/ice.wgsl", 1004, &[""][..]),
        ("viewer/waterfall.wgsl", 1011, &[""][..]),
        ("viewer/water.wgsl", 1007, &[""][..]),
        (
            "viewer/flat.wgsl",
            1012,
            &[
                "FLAT_FOGGED",
                "FLAT_EMISSIVE",
                "FLAT_PLAIN",
                "FLAT_UNSHADED",
                "FLAT_PARALLAX",
                "FLAT_TRANSITION",
                "FLAT_CLOUD",
            ][..],
        ),
    ] {
        for kind in kinds {
            for flags in 0..16u32 {
                let mut defs = def_sets[0].to_vec();
                for (define, on) in [
                    (*kind, !kind.is_empty()),
                    ("BINDLESS", flags & 1 != 0),
                    ("ENVIRONMENT_MAP", flags & 2 != 0),
                    ("SWTOR_WORLD_ENVMAP", flags & 2 != 0),
                    ("MULTIPLE_LIGHT_PROBES_IN_ARRAY", flags & 6 == 6),
                    ("MINSPEC", flags & 4 != 0),
                    ("DEPTH_PREPASS", flags & 8 != 0),
                ] {
                    if on {
                        defs.push(ShaderDefVal::Bool(define.into(), true));
                    }
                }
                if let Err(err) = cache.get(0, test_asset_id(id_num), &defs) {
                    panic!("WGSL validation failed for {name} ({kind}, {flags:04b}): {err:?}");
                }
            }
        }
    }

    // Each small shader without lamps under each blend it can have.
    for kind in [
        "FLAT_FOGGED",
        "FLAT_EMISSIVE",
        "FLAT_PLAIN",
        "FLAT_UNSHADED",
        "FLAT_PARALLAX",
        "FLAT_TRANSITION",
        "FLAT_CLOUD",
    ] {
        for blend in ["FLAT_ADDITIVE", "FLAT_SEE_THROUGH"] {
            for bindless in [false, true] {
                let mut defs = def_sets[0].to_vec();
                defs.push(ShaderDefVal::Bool(kind.into(), true));
                defs.push(ShaderDefVal::Bool(blend.into(), true));
                if bindless {
                    defs.push(ShaderDefVal::Bool("BINDLESS".into(), true));
                }
                if let Err(err) = cache.get(0, test_asset_id(1012), &defs) {
                    panic!("WGSL validation failed for {kind}, {blend}, {bindless}: {err:?}");
                }
            }
        }
    }

    // The sky under each blend it can have.
    for blend in ["", "BLEND_PREMULTIPLIED_ALPHA", "BLEND_MULTIPLY"] {
        for bindless in [false, true] {
            let mut defs = def_sets[0].to_vec();
            if !blend.is_empty() {
                defs.push(ShaderDefVal::Bool("PREMULTIPLY_ALPHA".into(), true));
                defs.push(ShaderDefVal::Bool(blend.into(), true));
            }
            if bindless {
                defs.push(ShaderDefVal::Bool("BINDLESS".into(), true));
            }
            if let Err(err) = cache.get(0, test_asset_id(1008), &defs) {
                panic!("WGSL validation failed for the sky, {blend}, {bindless}: {err:?}");
            }
        }
    }

    // Validate Z-prepass (`ZPrepass_AtlasBody`, `ZPrepass_AtlasHead`) and
    // shadow-map (`ShadowMap_AtlasBody`) variants of `atlas_char_prepass.wgsl`.
    let prepass_id = test_asset_id(111);
    cache.set_shader(
        prepass_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/atlas_char_prepass.wgsl"),
            "viewer/atlas_char_prepass.wgsl",
        ),
    );
    let prepass_defs: &[&[ShaderDefVal]] = &[
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("VERTEX_UVS_A".into(), true),
            ShaderDefVal::Bool("PREPASS_FRAGMENT".into(), true),
            ShaderDefVal::Bool("NORMAL_PREPASS".into(), true),
        ],
        &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("VERTEX_UVS_A".into(), true),
        ],
    ];
    for (variant_idx, defs) in prepass_defs.iter().enumerate() {
        if let Err(err) = cache.get(0, prepass_id, defs) {
            panic!("WGSL prepass validation failed (variant {variant_idx}): {err:?}");
        }
    }

    // The foliage vertex shader, for the main pass, for the shadow maps and the
    // depth prepass, and for a prepass that also writes motion vectors. Each is
    // built with and without sway, and with bind groups shared and not.
    let vertex_id = test_asset_id(114);
    cache.set_shader(
        vertex_id,
        Shader::from_wgsl(
            include_str!("../../viewer/src/vegetation_vertex.wgsl"),
            "viewer/vegetation_vertex.wgsl",
        ),
    );
    for flags in 0..16u32 {
        let (bindless, sway) = (flags & 1 != 0, flags & 2 != 0);
        let (prepass, motion) = (flags & 4 != 0, flags & 8 != 0);
        if motion && !prepass {
            continue;
        }
        let mut defs = vec![ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2)];
        for (name, on) in [
            ("VERTEX_POSITIONS", true),
            ("VERTEX_NORMALS", !prepass),
            ("VERTEX_UVS_A", true),
            ("VERTEX_OUTPUT_INSTANCE_INDEX", true),
            ("VEGETATION_SWAY", sway),
            ("PREPASS_PIPELINE", prepass),
            ("DEPTH_PREPASS", prepass),
            ("MOTION_VECTOR_PREPASS", motion),
            ("BINDLESS", bindless),
        ] {
            if on {
                defs.push(ShaderDefVal::Bool(name.into(), true));
            }
        }
        if let Err(err) = cache.get(0, vertex_id, &defs) {
            panic!(
                "WGSL validation failed for the foliage vertex shader (shared {bindless}, sway {sway}, prepass {prepass}, motion {motion}): {err:?}"
            );
        }
    }

    // The foliage shader once the depth prepass has drawn the leaves, with and
    // without the red vertex byte its vertex shader hands over.
    for flags in 0..4u32 {
        let (bindless, sway) = (flags & 1 != 0, flags & 2 != 0);
        let mut defs = def_sets[0].to_vec();
        for (name, on) in [
            ("DEPTH_PREPASS", true),
            ("MAY_DISCARD", true),
            ("VEGETATION_DEPTH_DRAWN", true),
            ("VEGETATION_SWAY", sway),
            ("BINDLESS", bindless),
        ] {
            if on {
                defs.push(ShaderDefVal::Bool(name.into(), true));
            }
        }
        if let Err(err) = cache.get(0, test_asset_id(1002), &defs) {
            panic!(
                "WGSL validation failed for drawn foliage (shared {bindless}, sway {sway}): {err:?}"
            );
        }
    }

    // Validate fullscreen post-composite shaders (`hologram_post.wgsl`, `force_ghost_post.wgsl`).
    for &(name, src, id_num) in &[
        (
            "viewer/hologram_post.wgsl",
            include_str!("../../viewer/src/hologram_post.wgsl"),
            112,
        ),
        (
            "viewer/force_ghost_post.wgsl",
            include_str!("../../viewer/src/force_ghost_post.wgsl"),
            113,
        ),
        (
            "viewer/swtor_ssao.wgsl",
            include_str!("../../viewer/src/swtor_ssao.wgsl"),
            9115,
        ),
        (
            "viewer/swtor_dof.wgsl",
            include_str!("../../viewer/src/swtor_dof.wgsl"),
            9214,
        ),
        (
            "viewer/swtor_bloom.wgsl",
            include_str!("../../viewer/src/swtor_bloom.wgsl"),
            9215,
        ),
    ] {
        let id = test_asset_id(id_num);
        cache.set_shader(id, Shader::from_wgsl(src, name));
        if let Err(err) = cache.get(0, id, &[]) {
            panic!("WGSL post-composite validation failed for {name}: {err:?}");
        }
    }

    // Validate direct directional-shadow entrypoints from both lighting modules.
    let shadow_probe_src = r#"
#import bevy_pbr::forward_io::{VertexOutput, FragmentOutput}
#import viewer::swtor_lighting::swtor_fetch_directional_shadow_tiered
#import viewer::swtor_char_lighting::swtor_fetch_directional_shadow_ex

@group(2) @binding(0) var room: texture_2d<f32>;

@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;
    let env_s = swtor_fetch_directional_shadow_tiered(0u, in.world_position, in.world_normal, -10.0, in.position.xy, 5u);
    let char_s = swtor_fetch_directional_shadow_ex(0u, in.world_position, in.world_normal, -10.0, in.position.xy, room, false, 0u);
    out.color = vec4<f32>(env_s, char_s, 0.0, 1.0);
    return out;
}
"#;
    let probe_id = test_asset_id(1009);
    cache.set_shader(
        probe_id,
        Shader::from_wgsl(shadow_probe_src, "viewer/shadow_probe.wgsl"),
    );
    if let Err(err) = cache.get(0, probe_id, &[]) {
        panic!("WGSL shadow probe validation failed: {err:?}");
    }
}

#[test]
fn shadow_wgsl_shaders_remove_far_cascade_loop_and_use_pcf7_filtering() {
    let char_lighting_src = include_str!("../../viewer/src/swtor_char_lighting.wgsl");
    assert!(
        !char_lighting_src.contains("swtor_find_far_cascade_light"),
        "swtor_char_lighting.wgsl must not contain the unused swtor_find_far_cascade_light search loop"
    );
    assert!(
        !char_lighting_src.contains("has_far") && !char_lighting_src.contains("far_id"),
        "swtor_fetch_directional_shadow_ex must not branch on unused far-cascade light variables"
    );
    assert!(
        char_lighting_src.contains("fn swtor_sample_cascade_pcf7("),
        "swtor_char_lighting.wgsl must keep 7-tap dithered PCF for primary cascades"
    );

    let lighting_src = include_str!("../../viewer/src/swtor_lighting.wgsl");
    assert!(
        lighting_src.contains("fn swtor_shadow_dither_xy("),
        "swtor_lighting.wgsl must define swtor_shadow_dither_xy"
    );
    assert!(
        lighting_src.contains("fn swtor_sample_cascade_pcf7("),
        "swtor_lighting.wgsl must define swtor_sample_cascade_pcf7"
    );

    let pcf7_body = lighting_src
        .split("fn swtor_sample_cascade_pcf7(")
        .nth(1)
        .and_then(|rest| rest.split("\nfn ").next())
        .expect("swtor_sample_cascade_pcf7 body in swtor_lighting.wgsl");
    assert!(
        pcf7_body.contains("swtor_shadow_dither_xy("),
        "swtor_sample_cascade_pcf7 in swtor_lighting.wgsl must apply swtor_shadow_dither_xy"
    );

    let fetch_body = lighting_src
        .split("fn swtor_sample_cascade_by_tier(")
        .nth(1)
        .and_then(|rest| rest.split("\nfn ").next())
        .expect("swtor_sample_cascade_by_tier body in swtor_lighting.wgsl");
    assert!(
        fetch_body.contains("swtor_sample_cascade_pcf7("),
        "swtor_sample_cascade_by_tier in swtor_lighting.wgsl must route through swtor_sample_cascade_pcf7"
    );
}

/// Smooth shadow edges use the same taps for every pixel, in the shaders of
/// the world and of characters.
#[test]
fn smooth_shadow_edges_have_no_grain() {
    for (name, shader) in [
        (
            "world",
            include_str!("../../viewer/src/swtor_lighting.wgsl"),
        ),
        (
            "characters",
            include_str!("../../viewer/src/swtor_char_lighting.wgsl"),
        ),
    ] {
        let body = |function: &str| {
            shader
                .split(function)
                .nth(1)
                .and_then(|rest| rest.split("\n}\n").next())
                .unwrap_or_else(|| panic!("{name}: {function}"))
        };
        let smooth = body("fn swtor_sample_cascade_smooth(");
        assert!(
            smooth.contains("sample_shadow_map_castano_thirteen("),
            "{name}"
        );
        assert!(!smooth.contains("dither"), "{name}");
        assert!(!smooth.contains("frag_coord"), "{name}");
        assert!(
            body("fn swtor_sample_cascade_by_tier(").contains("swtor_sample_cascade_smooth("),
            "{name}"
        );
    }
}

/// The main pass lights a leaf only where its depth equals the depth of the
/// prepass, so both passes must promise the same position.
#[test]
fn foliage_has_the_same_position_in_both_passes() {
    let vertex = include_str!("../../viewer/src/vegetation_vertex.wgsl");
    assert_eq!(
        vertex
            .matches("@builtin(position) @invariant position: vec4<f32>")
            .count(),
        2,
        "the prepass output and the main pass output"
    );
    assert_eq!(vertex.matches("-> FoliageOutput {").count(), 1);
    assert_eq!(vertex.matches("position_world_to_clip(out.").count(), 1);
}

/// The game has no contact shadows. Grass and leaves are in the prepass depth,
/// so a shadow read from that depth would draw dark strips on the ground at
/// the foot of every tuft.
#[test]
fn no_shader_draws_contact_shadows() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../viewer/src");
    let mut read = 0;
    for entry in std::fs::read_dir(folder).expect("the shader folder") {
        let path = entry.expect("a folder entry").path();
        if path.extension().is_none_or(|kind| kind != "wgsl") {
            continue;
        }
        let shader = std::fs::read_to_string(&path).expect("a readable shader");
        assert!(!shader.contains("contact_shadow"), "{}", path.display());
        read += 1;
    }
    assert!(read > 20, "only {read} shaders were found");
}

/// Every world shader the game dims with its scrolling light mask hands the
/// mask to the lighting it shares, and the mask scales the whole shadow term.
#[test]
fn world_shaders_take_the_scrolling_light_mask() {
    for (name, src) in [
        ("uber", include_str!("../../viewer/src/uber.wgsl")),
        ("ice", include_str!("../../viewer/src/ice.wgsl")),
        (
            "terrain_splat",
            include_str!("../../viewer/src/terrain_splat.wgsl"),
        ),
        (
            "terrain_hms",
            include_str!("../../viewer/src/terrain_hms.wgsl"),
        ),
        (
            "vegetation",
            include_str!("../../viewer/src/vegetation.wgsl"),
        ),
    ] {
        assert!(src.contains("swtor_set_sun_mask("), "{name}");
        assert!(src.contains("swtor_world_sun_mask("), "{name}");
    }
    let glass = include_str!("../../viewer/src/glass.wgsl");
    assert!(glass.contains("shadow_vis * sun_mask * term"));
    // Water takes the lower of the clouds and the light's height.
    assert!(include_str!("../../viewer/src/water.wgsl").contains("min(sun_mask * 0.4 + 0.6, L.y)"));
    // The water in a waterfall is lit without shadows, so it has no mask.
    assert!(!include_str!("../../viewer/src/waterfall.wgsl").contains("sun_mask"));
    // The sky's bloom is a mask in the alpha. It never brightens the colour.
    let skydome = include_str!("../../viewer/src/skydome.wgsl");
    assert!(skydome.contains("var linear_col = base_color.rgb + emissive_rgb;"));
    assert!(skydome.contains("select(bloom_mask, base_color.a, blended)"));
    // Bevy's adding and multiplying blends take a premultiplied colour, and
    // the fog's colour is not added to them.
    assert!(skydome.contains("out.color = premultiply_alpha(material_flags, out.color);"));
    assert!(skydome.contains("mix(swtor_linear_to_srgb(linear_col), fog_colour,"));

    let lighting = include_str!("../../viewer/src/swtor_lighting.wgsl");
    assert_eq!(
        lighting
            .matches("shadow = shadow * swtor_sun_mask;")
            .count(),
        1,
        "the surfaces' lighting takes the mask"
    );
    for (name, src) in [
        (
            "foliage",
            include_str!("../../viewer/src/swtor_foliage_lighting.wgsl"),
        ),
        (
            "terrain",
            include_str!("../../viewer/src/swtor_terrain_lighting.wgsl"),
        ),
    ] {
        assert!(
            src.contains("= swtor_get_sun_mask();"),
            "the {name} lighting takes the mask"
        );
        assert!(
            !src.contains("swtor_occlusion"),
            "the {name} lighting takes no ambient occlusion"
        );
    }
}

#[test]
fn character_envmap_reflections_stay_in_gamma_range_and_opt_in() {
    // The envmap helpers live in the characters' own lighting module.
    let lighting_src = include_str!("../../viewer/src/swtor_char_lighting.wgsl");
    assert!(
        !lighting_src.contains("intensity_for_view"),
        "swtor_sample_envmap_reflection must not multiply [0,1] cubemap samples by Bevy physical intensity_for_view"
    );
    assert!(
        lighting_src.contains("1.0001 - contrast"),
        "swtor_sample_envmap_reflection must evaluate the reflection contrast curve"
    );
    assert!(
        lighting_src.contains("max(clamp(shadow, 0.0, 1.0), 0.5)"),
        "swtor_blend_envmap must clamp shadow floor to 0.5"
    );

    let skin_src = include_str!("../../viewer/src/skin.wgsl");
    assert!(
        !skin_src.contains("swtor_sample_envmap_reflection"),
        "SkinB has no #envmap permutation"
    );
    assert!(
        skin_src.contains("0.2 + gloss_sum * 0.2"),
        "SkinB rim weight must be 0.2 + 0.2 * gloss_sum"
    );

    let hair_src = include_str!("../../viewer/src/hair.wgsl");
    assert!(
        hair_src.contains("0.2 + gloss_sum * 0.2") && hair_src.contains("1.2903226"),
        "HairC rim must use 0.2 + 0.2 * gloss_sum and (1 - ndotv - 0.1) / 0.775"
    );
    assert!(
        !hair_src.contains("hair_ext.rim_strength"),
        "HairC firstPass rim must not multiply by RimStrength"
    );

    let eye_src = include_str!("../../viewer/src/eye.wgsl");
    assert!(
        !eye_src.contains("swtor_blend_envmap"),
        "Eye#firstPass#envmap adds env_sample.rgb directly"
    );

    let garment_src = include_str!("../../viewer/src/garment.wgsl");
    assert!(
        garment_src.contains("0.2 + gloss_sum * 0.2") && garment_src.contains("- 0.25) * 1.6"),
        "Garment rim must use 0.2 + 0.2 * gloss_sum and (1 - ndotv - 0.25) * 1.6"
    );

    assert_eq!(
        viewer::eye::EyeMesh::default().reflection_params,
        bevy::prelude::Vec4::ZERO
    );
    assert_eq!(
        viewer::garment::GarmentMesh::default().reflection_params,
        bevy::prelude::Vec4::ZERO
    );
    assert_eq!(
        viewer::garment_scrolling::GarmentScrollingMesh::default().reflection_params,
        bevy::prelude::Vec4::ZERO
    );
    assert_eq!(
        viewer::atlas_char::AtlasCharMesh::default().reflection_params,
        bevy::prelude::Vec4::ZERO
    );
}

/// The lines of `src` that are compiled when `MINSPEC` is or is not defined.
/// Every other condition counts as true, in both of its branches.
fn lines_in_tier(src: &str, minspec: bool) -> String {
    // One entry for each open condition: whether it tests `MINSPEC`, and
    // whether its current branch is compiled.
    let mut open: Vec<(bool, bool)> = Vec::new();
    let mut out = String::new();
    for line in src.lines() {
        let word = line.trim();
        if word.starts_with("#ifdef") || word.starts_with("#ifndef") || word.starts_with("#if ") {
            let tests_tier = word.split_whitespace().nth(1) == Some("MINSPEC");
            let taken = !tests_tier || word.starts_with("#ifdef") == minspec;
            open.push((tests_tier, taken));
        } else if word.starts_with("#else") {
            if let Some((true, taken)) = open.last_mut() {
                *taken = !*taken;
            }
        } else if word.starts_with("#endif") {
            open.pop();
        } else if open.iter().all(|(_, taken)| *taken) {
            out.push_str(line);
            out.push('\n');
        }
    }
    assert!(open.is_empty(), "unbalanced conditions");
    out
}

#[test]
fn the_reduced_character_shaders_drop_only_what_the_game_drops() {
    // For each shader: the terms the reduced tier leaves out, and the terms
    // both tiers keep.
    let cases: &[(&str, &str, &[&str], &[&str])] = &[
        (
            "skin",
            include_str!("../../viewer/src/skin.wgsl"),
            &[
                "wrinkle_mult1)",
                "scatter_r",
                "wrap_ramp",
                "(geom_s - 0.27)",
            ],
            &["rim_factor", "sky_power", "age_xy"],
        ),
        (
            "hair",
            include_str!("../../viewer/src/hair.wgsl"),
            &["hair_tint_env", "dir_soft"],
            &["rim_factor", "sky_power", "dir_lut"],
        ),
        (
            "eye",
            include_str!("../../viewer/src/eye.wgsl"),
            &["R_cornea", "iris_mask * 2.5"],
            &["R_iris"],
        ),
        (
            "creature",
            include_str!("../../viewer/src/creature.wgsl"),
            &["dot(-V, L)", "rim_hair", "wrap_skin", "dir_soft"],
            &["rim_body_f", "sky_power", "flush_velvet"],
        ),
        (
            "atlas_char",
            include_str!("../../viewer/src/atlas_char.wgsl"),
            &["pos_mask", "sc_gb", "wrap_col", "r_cornea", "dir_soft"],
            &["rim_factor", "sky_power", "sheen_mod"],
        ),
        (
            "swtor_char_lighting",
            include_str!("../../viewer/src/swtor_char_lighting.wgsl"),
            &[
                "cloud_rgba",
                "screen_space_ambient_occlusion_texture",
                "spec_lum",
            ],
            &["1.055 * pow(clamped"],
        ),
    ];
    for (name, src, dropped, kept) in cases {
        let full = lines_in_tier(src, false);
        let reduced = lines_in_tier(src, true);
        for term in *dropped {
            assert!(full.contains(term), "{name}: the full tier needs {term}");
            assert!(
                !reduced.contains(term),
                "{name}: the reduced tier has {term}"
            );
        }
        for term in *kept {
            assert!(full.contains(term), "{name}: the full tier needs {term}");
            assert!(
                reduced.contains(term),
                "{name}: the reduced tier needs {term}"
            );
        }
    }
    for (name, src) in [
        ("skin", include_str!("../../viewer/src/skin.rs")),
        ("hair", include_str!("../../viewer/src/hair.rs")),
        ("eye", include_str!("../../viewer/src/eye.rs")),
        ("creature", include_str!("../../viewer/src/creature.rs")),
        ("garment", include_str!("../../viewer/src/garment.rs")),
        (
            "garment_scrolling",
            include_str!("../../viewer/src/garment_scrolling.rs"),
        ),
        ("atlas_char", include_str!("../../viewer/src/atlas_char.rs")),
    ] {
        assert!(
            src.contains("key.bind_group_data.minspec"),
            "{name} must select the reduced shader tier"
        );
    }
}

/// The world surfaces read the ambient occlusion picture, and their light
/// function uses it.
#[test]
fn world_surfaces_take_the_ambient_occlusion() {
    let uber = include_str!("../../viewer/src/uber.wgsl");
    assert!(uber.contains("let ssao = swtor_sample_ssao(pbr_input.frag_coord.xy);"));
    assert!(uber.contains("swtor_set_occlusion(swtor_uber_ao(ssao));"));
    let light = include_str!("../../viewer/src/swtor_lighting.wgsl");
    let body = light
        .split("fn swtor_uber_directional(")
        .nth(1)
        .and_then(|rest| rest.split("\nfn ").next())
        .expect("the light function of the world surfaces");
    for term in [
        "shadow_term * ao",
        "0.3333, 0.0, 1.0) * ao",
        "ao * ao * rim_fresnel",
        "(0.25 + 0.75 * ao)",
    ] {
        assert!(body.contains(term), "the world light needs {term}");
    }
}

/// One function's text in a shader.
fn shader_function<'a>(src: &'a str, name: &str) -> &'a str {
    src.split(&format!("fn {name}("))
        .nth(1)
        .and_then(|rest| rest.split("\nfn ").next())
        .unwrap_or_else(|| panic!("the shader needs {name}"))
}

/// The lamps take the occlusion that the surface has already read. Glass, ice
/// and terrain read none and pass 1, which leaves a lamp's light as it is.
#[test]
fn lamps_take_the_ambient_occlusion_the_surface_read() {
    for (name, src, argument) in [
        ("uber", include_str!("../../viewer/src/uber.wgsl"), "ssao,"),
        (
            "uber_hueable",
            include_str!("../../viewer/src/uber_hueable.wgsl"),
            "ssao,",
        ),
        (
            "creature",
            include_str!("../../viewer/src/creature.wgsl"),
            "lamp_ao,",
        ),
        ("glass", include_str!("../../viewer/src/glass.wgsl"), "1.0,"),
        ("ice", include_str!("../../viewer/src/ice.wgsl"), "1.0,"),
        (
            "terrain_splat",
            include_str!("../../viewer/src/terrain_splat.wgsl"),
            "1.0,",
        ),
        (
            "terrain_hms",
            include_str!("../../viewer/src/terrain_hms.wgsl"),
            "1.0,",
        ),
    ] {
        assert!(
            [
                "SWTOR_SURFACE_GRANNY",
                "SWTOR_SURFACE_CHARACTER",
                "SWTOR_SURFACE_HEIGHTMAP"
            ]
            .iter()
            .any(|surface| src.contains(&format!("{surface}, {argument}"))),
            "{name} must give its lamps {argument}"
        );
        assert!(
            src.matches("swtor_sample_ssao(").count() <= 1,
            "{name} must read the occlusion once"
        );
    }
    let light = include_str!("../../viewer/src/swtor_char_lighting.wgsl");
    for function in [
        "swtor_skin_local_light",
        "swtor_eval_hair_local_light_one",
        "swtor_eval_garment_local_light_one",
    ] {
        assert!(
            shader_function(light, function).contains("swtor_character_lamp_ao()"),
            "{function} needs the occlusion"
        );
    }
    assert!(
        light.contains("(clamp(shadow - 0.15, 0.0, 1.0) * (1.0 - ao) + ao) * (1.0 + 0.05 * ao)")
    );
}

/// Every lamp reads one flat shadow map with the game's seven comparisons, and
/// every surface but plants joins it with its light the same way.
#[test]
fn lamp_shadows_come_from_one_flat_map() {
    let light = include_str!("../../viewer/src/swtor_char_lighting.wgsl");
    assert!(!light.contains("fetch_point_shadow"));
    let fetch = shader_function(light, "swtor_fetch_local_shadow");
    assert!(fetch.contains("swtor_fetch_lamp_shadow("));
    let map = shader_function(light, "swtor_fetch_lamp_shadow");
    assert_eq!(map.matches("spot_shadow::spot_shadow_compare(").count(), 2);
    assert!(map.contains("i < 4u") && map.contains("i < 3u") && map.contains("sum / 7.0"));
    assert!(map.contains("swtor_shadow_edge_fade(projected.uv)"));
    for function in [
        "swtor_uber_local_light",
        "swtor_skin_local_light",
        "swtor_eval_hair_local_light_one",
        "swtor_eval_garment_local_light_one",
        "swtor_eval_eye_local_light_one",
    ] {
        assert!(
            shader_function(light, function).contains("swtor_lamp_shadow_term("),
            "{function} must take the lamp's shadow"
        );
    }
}

/// The game's shaders for terrain, ice, plants and grass never read the
/// ambient occlusion picture, so these shaders must not read it either.
#[test]
fn terrain_ice_and_plants_take_no_ambient_occlusion() {
    for (name, src) in [
        (
            "terrain_hms",
            include_str!("../../viewer/src/terrain_hms.wgsl"),
        ),
        (
            "terrain_splat",
            include_str!("../../viewer/src/terrain_splat.wgsl"),
        ),
        ("ice", include_str!("../../viewer/src/ice.wgsl")),
        (
            "vegetation",
            include_str!("../../viewer/src/vegetation.wgsl"),
        ),
    ] {
        for term in ["swtor_set_occlusion", "swtor_sample_ssao"] {
            assert!(!src.contains(term), "{name} must not use {term}");
        }
    }
    let light = include_str!("../../viewer/src/swtor_lighting.wgsl");
    assert!(
        light.contains("var<private> swtor_occlusion: f32 = 1.0;"),
        "a surface that sets no occlusion must be lit without any"
    );
}

/// A lamp of another room is turned away before it lights a surface, in the
/// one function every surface takes its lamps from.
#[test]
fn every_lamp_loop_knows_the_room_of_its_surface() {
    for (name, src) in [
        ("uber", include_str!("../../viewer/src/uber.wgsl")),
        ("glass", include_str!("../../viewer/src/glass.wgsl")),
        ("water", include_str!("../../viewer/src/water.wgsl")),
        (
            "terrain_hms",
            include_str!("../../viewer/src/terrain_hms.wgsl"),
        ),
        (
            "terrain_splat",
            include_str!("../../viewer/src/terrain_splat.wgsl"),
        ),
        ("ice", include_str!("../../viewer/src/ice.wgsl")),
        (
            "vegetation",
            include_str!("../../viewer/src/vegetation.wgsl"),
        ),
    ] {
        let room = src.find("swtor_set_surface_room(ramp_texture)");
        let cell = src.find("= swtor_light_cell(");
        assert!(
            room.is_some() && cell.is_some() && room < cell,
            "{name} must set its room before it reads the lamps"
        );
    }
}

#[test]
fn gpu_recolour_limits_the_colour_and_not_the_lightness() {
    for (name, src, function) in [
        (
            "garment",
            include_str!("../../viewer/src/garment.wgsl"),
            "garment",
        ),
        (
            "garment_scrolling",
            include_str!("../../viewer/src/garment_scrolling.wgsl"),
            "gs",
        ),
        ("hair", include_str!("../../viewer/src/hair.wgsl"), "hair"),
        ("skin", include_str!("../../viewer/src/skin.wgsl"), "skin"),
    ] {
        let body = |which: &str| {
            src.split(&format!("fn {function}_{which}("))
                .nth(1)
                .and_then(|rest| rest.split("\n}").next())
                .unwrap_or_else(|| panic!("{name} has no {which}"))
        };
        assert!(
            !body("hue_pixel").contains("let l = clamp("),
            "{name} must leave the lightness unlimited, as the CPU path does"
        );
        assert!(
            body("recolour_diffuse").contains("return clamp(mix"),
            "{name} must limit the recoloured diffuse to 0..1"
        );
    }
}

/// The body of the WGSL function `name` in `src`.
fn wgsl_body<'a>(src: &'a str, name: &str) -> &'a str {
    src.split(&format!("\nfn {name}("))
        .nth(1)
        .and_then(|rest| rest.split("\n}").next())
        .unwrap_or_else(|| panic!("the shader has no {name}"))
}

/// The third channel of a compressed normal map comes from a square root, and
/// the root of a number below 0 would make the pixel black.
#[test]
fn a_steep_normal_from_a_compressed_map_is_still_a_number() {
    let bevy = include_str!("../../../third_party/bevy_pbr/src/render/pbr_functions.wgsl");
    let body = wgsl_body(bevy, "apply_normal_mapping");
    assert!(body.contains("Nt.z = sqrt(max(1.0 - dot(Nt.xy, Nt.xy), 0.0));"));
}

/// The game adds a world glow at its own strength, in sRGB and after the fog.
/// Adding it in linear space makes a fixture far too bright.
#[test]
fn a_world_glow_is_added_in_srgb_after_the_fog() {
    let light = include_str!("../../viewer/src/swtor_lighting.wgsl");
    let glow = wgsl_body(light, "swtor_add_glow");
    for term in [
        "swtor_linear_to_srgb(emissive_linear)",
        "swtor_srgb_to_linear(min(shown_srgb + glow * atten,",
    ] {
        assert!(glow.contains(term), "the world glow needs {term}");
    }
    let foliage = include_str!("../../viewer/src/swtor_foliage_lighting.wgsl");
    for (surface, body) in [
        ("uber", wgsl_body(light, "swtor_uber_lighting")),
        (
            "vegetation",
            wgsl_body(foliage, "swtor_vegetation_lighting"),
        ),
    ] {
        for term in [
            "clamp(1.4 - fog.fog_val.w, 0.0, 1.0)",
            "swtor_add_glow(final_srgb, in.material.emissive.rgb, emissive_atten)",
        ] {
            assert!(body.contains(term), "{surface} needs {term}");
        }
    }
    // The glow takes the place of the light before the contrast curve.
    let directional = wgsl_body(light, "swtor_uber_directional");
    let replaced = directional.find("lit = lit * (1.0 - swtor_glow_mask);");
    let curve = directional.find("lit = pow(max(lit");
    assert!(replaced.is_some() && curve.is_some() && replaced < curve);

    let glass = include_str!("../../viewer/src/glass.wgsl");
    assert!(glass.contains("swtor_add_glow(shown, pbr_input.material.emissive.rgb,"));
}

/// A solid world surface blooms by its highlight and its glow. A white wall has
/// neither, so it stays sharp, and a fixture of moderate brightness blooms.
#[test]
fn a_white_wall_does_not_bloom_and_a_fixture_does() {
    let light = include_str!("../../viewer/src/swtor_lighting.wgsl");
    let alpha = wgsl_body(light, "swtor_world_alpha");
    assert!(alpha.contains("if (material_flags >> 29u) >= 2u {\n        return opacity;"));
    assert!(alpha.contains("if swtor_is_preview() {\n        return 1.0;"));
    assert!(alpha.contains("return clamp(bloom, 0.0, 1.0);"));
    let highlight = wgsl_body(light, "swtor_bloom_alpha");
    assert!(highlight.contains("(spec_visible - swtor_bloom_numbers.z) * swtor_bloom_numbers.w"));
    assert!(
        wgsl_body(light, "swtor_emissive_bloom_strength").contains("return swtor_bloom_numbers.x;")
    );
    assert!(
        wgsl_body(light, "swtor_uber_lighting")
            .contains("swtor_highlight_bloom + swtor_emissive_bloom_strength() * swtor_glow_mask")
    );
    // The bloom pass takes the whole of a masked colour, in display values.
    let bloom = include_str!("../../viewer/src/swtor_bloom.wgsl");
    let extract = wgsl_body(bloom, "fs_extract");
    assert!(extract.contains("return vec4<f32>(hdr_excess * hdr_share + masked, 1.0);"));
    assert!(!extract.contains("smoothstep"));

    // The same sums on the CPU, with the client's default bloom numbers.
    let [emissive_scale, _, cutoff, intensity] = viewer::uber::SwtorLightingUniform::default()
        .bloom_params
        .to_array();
    let highlight = |light: f32, gloss: f32, spec_term: f32| {
        (light * gloss * (spec_term - cutoff) * intensity).max(0.0)
    };
    let extracted = |shown: f32, highlight: f32, glow_mask: f32| {
        let mask = (highlight + emissive_scale * glow_mask).clamp(0.0, 1.0);
        shown.min(1.0) * mask
    };
    // The wall is as white as a wall can be, and its highlight is faint.
    assert_eq!(extracted(1.0, highlight(1.0, 0.1, 0.5), 0.0), 0.0);
    // A lamp fixture whose glow is 0.7 in sRGB, over a diffuse colour of 0.8.
    let shown = 0.7;
    assert!(
        shown < cutoff,
        "a test of its brightness would leave it out"
    );
    assert!(extracted(shown, 0.0, 0.7 / 0.8) > 0.6);
    // A strong highlight on polished metal blooms as well.
    assert!(extracted(0.9, highlight(1.0, 0.9, 1.0), 0.0) > 0.0);
}

/// Every solid world surface reads the room's bloom numbers before it is lit.
/// Grass never blooms.
#[test]
fn world_shaders_write_the_bloom_mask() {
    for (name, src) in [
        ("uber", include_str!("../../viewer/src/uber.wgsl")),
        ("ice", include_str!("../../viewer/src/ice.wgsl")),
        (
            "terrain_splat",
            include_str!("../../viewer/src/terrain_splat.wgsl"),
        ),
        (
            "terrain_hms",
            include_str!("../../viewer/src/terrain_hms.wgsl"),
        ),
        (
            "vegetation",
            include_str!("../../viewer/src/vegetation.wgsl"),
        ),
    ] {
        let numbers = src.find("swtor_set_bloom_numbers(room_lighting);");
        let lit = src
            .find("out.color = apply_swtor_")
            .or_else(|| src.find("out.color = swtor_vegetation_lighting("));
        assert!(
            numbers.is_some() && lit.is_some() && numbers < lit,
            "{name} must read the bloom numbers before it is lit"
        );
    }
    assert!(
        include_str!("../../viewer/src/grass.wgsl")
            .contains("vec4<f32>(swtor_srgb_to_linear(shown), 0.0)")
    );
}

/// Every see-through shader of the world decides what its blending does to the
/// bloom mask. `viewer::upgrades` tests what each of the two choices does.
#[test]
fn see_through_shaders_choose_what_they_leave_in_the_bloom_mask() {
    for (name, src) in [
        ("water", include_str!("../../viewer/src/water.rs")),
        ("glass", include_str!("../../viewer/src/glass.rs")),
        (
            "opacity_fade",
            include_str!("../../viewer/src/opacity_fade.rs"),
        ),
        ("waterfall", include_str!("../../viewer/src/waterfall.rs")),
        ("uber", include_str!("../../viewer/src/uber.rs")),
    ] {
        assert!(
            src.contains("crate::upgrades::game_alpha_channel_blend(descriptor);"),
            "{name} must blend its alpha as the game does"
        );
    }
    for (name, src) in [
        (
            "animated_uv",
            include_str!("../../viewer/src/animated_uv.rs"),
        ),
        (
            "animated_vfx",
            include_str!("../../viewer/src/animated_vfx.rs"),
        ),
        (
            "animated_flipbook",
            include_str!("../../viewer/src/animated_flipbook.rs"),
        ),
        (
            "particles and projectors",
            include_str!("../../viewer_fx/src/fx/materials.rs"),
        ),
    ] {
        assert!(
            src.contains("upgrades::effect_alpha_channel_blend(descriptor);"),
            "{name} must keep its opacity out of the bloom mask"
        );
    }
}

/// `viewer::upgrades` tells the interface's pictures from the game's view by
/// the number of samples per pixel, so the cameras must keep these numbers.
#[test]
fn only_the_interface_pictures_draw_with_several_samples() {
    assert!(include_str!("scene_setup.rs").contains("Msaa::Off"));
    for (name, src) in [
        ("portrait", include_str!("portrait.rs")),
        ("saber bench", include_str!("flash/saber_bench/stage.rs")),
    ] {
        assert_eq!(
            src.matches("Camera3d::default()").count(),
            src.matches("Msaa::Sample4").count(),
            "{name}"
        );
        assert!(!src.contains("Msaa::Off"), "{name}");
    }
}
