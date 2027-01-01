// Shared SWTOR Shader Model 3.0 lighting math for OpenHero.
//
// Implements gamma-space ramp lighting, scrolling world-XZ cloud shadows,
// up to 8 directional shadow cascades with 7-tap screen-space dithered PCF,
// cinematic shadow overrides, per-object self-shadow masking, and SWTOR-native
// local-light evaluators for Uber, SkinB, HairC, Garment, and Eye.

#define_import_path viewer::swtor_char_lighting

#import bevy_pbr::{
    clustered_forward as clustering,
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_types::PbrInput,
    shadow_sampling,
    shadows,
    spot_shadow,
    utils::one_at_a_time,
}
#import viewer::swtor_lighting::{swtor_clip_fog_distance, swtor_is_preview}
#import bevy_render::maths::orthonormalize
#import viewer::swtor_tex::{tex_level, tex_load}

// A material's texture and sampler, as `swtor_tex.wgsl` takes them.
#ifdef BINDLESS
alias SwtorTexture = u32;
alias SwtorSampler = u32;
#else
alias SwtorTexture = texture_2d<f32>;
alias SwtorSampler = sampler;
#endif

const SWTOR_MIN_RETURN_COLOR: vec3<f32> = vec3<f32>(0.005882, 0.005882, 0.005882);

const VOGEL_7: array<vec2<f32>, 7> = array<vec2<f32>, 7>(
    vec2<f32>(0.2672612, 0.0000000),
    vec2<f32>(-0.3413355, 0.3126912),
    vec2<f32>(0.0522469, -0.5953261),
    vec2<f32>(0.4302312, 0.5611605),
    vec2<f32>(-0.7895272, -0.1396563),
    vec2<f32>(0.7479091, -0.4757586),
    vec2<f32>(-0.2501610, 0.9305863),
);

const VOGEL_3: array<vec2<f32>, 3> = array<vec2<f32>, 3>(
    vec2<f32>(0.4082483, 0.0000000),
    vec2<f32>(-0.5213985, 0.4776438),
    vec2<f32>(0.0798084, -0.9093756),
);

/// The steps in pixels by which a pixel moves its samples of a lamp's shadow
/// map, across and down. [`swtor_lamp_shadow_jitter`] picks one of each.
const LAMP_SHADOW_STEPS_X: array<f32, 5> = array<f32, 5>(-1.0, 0.6, -0.45, 0.85, 0.1);
const LAMP_SHADOW_STEPS_Y: array<f32, 7> = array<f32, 7>(
    1.0, 0.35, -0.65, -0.25, 0.5, 0.1, -0.85,
);

/// The four outer samples of a lamp's shadow map around the moved centre.
const LAMP_SHADOW_OUTER: array<vec2<f32>, 4> = array<vec2<f32>, 4>(
    vec2<f32>(0.91, -1.03),
    vec2<f32>(-1.01, -0.95),
    vec2<f32>(0.94, 0.98),
    vec2<f32>(-0.97, 0.92),
);

/// The three inner samples, around a centre that is moved two thirds as far.
const LAMP_SHADOW_INNER: array<vec2<f32>, 3> = array<vec2<f32>, 3>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(0.95, -0.25),
    vec2<f32>(-0.97, 0.2),
);

/// Whether this view is a character preview (the character sheet's 3D view, the
/// portraits), which lights its character with its own fixed rig instead of the
/// area's.
fn swtor_preview_view() -> bool {
    return swtor_is_preview();
}

/// Kaplanyan/Toksvig geometric normal derivative specular anti-aliasing cap.
fn swtor_specular_aa_max_power(N: vec3<f32>) -> f32 {
    let dndx = dpdx(N);
    let dndy = dpdy(N);
    let variance = dot(dndx, dndx) + dot(dndy, dndy);
    let kernel_roughness2 = min(variance * 0.25, 0.18);
    return max(1.0, 2.0 / max(kernel_roughness2, 1e-4) - 2.0);
}

var<private> swtor_local_max_spec_power: f32 = 1e6;

/// Caches `swtor_specular_aa_max_power(N)` from uniform control flow so local
/// light loops can cap specular exponent without calling `dpdx`/`dpdy` inside
/// non-uniform branches.
fn swtor_set_local_specular_aa(N: vec3<f32>) {
    swtor_local_max_spec_power = swtor_specular_aa_max_power(N);
}

/// The preview rig's light ramp: a neutral studio falloff in place of the
/// area's ramp, from the shadowed side (`ndotl` -1) to the key (1), a
/// little darker where the shadow row says so.
fn swtor_preview_ramp(ndotl: f32, shadow: f32) -> vec3<f32> {
    let lit = clamp(ndotl * 0.5 + 0.5, 0.0, 1.0);
    let value = mix(0.12, 1.0, lit * lit * (3.0 - 2.0 * lit));
    return vec3<f32>(1.0, 0.975, 0.95) * value * mix(0.72, 1.0, clamp(shadow, 0.0, 1.0));
}

const SWTOR_LIGHT_TYPE_DIRECTIONAL: u32 = 1u;
const SWTOR_LIGHT_TYPE_OMNI: u32 = 2u;
const SWTOR_LIGHT_TYPE_SPOT: u32 = 3u;
const SWTOR_LIGHT_TYPE_PROJECTED: u32 = 4u;

const SWTOR_LIGHT_FLAG_DO_CHARACTERS: u32 = 1u << 0u;
const SWTOR_LIGHT_FLAG_DO_SPECULAR: u32 = 1u << 1u;
const SWTOR_LIGHT_FLAG_DO_BUMP: u32 = 1u << 2u;
const SWTOR_LIGHT_FLAG_REFLECT: u32 = 1u << 3u;
const SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS: u32 = 1u << 4u;
const SWTOR_LIGHT_FLAG_DO_GRANNY: u32 = 1u << 5u;
const SWTOR_LIGHT_FLAG_DO_SPEED_TREE: u32 = 1u << 6u;
const SWTOR_LIGHT_FLAG_DO_WATER: u32 = 1u << 7u;
const SWTOR_LIGHT_FLAG_CASTS_SHADOWS: u32 = 1u << 8u;
const SWTOR_LIGHT_FLAG_HAS_GOBO: u32 = 1u << 9u;
const SWTOR_LIGHT_FLAG_HAS_FALLOFF: u32 = 1u << 10u;
const SWTOR_LIGHT_FLAG_HAS_RAMP: u32 = 1u << 11u;

const SWTOR_SURFACE_CHARACTER: u32 = SWTOR_LIGHT_FLAG_DO_CHARACTERS;
const SWTOR_SURFACE_GRANNY: u32 = SWTOR_LIGHT_FLAG_DO_GRANNY;
const SWTOR_SURFACE_HEIGHTMAP: u32 = SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS;
const SWTOR_SURFACE_SPEED_TREE: u32 = SWTOR_LIGHT_FLAG_DO_SPEED_TREE;
const SWTOR_SURFACE_WATER: u32 = SWTOR_LIGHT_FLAG_DO_WATER;

// A room's fog, clouds, shadows and cutscene lights come as a texture with one
// texel for each field (`SwtorLightingUniform::texels` on the host side, in
// this order). A shader reads a field where it needs it. All 76 numbers at once
// would stay in the graphics chip's registers up to the end of the shader, and
// it could then work on fewer pixels at a time.
const ROOM_PARAMS: i32 = 0;
const ROOM_DIFFUSE_TINT: i32 = 1;
const ROOM_LIGHT: i32 = 2;
const ROOM_FLAGS_AND_SKY_BOOST: i32 = 3;
const ROOM_FOG_NEAR_MIN: i32 = 4;
const ROOM_FOG_FAR_MAX: i32 = 5;
const ROOM_FOG_SKY: i32 = 6;
const ROOM_FOG_DISTANCES: i32 = 7;
const ROOM_CSS_KEY_DIR: i32 = 8;
const ROOM_CSS_KEY_COLOR: i32 = 9;
const ROOM_CSS_AMBIENT_DIR: i32 = 10;
const ROOM_CSS_AMBIENT_COLOR: i32 = 11;
const ROOM_CHAR_LIGHT_DIR: i32 = 12;
const ROOM_SHADOW_OVERRIDE: i32 = 13;
const ROOM_CLOUD_OFFSET: i32 = 14;
const ROOM_CLOUD_PARAMS: i32 = 15;
const ROOM_CLOUD_FLAGS: i32 = 16;
const ROOM_BLOOM_PARAMS: i32 = 17;
const ROOM_CLOUD_SPEED: i32 = 18;

/// Reads one field of a room's numbers.
fn swtor_room_field(lighting: SwtorTexture, field: i32) -> vec4<f32> {
    return tex_load(lighting, vec2<i32>(field, 0));
}

/// The number of the room the shaded surface belongs to, or 0 when it belongs
/// to none. A lamp restricted to its own room leaves other rooms' surfaces
/// dark, and still lights surfaces that have no room.
var<private> swtor_surface_room: u32 = 0u;

/// Reads a world surface's room number from its room's ramp. World shaders
/// call this before their lamp loop. Characters call
/// [`swtor_set_character_room`].
fn swtor_set_surface_room(ramp_tex: SwtorTexture) {
    let number = tex_load(ramp_tex, vec2<i32>(8, 3));
    swtor_surface_room = u32(number.x * 255.0 + 0.5) + u32(number.y * 255.0 + 0.5) * 256u;
}

/// Reads a character's room number from the room's lighting. The fourth number
/// beside the tint is one more than the room's number.
fn swtor_set_character_room(lighting: SwtorTexture) {
    let number = swtor_room_field(lighting, ROOM_DIFFUSE_TINT).w;
    swtor_surface_room = u32(max(number - 0.5, 0.0));
}

/// One active SWTOR local light.
struct GpuSwtorLocalLight {
    pos_range: vec4<f32>,
    color_intensity: vec4<f32>,
    dir_cos_outer: vec4<f32>,
    proj_right_cos_inner: vec4<f32>,
    proj_up_tan_outer: vec4<f32>,
    gobo_uv_rect: vec4<f32>,
    map_and_shadow: vec4<f32>,
    extents_rear: vec4<f32>,
    flags_meta: vec4<u32>,
}

// The lights in use come as a texture (`GpuSwtorLocalLights`), which
// many materials can share in one bind group: a light a column, a field a
// row (`0..8`), row `9` holds `(count, grid_origin_x, grid_origin_z, inv_xz_cell_size)`
// at `(0, 9)` and `(grid_origin_y, inv_y_cell_size, 0.0, 0.0)` at `(1, 9)`, and rows
// `10..17` hold a 16x16x4 3D spatial light grid (`x = (cy * 16 + cz) * 16 + cx`).
// Rows `18` and `19` hold the lowest and the highest corner of each light's box,
// two texels side by side for each light.
//
// On most graphics cards the same numbers also come in a buffer of the view
// (`lamp_buffer.rs`), one row after the other. An AMD chip reads and keeps a
// number from a buffer only once for 64 pixels, if all of them read the same
// place. So a lamp loop goes through its cells one at a time (`one_at_a_time`),
// and the place of what it reads of a light does not depend on the pixel.
const LIGHT_COLUMNS: u32 = 1024u;
const LIGHT_POS_RANGE: u32 = 0u;
const LIGHT_COLOR_INTENSITY: u32 = LIGHT_COLUMNS;
const LIGHT_DIR_COS_OUTER: u32 = 2u * LIGHT_COLUMNS;
const LIGHT_PROJ_RIGHT_COS_INNER: u32 = 3u * LIGHT_COLUMNS;
const LIGHT_PROJ_UP_TAN_OUTER: u32 = 4u * LIGHT_COLUMNS;
const LIGHT_GOBO_UV_RECT: u32 = 5u * LIGHT_COLUMNS;
const LIGHT_MAP_AND_SHADOW: u32 = 6u * LIGHT_COLUMNS;
const LIGHT_EXTENTS_REAR: u32 = 7u * LIGHT_COLUMNS;
const LIGHT_FLAGS: u32 = 8u * LIGHT_COLUMNS;
const LIGHT_GRID_HEADER: u32 = 9u * LIGHT_COLUMNS;
const LIGHT_GRID: u32 = 10u * LIGHT_COLUMNS;
const LIGHT_BOXES: u32 = 18u * LIGHT_COLUMNS;

/// How many lights a cell of the grid lists at most.
const LIGHTS_PER_CELL: u32 = 62u;

/// The cell of a place that no light reaches ([`swtor_light_cell`]).
const NO_LIGHT_CELL: u32 = 0xFFFFFFFFu;

/// Reads the four numbers at `place` in the light list, which counts its texels
/// row by row.
fn swtor_light_numbers(lights: SwtorTexture, place: u32) -> vec4<f32> {
#ifdef SURFACE_LAMPS_ARE_USABLE
    return view_bindings::surface_lamps[place];
#else
    return tex_load(lights, vec2<i32>(vec2<u32>(place % LIGHT_COLUMNS, place / LIGHT_COLUMNS)));
#endif
}

/// How far this pixel moves its samples of every lamp's shadow map.
/// [`swtor_light_cell`] works it out once for all lamps.
var<private> swtor_lamp_jitter: vec2<f32> = vec2<f32>(0.0);

/// The cell of the 16x16x4 light grid that `world_position` is in, or
/// [`NO_LIGHT_CELL`] where no light reaches.
fn swtor_light_cell(
    lights: SwtorTexture,
    world_position: vec3<f32>,
    frag_coord_xy: vec2<f32>,
) -> u32 {
    let header = swtor_light_numbers(lights, LIGHT_GRID_HEADER);
    let heights = swtor_light_numbers(lights, LIGHT_GRID_HEADER + 1u);
    if header.x < 1.0 || header.w <= 0.0 || heights.y <= 0.0 {
        return NO_LIGHT_CELL;
    }
    let cell = vec3<i32>(floor(vec3<f32>(
        (world_position.x - header.y) * header.w,
        (world_position.y - heights.x) * heights.y,
        (world_position.z - header.z) * header.w,
    )));
    if any(cell < vec3<i32>(0)) || any(cell >= vec3<i32>(16, 4, 16)) {
        return NO_LIGHT_CELL;
    }
    swtor_lamp_jitter = swtor_lamp_shadow_jitter(frag_coord_xy);
    return u32((cell.y * 16 + cell.z) * 16 + cell.x);
}

/// How many lights the cell `cell` of the grid lists.
fn swtor_cell_count(lights: SwtorTexture, cell: u32) -> u32 {
    if cell == NO_LIGHT_CELL {
        return 0u;
    }
    return min(u32(swtor_light_numbers(lights, LIGHT_GRID + cell).x), LIGHTS_PER_CELL);
}

/// The number of the `slot`-th light in the cell `cell` (`slot` is below
/// [`swtor_cell_count`]). The cell's first number is the count. Each number
/// after it holds two lights.
fn swtor_cell_light(lights: SwtorTexture, cell: u32, slot: u32) -> u32 {
    let at = 1u + (slot >> 1u);
    let pairs = swtor_light_numbers(lights, LIGHT_GRID + (at >> 2u) * LIGHT_COLUMNS + cell);
    return (u32(pairs[at & 3u]) >> (11u * (slot & 1u))) & 2047u;
}

/// Whether the light `index` can light the surface at `world_position`. It looks
/// at what the light is for, at the room it is restricted to, and at the box
/// that holds every point it reaches.
fn swtor_listed_light_reaches(
    lights: SwtorTexture,
    index: u32,
    world_position: vec3<f32>,
    surface_bit: u32,
) -> bool {
    let flags = swtor_light_numbers(lights, LIGHT_FLAGS + index);
    if (u32(flags.y) & surface_bit) == 0u {
        return false;
    }
    // The first number holds the light's type in its low three bits. Above
    // them is the room the light is restricted to, or 0 for no restriction.
    let light_room = u32(flags.x) >> 3u;
    if light_room != 0u && swtor_surface_room != 0u && light_room != swtor_surface_room {
        return false;
    }
    let lowest = swtor_light_numbers(lights, LIGHT_BOXES + 2u * index).xyz;
    let highest = swtor_light_numbers(lights, LIGHT_BOXES + 2u * index + 1u).xyz;
    return all(world_position >= lowest) && all(world_position <= highest);
}

/// The whole of the light `index`.
fn swtor_listed_light(lights: SwtorTexture, index: u32) -> GpuSwtorLocalLight {
    let flags = swtor_light_numbers(lights, LIGHT_FLAGS + index);
    let shadow_idx = select(0xFFFFFFFFu, u32(flags.w), flags.w >= 0.0);
    return GpuSwtorLocalLight(
        swtor_light_numbers(lights, LIGHT_POS_RANGE + index),
        swtor_light_numbers(lights, LIGHT_COLOR_INTENSITY + index),
        swtor_light_numbers(lights, LIGHT_DIR_COS_OUTER + index),
        swtor_light_numbers(lights, LIGHT_PROJ_RIGHT_COS_INNER + index),
        swtor_light_numbers(lights, LIGHT_PROJ_UP_TAN_OUTER + index),
        swtor_light_numbers(lights, LIGHT_GOBO_UV_RECT + index),
        swtor_light_numbers(lights, LIGHT_MAP_AND_SHADOW + index),
        swtor_light_numbers(lights, LIGHT_EXTENTS_REAR + index),
        vec4<u32>(u32(flags.x) & 7u, u32(flags.y), u32(flags.z), shadow_idx),
    );
}

fn swtor_quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

/// Evaluates world-XZ scrolling cloud-shadow attenuation (`cloud_tex` blended
/// by squared normalized weights from `cloud_mask_tex`). Returns `1.0` when
/// scrolling cloud shadows are disabled for the room, and in the `MINSPEC`
/// tier, whose shaders do not sample them.
fn swtor_sample_cloud_shadow(
    lighting: SwtorTexture,
    world_pos: vec3<f32>,
    cloud_tex: SwtorTexture,
    cloud_samp: SwtorSampler,
    cloud_mask_tex: SwtorTexture,
) -> f32 {
#ifdef MINSPEC
    return 1.0;
#else
    if swtor_room_field(lighting, ROOM_CLOUD_FLAGS).x < 0.5 || swtor_preview_view() {
        return 1.0;
    }
    let offset = swtor_room_field(lighting, ROOM_CLOUD_OFFSET)
        + swtor_room_field(lighting, ROOM_CLOUD_SPEED) * view_bindings::globals.time;
    let params = swtor_room_field(lighting, ROOM_CLOUD_PARAMS);
    let uv_cloud = fract((world_pos.xz * params.x + offset.xy) * 0.0625) * 16.0;
    let uv_mask = fract((world_pos.xz * params.y + offset.zw) * 0.0625) * 16.0;
    let cloud_rgba = tex_level(cloud_tex, cloud_samp, uv_cloud, 0.0);
    var mask_w = tex_level(cloud_mask_tex, cloud_samp, uv_mask, 0.0) + vec4<f32>(0.00392157);
    mask_w = mask_w * mask_w;
    mask_w = mask_w / max(dot(mask_w, vec4<f32>(1.0)), 1e-5);
    let blended = dot(cloud_rgba, mask_w);
    return clamp(params.z * blended + params.w, 0.0, 1.0);
#endif
}

/// The raw ambient occlusion of this pixel, which [`swtor_sample_ssao`] keeps
/// for the character shaders' lamp loops. It stays 1 in a shader that reads no
/// ambient occlusion.
var<private> swtor_kept_ssao: f32 = 1.0;

/// The screen-space ambient occlusion at `frag_coord_xy`, or `1.0` when it is
/// off. The view binding holds the picture `swtor_ssao.rs` makes. It was
/// already stretched to this pass's size with bilinear filtering, so one
/// texel load gives the filtered value. The `MINSPEC` tier has no
/// ambient-occlusion variant, so it returns `1.0` as well. The value is also
/// kept in [`swtor_kept_ssao`].
fn swtor_sample_ssao(frag_coord_xy: vec2<f32>) -> f32 {
#ifdef MINSPEC
    return 1.0;
#else
#ifdef SCREEN_SPACE_AMBIENT_OCCLUSION
    swtor_kept_ssao = clamp(
        textureLoad(view_bindings::screen_space_ambient_occlusion_texture, vec2<i32>(frag_coord_xy), 0i).r,
        0.0,
        1.0,
    );
    return swtor_kept_ssao;
#else
    return 1.0;
#endif
#endif
}

#ifdef ENVIRONMENT_MAP
/// How many levels the room's reflection cubemap has.
fn swtor_environment_levels() -> u32 {
#ifdef MULTIPLE_LIGHT_PROBES_IN_ARRAY
    let cube_idx = view_bindings::light_probes.view_cubemap_index;
    return max(textureNumLevels(view_bindings::specular_environment_maps[cube_idx]), 1u);
#else
    return view_bindings::light_probes.smallest_specular_mip_level_for_view + 1u;
#endif
}

/// One texel of the room's reflection cubemap in display (sRGB) values. `dir`
/// points at the texel's centre on `level`.
fn swtor_environment_texel(dir: vec3<f32>, level: f32) -> vec3<f32> {
#ifdef MULTIPLE_LIGHT_PROBES_IN_ARRAY
    let cube_idx = view_bindings::light_probes.view_cubemap_index;
    let linear_rgb = textureSampleLevel(
        view_bindings::specular_environment_maps[cube_idx],
        view_bindings::environment_map_sampler,
        dir,
        level,
    ).rgb;
#else
    let linear_rgb = textureSampleLevel(
        view_bindings::specular_environment_map,
        view_bindings::environment_map_sampler,
        dir,
        level,
    ).rgb;
#endif
    return swtor_linear_to_srgb(clamp(linear_rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
}

/// One level of the room's reflection cubemap at `dir`. The four nearest
/// texels are mixed as the display values the art stores, within one face, as
/// the game's sampler does. The hardware would mix them in linear light, which
/// comes out brighter wherever light and dark texels meet.
fn swtor_environment_level(dir: vec3<f32>, level: f32) -> vec3<f32> {
#ifdef MULTIPLE_LIGHT_PROBES_IN_ARRAY
    let cube_idx = view_bindings::light_probes.view_cubemap_index;
    let side = f32(textureDimensions(view_bindings::specular_environment_maps[cube_idx], u32(level)).x);
#else
    let side = f32(textureDimensions(view_bindings::specular_environment_map, u32(level)).x);
#endif
    // The largest axis picks the face. The other two run across it, from -1
    // to 1.
    let size = abs(dir);
    let largest = max(size.x, max(size.y, size.z));
    let at = dir / max(largest, 1e-6);
    var across = vec3<f32>(1.0, 0.0, 0.0);
    var down = vec3<f32>(0.0, 1.0, 0.0);
    if size.x >= largest {
        across = vec3<f32>(0.0, 0.0, 1.0);
    } else if size.y >= largest {
        down = vec3<f32>(0.0, 0.0, 1.0);
    }
    let face = at * (vec3<f32>(1.0) - across - down);
    let texel = (vec2<f32>(dot(at, across), dot(at, down)) * 0.5 + 0.5) * side - 0.5;
    let first = floor(texel);
    let part = texel - first;
    let edge = vec2<f32>(side - 1.0);
    let low = (clamp(first, vec2<f32>(0.0), edge) + 0.5) / side * 2.0 - 1.0;
    let high = (clamp(first + 1.0, vec2<f32>(0.0), edge) + 0.5) / side * 2.0 - 1.0;
    let top = mix(
        swtor_environment_texel(face + across * low.x + down * low.y, level),
        swtor_environment_texel(face + across * high.x + down * low.y, level),
        part.x,
    );
    let bottom = mix(
        swtor_environment_texel(face + across * low.x + down * high.y, level),
        swtor_environment_texel(face + across * high.x + down * high.y, level),
        part.x,
    );
    return mix(top, bottom, part.y);
}

/// The room's reflection cubemap in display values at the game's level of
/// detail, clamped to the levels the cubemap has.
fn swtor_character_environment(dir: vec3<f32>, raw_lod: f32) -> vec3<f32> {
    let last = f32(swtor_environment_levels() - 1u);
    let lod = clamp(raw_lod, 0.0, last);
    let level = floor(lod);
    return mix(
        swtor_environment_level(dir, level),
        swtor_environment_level(dir, min(level + 1.0, last)),
        lod - level,
    );
}
#endif

/// Samples the room's reflection cubemap, which holds the blurred levels the
/// game's artists stored in it, using SWTOR's `#envmap` reflection equation (`Eye#firstPass#envmap`, `HairC#firstPass#envmap`,
/// `Garment#firstPass#envmap`).
///
/// `refl_params` carries the four clamped `[0, 1]` material parameters:
/// `(reflectionIntensity, reflectionBlurIntensity, reflectionContrast, reflectionSpecInfluence)`.
/// Returns `vec4(env_reflection_srgb, diffuse_attenuation)`.
fn swtor_sample_envmap_reflection(
    N: vec3<f32>,
    V: vec3<f32>,
    gloss: vec4<f32>,
    refl_mask: f32,
    refl_params: vec4<f32>,
) -> vec4<f32> {
#ifdef ENVIRONMENT_MAP
    let mask = clamp(refl_mask, 0.0, 1.0);
    let intensity = clamp(refl_params.x, 0.0, 1.0);
    if view_bindings::light_probes.view_cubemap_index < 0 || mask <= 0.001 || intensity <= 0.001 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let blur = clamp(refl_params.y, 0.0, 1.0);
    let contrast = clamp(refl_params.z, 0.0, 1.0);
    let spec_inf = clamp(refl_params.w, 0.0, 1.0);

    let vr = reflect(-V, N);
    var sample_dir = swtor_quat_rotate(view_bindings::light_probes.view_rotation, vr);
    sample_dir.z = -sample_dir.z;

    let raw_lod = (1.0 - clamp(gloss.a, 0.0, 1.0) * blur) * 7.0;
    let env_srgb = swtor_character_environment(sample_dir, raw_lod);

    // Contrast curve: `c_luma = saturate((1 + c * (luma - 1) - c) / (1.0001 - c))`,
    // `env_col = lerp(env_srgb, c_luma, c)`.
    let env_luma = dot(env_srgb, vec3<f32>(0.3, 0.59, 0.11));
    let c_luma = clamp((1.0 + contrast * (env_luma - 1.0) - contrast) / (1.0001 - contrast), 0.0, 1.0);
    let env_col = mix(env_srgb, vec3<f32>(c_luma), contrast);

    let f = mask * clamp(N.y * 0.75 + 0.85, 0.0, 1.0);
    let f_edge = clamp(f * (1.6 - 0.6 * mask), 0.0, 1.0);
    let ndotv = clamp(dot(N, V), 0.0, 1.0);
    let f2 = f * f;
    let f5 = f2 * f2 * f;
    let fresnel = mix(f_edge, f5, ndotv * ndotv);

    let gloss_sat = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let tint = mix(vec3<f32>(1.0), gloss_sat, spec_inf);
    let env_refl = clamp(env_col * fresnel * tint * intensity, vec3<f32>(0.0), vec3<f32>(1.0));
    let tint_weight = clamp((tint.r + tint.g + tint.b) * 0.5, 0.0, 1.0);
    let diff_att = clamp(1.0 - 0.5 * mask * intensity * tint_weight, 0.0, 1.0);
    return vec4<f32>(env_refl, diff_att);
#else
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
#endif
}

/// Blends `#envmap` reflection between shadowed (`env_refl * eff_light`) and
/// lit (`env_refl`) terms by `max(shadow, 0.5)`, matching `HairC#firstPass#envmap`
/// and `Garment#firstPass#envmap`.
fn swtor_blend_envmap(env_refl: vec3<f32>, eff_light: vec3<f32>, shadow: f32) -> vec3<f32> {
    return mix(env_refl * eff_light, env_refl, max(clamp(shadow, 0.0, 1.0), 0.5));
}

fn swtor_linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let lo = clamped * 12.92;
    let hi = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, clamped <= vec3<f32>(0.0031308));
}

fn swtor_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let lo = clamped / 12.92;
    let hi = pow((clamped + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, clamped <= vec3<f32>(0.04045));
}

/// Recovers SWTOR gloss color (`rgb`) and gloss exponent channel (`a` in 0..1)
/// from Bevy's `PbrInput` metallic-roughness parameters using a pre-converted
/// `base_srgb` color.
fn swtor_extract_gloss_srgb(pbr_input: PbrInput, base_srgb: vec3<f32>) -> vec4<f32> {
    let gloss_a = clamp((1.0 - pbr_input.material.perceptual_roughness) / 0.85, 0.0, 1.0);
    let metallic = clamp(pbr_input.material.metallic, 0.0, 1.0);
    let spec_strength = clamp(mix(gloss_a * 0.20, 0.72, metallic), 0.0, 0.85);
    let gloss_rgb = mix(vec3<f32>(spec_strength), base_srgb * spec_strength, metallic * 0.65);
    return vec4<f32>(gloss_rgb, gloss_a);
}

/// Recovers SWTOR gloss color (`rgb`) and gloss exponent channel (`a` in 0..1)
/// from Bevy's `PbrInput` metallic-roughness parameters.
fn swtor_extract_gloss(pbr_input: PbrInput) -> vec4<f32> {
    let base_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    return swtor_extract_gloss_srgb(pbr_input, base_srgb);
}

/// Reads the shared 64x4 SWTOR ramp texture at the exact shader UV:
/// `u = ndotl * 0.484375 + 0.5`, `v = shadow * 0.5 + 0.25`.
fn swtor_sample_ramp(
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    ndotl: f32,
    shadow: f32,
) -> vec3<f32> {
    if swtor_preview_view() {
        return swtor_preview_ramp(ndotl, shadow);
    }
    let u = clamp(ndotl * 0.484375 + 0.5, 0.015625, 0.984375);
    let v = (clamp(shadow, 0.0, 1.0) * 2.0 + 0.5) / 4.0;
    return tex_level(ramp_tex, ramp_samp, vec2<f32>(u, v), 0.0).rgb;
}

/// Reads the room's lighting parameters.
fn swtor_read_room_params(lighting: SwtorTexture) -> vec4<f32> {
    let params = swtor_room_field(lighting, ROOM_PARAMS);
    if swtor_preview_view() {
        // The preview's own rig: the key light's colour, full diffuse.
        return vec4<f32>(params.x, params.y, 1.0, 0.0);
    }
    return params;
}

/// Reads the room's primary diffuse light tint.
fn swtor_read_diffuse_tint(lighting: SwtorTexture) -> vec3<f32> {
    return max(swtor_room_field(lighting, ROOM_DIFFUSE_TINT).rgb, vec3<f32>(0.05));
}

/// Reads the bloom of glowing parts (`x`), and from which brightness a
/// highlight blooms (`z`) and how strongly (`w`).
fn swtor_read_bloom_params(lighting: SwtorTexture) -> vec4<f32> {
    return swtor_room_field(lighting, ROOM_BLOOM_PARAMS);
}

/// Resolves the per-room primary light direction (`xyz`) and `SampleShadows`
/// flag (`w` > 0.5) for world geometry.
fn swtor_resolve_room_light(
    lighting: SwtorTexture,
    fallback_dir: vec3<f32>,
    global_casts_shadows: bool,
) -> vec4<f32> {
    var sample_shadows = select(0.0, 1.0, global_casts_shadows);
    var dir = fallback_dir;
    if swtor_room_field(lighting, ROOM_FLAGS_AND_SKY_BOOST).x > 0.5 {
        let room_light = swtor_room_field(lighting, ROOM_LIGHT);
        let room_shadows = room_light.w > 0.5;
        if room_shadows {
            sample_shadows = select(0.0, 1.0, global_casts_shadows);
        } else {
            let raw_dir = room_light.xyz;
            let len_sq = dot(raw_dir, raw_dir);
            dir = select(vec3<f32>(0.0, 1.0, 0.0), raw_dir * inverseSqrt(len_sq), len_sq > 1e-4);
            sample_shadows = 0.0;
        }
    }
    return vec4<f32>(dir, sample_shadows);
}

/// Resolves the primary light direction (`xyz`) and `SampleShadows` flag (`w`)
/// for character shaders, honoring `CinematicShadowForceOff`,
/// `CinematicShadowForceUseDirectionalOff`, and `CinematicShadowForceInGameLighting`.
fn swtor_resolve_character_light(
    lighting: SwtorTexture,
    fallback_dir: vec3<f32>,
    global_casts_shadows: bool,
) -> vec4<f32> {
    if swtor_preview_view() {
        // Lit by the preview's key light, unshadowed.
        return vec4<f32>(fallback_dir, 0.0);
    }
    let base = swtor_resolve_room_light(lighting, fallback_dir, global_casts_shadows);
    var dir = base.xyz;
    var sample_shadows = base.w;
    let shadow_override = swtor_room_field(lighting, ROOM_SHADOW_OVERRIDE);
    let char_light_dir = swtor_room_field(lighting, ROOM_CHAR_LIGHT_DIR);
    let force_use_dir_off = shadow_override.z > 0.5;
    let force_in_game = shadow_override.w > 0.5;
    if !force_use_dir_off && !force_in_game && char_light_dir.w > 0.5 {
        let raw_cd = char_light_dir.xyz;
        let cd_len_sq = dot(raw_cd, raw_cd);
        dir = select(dir, raw_cd * inverseSqrt(cd_len_sq), cd_len_sq > 1e-4);
    }
    let override_mode = shadow_override.x;
    if override_mode < -0.5 {
        sample_shadows = 0.0;
    } else if override_mode > 0.5 {
        sample_shadows = select(0.0, 1.0, global_casts_shadows);
    }
    return vec4<f32>(dir, sample_shadows);
}

struct SwtorCssLight {
    enabled: bool,
    base_weight: f32,
    key_rgb: vec3<f32>,
    amb_rgb: vec3<f32>,
}

/// Evaluates SWTOR's camera-relative cinematic / CSS lighting (`cssKeyLight*`
/// and `cssAmbient*`), honoring `CinematicShadowForceAmbientOff` and
/// `CinematicShadowForceInGameLighting`.
fn swtor_eval_css_lighting(
    lighting: SwtorTexture,
    N: vec3<f32>,
    wrapped: bool,
) -> SwtorCssLight {
    let css_key_dir = swtor_room_field(lighting, ROOM_CSS_KEY_DIR);
    if css_key_dir.w <= 0.5 || swtor_preview_view() {
        return SwtorCssLight(false, 1.0, vec3<f32>(0.0), vec3<f32>(0.0));
    }
    let shadow_override = swtor_room_field(lighting, ROOM_SHADOW_OVERRIDE);
    if shadow_override.w > 0.5 {
        return SwtorCssLight(false, 1.0, vec3<f32>(0.0), vec3<f32>(0.0));
    }
    let css_key_color = swtor_room_field(lighting, ROOM_CSS_KEY_COLOR);
    let css_ambient_color = swtor_room_field(lighting, ROOM_CSS_AMBIENT_COLOR);
    let k_raw = css_key_dir.xyz;
    let k_len_sq = dot(k_raw, k_raw);
    let kd = select(vec3<f32>(0.0, 1.0, 0.0), k_raw * inverseSqrt(k_len_sq), k_len_sq > 1e-4);

    let a_raw = swtor_room_field(lighting, ROOM_CSS_AMBIENT_DIR).xyz;
    let a_len_sq = dot(a_raw, a_raw);
    let ad = select(vec3<f32>(0.0, 1.0, 0.0), a_raw * inverseSqrt(a_len_sq), a_len_sq > 1e-4);

    let ndotk = dot(N, kd);
    let ndota = dot(N, ad);
    let k_dot = select(
        clamp(ndotk, 0.0, 1.0),
        clamp(mix(ndotk, ndotk * 0.5 + 0.5, 0.25), 0.0, 1.0),
        wrapped,
    );
    let a_dot = select(
        clamp(ndota, 0.0, 1.0),
        clamp(mix(ndota, ndota * 0.5 + 0.5, 0.25), 0.0, 1.0),
        wrapped,
    );
    let force_amb_off = shadow_override.y > 0.5;
    let amb_rgb = select(css_ambient_color.rgb * a_dot, vec3<f32>(0.0), force_amb_off);
    return SwtorCssLight(
        true,
        css_ambient_color.w,
        css_key_color.rgb * k_dot,
        amb_rgb,
    );
}

/// Evaluates SWTOR's `Garment` CSS lighting with `pow(abs(dot(N, H)), 7.0)`
/// metallic sheen modulation on both `cssAmbientDirection` and
/// `cssKeyLightDirection`.
fn swtor_eval_garment_css_lighting(
    lighting: SwtorTexture,
    N: vec3<f32>,
    V: vec3<f32>,
    metal_eff: f32,
) -> SwtorCssLight {
    let css_key_dir = swtor_room_field(lighting, ROOM_CSS_KEY_DIR);
    if css_key_dir.w <= 0.5 || swtor_preview_view() {
        return SwtorCssLight(false, 1.0, vec3<f32>(0.0), vec3<f32>(0.0));
    }
    let shadow_override = swtor_room_field(lighting, ROOM_SHADOW_OVERRIDE);
    if shadow_override.w > 0.5 {
        return SwtorCssLight(false, 1.0, vec3<f32>(0.0), vec3<f32>(0.0));
    }
    let css_key_color = swtor_room_field(lighting, ROOM_CSS_KEY_COLOR);
    let css_ambient_color = swtor_room_field(lighting, ROOM_CSS_AMBIENT_COLOR);
    let k_raw = css_key_dir.xyz;
    let k_len_sq = dot(k_raw, k_raw);
    let kd = select(vec3<f32>(0.0, 1.0, 0.0), k_raw * inverseSqrt(k_len_sq), k_len_sq > 1e-4);

    let a_raw = swtor_room_field(lighting, ROOM_CSS_AMBIENT_DIR).xyz;
    let a_len_sq = dot(a_raw, a_raw);
    let ad = select(vec3<f32>(0.0, 1.0, 0.0), a_raw * inverseSqrt(a_len_sq), a_len_sq > 1e-4);

    let metal_sat = clamp(metal_eff * 2.0, 0.0, 1.0);
    let sheen_blend = clamp(metal_sat * 1.5, 0.0, 1.0);
    let metal_cubed = metal_sat * metal_sat * metal_sat;

    let ndota = clamp(dot(N, ad), 0.0, 1.0);
    let h_amb_raw = V + ad;
    let h_amb_sq = dot(h_amb_raw, h_amb_raw);
    let h_amb = select(N, h_amb_raw * inverseSqrt(h_amb_sq), h_amb_sq > 1e-6);
    let sheen_amb = clamp(pow(abs(dot(N, h_amb)), 7.0), 0.0, 1.0);
    let s_amb = clamp(ndota * 4.0, 0.0, 1.0) * sheen_amb;
    let diff_amb = mix(ndota, s_amb, sheen_blend);
    let boost_amb = mix(1.0, s_amb * 0.5 + 0.5, metal_cubed);

    let ndotk = clamp(dot(N, kd), 0.0, 1.0);
    let h_key_raw = V + kd;
    let h_key_sq = dot(h_key_raw, h_key_raw);
    let h_key = select(N, h_key_raw * inverseSqrt(h_key_sq), h_key_sq > 1e-6);
    let sheen_key = clamp(pow(abs(dot(N, h_key)), 7.0), 0.0, 1.0);
    let s_key = clamp(ndotk * 4.0, 0.0, 1.0) * sheen_key;
    let diff_key = clamp(mix(ndotk, s_key, sheen_blend), 0.0, 1.0);
    let boost_key = mix(1.0, s_key * 0.5 + 0.5, metal_cubed);

    let force_amb_off = shadow_override.y > 0.5;
    let amb_rgb = select(
        css_ambient_color.rgb * (diff_amb * boost_amb),
        vec3<f32>(0.0),
        force_amb_off,
    );
    return SwtorCssLight(
        true,
        css_ambient_color.w,
        css_key_color.rgb * (diff_key * boost_key),
        amb_rgb,
    );
}

// ---------------------------------------------------------------------------
// 8-cascade directional shadows, 7-tap screen-space dithered PCF, and
// per-object DisableSelfShadowing / shadowID masking.
// ---------------------------------------------------------------------------

/// The game's screen-space shadow dither (`Uber` shader and its preshader).
/// A pixel picks an x step from (-1, 0.6, -0.45, 0.85, 0.1) and a y step from
/// (1, 0.35, -0.65, -0.25, 0.5, 0.1, -0.85). The x index is
/// `(3 * (row mod 3) + 1 + shadowDitherOffsetX + column mod 5) mod 5` and the
/// y index is `(3 * (column mod 3) + 1 + shadowDitherOffsetY + row mod 7) mod 7`.
/// The step is scaled by 1.25 times `shadowDitherCinematicMutiplier.x`.
/// The game counts rows from the bottom of the screen and this counts them
/// from the top, which only mirrors the pattern.
/// Interleaved Gradient Noise in `[0, 1)`.
fn swtor_ign(frag_coord_xy: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(frag_coord_xy, vec2<f32>(0.06711056, 0.00583715))));
}

/// Computes an Interleaved Gradient Noise rotation `(cos, sin)` for shadow PCF.
fn swtor_shadow_dither_xy(
    frag_coord_xy: vec2<f32>,
    _offset_x: f32,
    _offset_y: f32,
    _dither_mult: f32,
) -> vec2<f32> {
    let angle = swtor_ign(frag_coord_xy) * 6.2831853;
    return vec2<f32>(cos(angle), sin(angle));
}

/// Samples one directional shadow cascade with an IGN-rotated 7-tap Vogel-disk
/// hardware PCF kernel, `shadowDitherCinematicMutiplier`, and
/// `DisableSelfShadowing` / `shadowID` self-shadow clearance masking.
fn swtor_sample_cascade_pcf7(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    frag_coord_xy: vec2<f32>,
    dither: vec3<f32>,
    disable_self_shadowing: bool,
    shadow_id: u32,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let texel_size = (*cascade).texel_size;

    let normal_offset = (*light).shadow_normal_bias * texel_size * world_normal;
    let self_clear = select(0.0, select(0.22, 0.28, shadow_id != 0u), disable_self_shadowing);
    let depth_offset = ((*light).shadow_depth_bias + self_clear) * (*light).direction_to_light;
    let offset_pos = vec4<f32>(world_position.xyz + normal_offset + depth_offset, world_position.w);

    let light_local = shadows::world_to_directional_light_local(light_id, cascade_index, offset_pos);
    if light_local.w == 0.0 {
        return 1.0;
    }

    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    let dither_mult = clamp(dither.x, 0.05, 4.0);
    let rot = swtor_shadow_dither_xy(
        frag_coord_xy,
        dither.y,
        dither.z,
        dither_mult,
    );

    let dims = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let uv_texel = 1.0 / max(dims, vec2<f32>(1.0));
    let res_scale = clamp(dims.x / 1024.0, 1.0, 1.5);
    let base_uv = light_local.xy;
    let depth = light_local.z;
    let radius = uv_texel * (2.25 * dither_mult * res_scale);

    // The three outermost taps go first. Where they agree the pixel is fully
    // lit or fully shadowed, and the other four are skipped.
    var sum: f32 = 0.0;
    for (var i: u32 = 4u; i < 7u; i = i + 1u) {
        let d = VOGEL_7[i];
        let rd = vec2<f32>(d.x * rot.x - d.y * rot.y, d.x * rot.y + d.y * rot.x);
        sum = sum + shadow_sampling::sample_shadow_map_hardware(base_uv + rd * radius, depth, array_index);
    }
    if sum <= 0.001 || sum >= 2.999 {
        return sum * 0.33333334;
    }
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        let d = VOGEL_7[i];
        let rd = vec2<f32>(d.x * rot.x - d.y * rot.y, d.x * rot.y + d.y * rot.x);
        sum = sum + shadow_sampling::sample_shadow_map_hardware(base_uv + rd * radius, depth, array_index);
    }
    return sum * 0.14285714;
}

/// Samples one directional shadow cascade with an IGN-rotated 3-tap Vogel-disk
/// hardware PCF kernel (cascade 1 on Medium/High).
fn swtor_sample_cascade_pcf3(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    frag_coord_xy: vec2<f32>,
    dither: vec3<f32>,
    disable_self_shadowing: bool,
    shadow_id: u32,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let texel_size = (*cascade).texel_size;

    let normal_offset = (*light).shadow_normal_bias * texel_size * world_normal;
    let self_clear = select(0.0, select(0.22, 0.28, shadow_id != 0u), disable_self_shadowing);
    let depth_offset = ((*light).shadow_depth_bias + self_clear) * (*light).direction_to_light;
    let offset_pos = vec4<f32>(world_position.xyz + normal_offset + depth_offset, world_position.w);

    let light_local = shadows::world_to_directional_light_local(light_id, cascade_index, offset_pos);
    if light_local.w == 0.0 {
        return 1.0;
    }

    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    let dither_mult = clamp(dither.x, 0.05, 4.0);
    let rot = swtor_shadow_dither_xy(
        frag_coord_xy,
        dither.y,
        dither.z,
        dither_mult,
    );

    let dims = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let uv_texel = 1.0 / max(dims, vec2<f32>(1.0));
    let res_scale = clamp(dims.x / 1024.0, 1.0, 1.5);
    let base_uv = light_local.xy;
    let depth = light_local.z;
    let radius = uv_texel * (1.75 * dither_mult * res_scale);

    var sum: f32 = 0.0;
    for (var i: u32 = 0u; i < 3u; i = i + 1u) {
        let d = VOGEL_3[i];
        let rd = vec2<f32>(d.x * rot.x - d.y * rot.y, d.x * rot.y + d.y * rot.x);
        sum = sum + shadow_sampling::sample_shadow_map_hardware(base_uv + rd * radius, depth, array_index);
    }
    return sum * 0.33333334;
}

/// Samples one directional shadow cascade with a 1-tap hardware 2x2 PCF lookup.
fn swtor_sample_cascade_pcf1(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    disable_self_shadowing: bool,
    shadow_id: u32,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let texel_size = (*cascade).texel_size;

    let normal_offset = (*light).shadow_normal_bias * texel_size * world_normal;
    let self_clear = select(0.0, select(0.22, 0.28, shadow_id != 0u), disable_self_shadowing);
    let depth_offset = ((*light).shadow_depth_bias + self_clear) * (*light).direction_to_light;
    let offset_pos = vec4<f32>(world_position.xyz + normal_offset + depth_offset, world_position.w);

    let light_local = shadows::world_to_directional_light_local(light_id, cascade_index, offset_pos);
    if light_local.w == 0.0 {
        return 1.0;
    }

    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    return shadow_sampling::sample_shadow_map_hardware(light_local.xy, light_local.z, array_index);
}

/// Samples one directional shadow cascade with nine fixed taps that together
/// weigh a square of shadow texels like a smooth bell. Every pixel uses the
/// same taps, so the edge of a shadow is an even blur without grain.
fn swtor_sample_cascade_smooth(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    disable_self_shadowing: bool,
    shadow_id: u32,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let texel_size = (*cascade).texel_size;

    let normal_offset = (*light).shadow_normal_bias * texel_size * world_normal;
    let self_clear = select(0.0, select(0.22, 0.28, shadow_id != 0u), disable_self_shadowing);
    let depth_offset = ((*light).shadow_depth_bias + self_clear) * (*light).direction_to_light;
    let offset_pos = vec4<f32>(world_position.xyz + normal_offset + depth_offset, world_position.w);

    let light_local = shadows::world_to_directional_light_local(light_id, cascade_index, offset_pos);
    if light_local.w == 0.0 {
        return 1.0;
    }

    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    return shadow_sampling::sample_shadow_map_castano_thirteen(light_local.xy, light_local.z, array_index);
}

fn swtor_sample_cascade_by_tier(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    frag_coord_xy: vec2<f32>,
    dither: vec3<f32>,
    disable_self_shadowing: bool,
    shadow_id: u32,
    quality_tier: u32,
) -> f32 {
#ifdef MINSPEC
    return swtor_sample_cascade_pcf1(
        light_id, cascade_index, world_position, world_normal,
        disable_self_shadowing, shadow_id,
    );
#else
    // Tiers 3 to 5 are tiers 0 to 2 with smooth shadow edges.
    let quality = quality_tier % 3u;
    if quality_tier >= 3u && (cascade_index <= quality || quality == 2u) {
        return swtor_sample_cascade_smooth(
            light_id, cascade_index, world_position, world_normal,
            disable_self_shadowing, shadow_id,
        );
    }
    if cascade_index == 0u || (cascade_index == 1u && quality >= 2u) {
        return swtor_sample_cascade_pcf7(
            light_id, cascade_index, world_position, world_normal, frag_coord_xy,
            dither, disable_self_shadowing, shadow_id,
        );
    }
    if (cascade_index == 1u && quality >= 1u) || (cascade_index >= 2u && quality >= 2u) {
        return swtor_sample_cascade_pcf3(
            light_id, cascade_index, world_position, world_normal, frag_coord_xy,
            dither, disable_self_shadowing, shadow_id,
        );
    }
    return swtor_sample_cascade_pcf1(
        light_id, cascade_index, world_position, world_normal,
        disable_self_shadowing, shadow_id,
    );
#endif
}

/// Fetches directional shadow visibility across the primary light's cascades
/// (`0..near_n`) using tiered IGN-rotated Vogel-disk PCF, smooth cascade
/// overlap blending on near cascades, and outer 22% distance fade-out.
fn swtor_fetch_directional_shadow_ex(
    light_id: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    view_z: f32,
    frag_coord_xy: vec2<f32>,
    lighting: SwtorTexture,
    disable_self_shadowing: bool,
    shadow_id: u32,
) -> f32 {
    return swtor_fetch_directional_shadow_with(
        light_id, world_position, world_normal, view_z, frag_coord_xy,
        swtor_room_field(lighting, ROOM_CLOUD_FLAGS).yzw,
        swtor_room_field(lighting, ROOM_FOG_SKY).w,
        disable_self_shadowing, shadow_id,
    );
}

/// [`swtor_fetch_directional_shadow_ex`] with the room's numbers already read:
/// `dither` is the size of the blur and its two offsets, and `tier` the quality
/// of the shadows.
fn swtor_fetch_directional_shadow_with(
    light_id: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    view_z: f32,
    frag_coord_xy: vec2<f32>,
    dither: vec3<f32>,
    tier: f32,
    disable_self_shadowing: bool,
    shadow_id: u32,
) -> f32 {
    let primary = &view_bindings::lights.directional_lights[light_id];
    let near_n = (*primary).num_cascades;
    if near_n == 0u {
        return 1.0;
    }

    let max_dist = (*primary).cascades[near_n - 1u].far_bound;
    let depth = -view_z;
    if depth >= max_dist {
        return 1.0;
    }

    let quality_tier = u32(clamp(round(tier), 0.0, 5.0));
    let quality = quality_tier % 3u;
    var shadow: f32 = 1.0;
    var c_idx: u32 = near_n;
    for (var i: u32 = 0u; i < near_n; i = i + 1u) {
        if depth < (*primary).cascades[i].far_bound {
            c_idx = i;
            break;
        }
    }
    if c_idx < near_n {
        shadow = swtor_sample_cascade_by_tier(
            light_id, c_idx, world_position, world_normal, frag_coord_xy,
            dither, disable_self_shadowing, shadow_id, quality_tier,
        );
        let next_idx = c_idx + 1u;
        if next_idx < near_n
            && (c_idx == 0u || (c_idx == 1u && quality >= 1u) || (c_idx == 2u && quality >= 2u))
        {
            let this_far = (*primary).cascades[c_idx].far_bound;
            // The game blends over at most 3.5 m, along a smooth curve.
            let next_near = this_far - min((*primary).cascades_overlap_proportion * this_far, 3.5);
            if depth >= next_near {
                let blend_t = smoothstep(next_near, max(this_far, next_near + 1e-4), depth);
                let next_s = swtor_sample_cascade_by_tier(
                    light_id, next_idx, world_position, world_normal, frag_coord_xy,
                    dither, disable_self_shadowing, shadow_id, quality_tier,
                );
                shadow = mix(shadow, next_s, blend_t);
            }
        }
    }

    let fade_start = max_dist * 0.78;
    let fade_t = smoothstep(fade_start, max_dist, depth);
    return mix(shadow, 1.0, fade_t);
}

/// Compatibility wrapper using default dither settings and no self-shadow
/// masking.
fn swtor_fetch_directional_shadow(
    light_id: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    view_z: f32,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    return swtor_fetch_directional_shadow_with(
        light_id,
        world_position,
        world_normal,
        view_z,
        frag_coord_xy,
        vec3<f32>(1.0, 0.0, 0.0),
        1.0,
        false,
        0u,
    );
}

/// Picks the primary directional light index from Bevy's extracted directional
/// light array, preferring the brightest shadow-casting sun/key light and
/// ignoring zero-illuminance far-cascade companion lights.
fn swtor_primary_dir_light_index(n_dir: u32) -> u32 {
    var best_idx: u32 = 0u;
    var best_score: f32 = -1.0;
    for (var i: u32 = 0u; i < n_dir; i = i + 1u) {
        let dl = &view_bindings::lights.directional_lights[i];
        let luma = dot((*dl).color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        if luma < 1e-4 {
            continue;
        }
        let casts_shadow = ((*dl).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        let score = luma + select(0.0, 1e9, casts_shadow);
        if score > best_score {
            best_score = score;
            best_idx = i;
        }
    }
    return best_idx;
}

// ---------------------------------------------------------------------------
// Ambient occlusion
// ---------------------------------------------------------------------------

/// The ambient occlusion the `Uber` and `UberHueable` shaders use, from the
/// raw screen-space ambient occlusion sample `s`: `s * (0.5 * s + 0.5)`.
fn swtor_uber_ao(s: f32) -> f32 {
    return s * (0.5 * s + 0.5);
}

/// The ambient occlusion the character shaders (`SkinB`, `HairC`, `Garment`,
/// `GarmentScrolling`, `Creature`, `AtlasBody`, `AtlasHead`) use, from the raw
/// screen-space ambient occlusion sample `s`: `s * s`.
fn swtor_char_ao(s: f32) -> f32 {
    return s * s;
}

/// The brightness factor the character shaders' ambient-occlusion variants
/// apply to a ramp tap. `u` is the tap's ramp coordinate, `ao` the curved
/// occlusion and `shadow` the shadow term. With `ao` at 1 this is exactly
/// the 1.05 the variants without occlusion use.
fn swtor_char_ao_brightness(u: f32, ao: f32, shadow: f32) -> f32 {
    let dark = (0.5 * clamp(u, 0.0, 1.0) + 0.5) * (0.7 - 0.7 * ao) + ao;
    return mix(dark, 1.0, clamp(shadow, 0.0, 1.0)) * (1.0 + 0.05 * ao);
}

// ---------------------------------------------------------------------------
// SWTOR-native GPU local-light sampling (Omni, Spot, Projected, gobo, falloff,
// per-light ramp, shadow map, and per-light flags).
// ---------------------------------------------------------------------------

/// What a lamp's shadow map says about one pixel.
struct SwtorLampShadow {
    /// False when the lamp has no map for this pixel. The other fields then
    /// mean nothing.
    sampled: bool,
    /// How much of the lamp the pixel sees: 1 is lit and 0 is in shadow.
    visible: f32,
    /// How far the shadow is lifted toward fully lit
    /// ([`swtor_local_min_shadow`]).
    lifted: f32,
    /// The cosine between the unbumped surface normal and the way to the lamp.
    facing: f32,
}

struct SwtorLocalSample {
    valid: bool,
    L: vec3<f32>,
    atten_rgb: vec3<f32>,
    shadow: SwtorLampShadow,
}

fn swtor_no_lamp_shadow() -> SwtorLampShadow {
    return SwtorLampShadow(false, 1.0, 1.0, 1.0);
}

/// A pixel that a lamp does not light.
fn swtor_unlit_sample() -> SwtorLocalSample {
    return SwtorLocalSample(false, vec3<f32>(0.0), vec3<f32>(0.0), swtor_no_lamp_shadow());
}

/// Joins a lamp's shadow with `term`, the step from the lit to the turned away
/// side of a surface.
///
/// A lamp with a shadow map counts `term` a second time where it lights the
/// surface, so the edge of the lit side is darker than under a lamp without a
/// map. A surface whose unbumped normal is turned farther from the lamp than
/// `turned_limit` is dark. The limit is 0.4 for most surfaces.
fn swtor_lamp_shadow_term(shadow: SwtorLampShadow, term: f32, turned_limit: f32) -> f32 {
    if !shadow.sampled {
        return term;
    }
    if shadow.facing + turned_limit <= 0.0 {
        return 0.0;
    }
    return term * mix(shadow.lifted, term, shadow.visible);
}

/// Samples a local light's per-light `rampLightMap` row pair from
/// `falloff_ramp_tex` when `HAS_RAMP` is set, otherwise returns the analytic
/// local-light ramp fallback.
fn swtor_sample_local_ramp(
    light: GpuSwtorLocalLight,
    ndotl: f32,
    shadow_term: f32,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_HAS_RAMP) != 0u && light.map_and_shadow.y >= 0.0 {
        let u = clamp(ndotl * 0.484375 + 0.5, 0.015625, 0.984375);
        let row_step = 1.0 / f32(max(light.flags_meta.z, 1u));
        let v = light.map_and_shadow.y + clamp(shadow_term, 0.0, 1.0) * row_step;
        return tex_level(falloff_ramp_tex, ramp_samp, vec2<f32>(u, v), 0.0).rgb;
    }
    return vec3<f32>(mix(0.10, 1.0, clamp(ndotl * 0.5 + 0.5, 0.0, 1.0)));
}

/// How much of a shadow picture's value counts at `uv`. It is 1 inside the
/// picture and 0 outside. It falls off over the outer 1/32 of the picture on
/// each side, as in the game.
fn swtor_shadow_edge_fade(uv: vec2<f32>) -> f32 {
    let low = clamp(uv * 32.0, vec2<f32>(0.0), vec2<f32>(1.0));
    let high = clamp((vec2<f32>(1.0) - uv) * 32.0, vec2<f32>(0.0), vec2<f32>(1.0));
    return low.x * low.y * high.x * high.y;
}

/// The start of the jitter pattern in one frame, from 0 to 4 and from 0 to 6.
fn swtor_lamp_shadow_roll(frame: u32) -> vec2<u32> {
    var h = frame * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return vec2<u32>(h % 5u, (h / 5u) % 7u);
}

/// How far this pixel moves its samples of a lamp's shadow map, in steps of
/// `LAMP_SHADOW_STEPS_X` and `LAMP_SHADOW_STEPS_Y`. Neighbouring pixels take
/// different steps, and the pattern starts at another place in each frame.
fn swtor_lamp_shadow_jitter(frag_coord_xy: vec2<f32>) -> vec2<f32> {
    let frame = view_bindings::globals.frame_count;
    var start = swtor_lamp_shadow_roll(frame);
    let last = swtor_lamp_shadow_roll(frame - 1u);
    // The same start twice in a row would leave the pattern standing still.
    if start.x == last.x {
        start.x = start.x + 1u;
    }
    if start.y == last.y {
        start.y = start.y + 1u;
    }
    // The game counts rows from the bottom of the picture.
    let viewport = view_bindings::view.main_pass_viewport;
    let column = u32(max(frag_coord_xy.x - viewport.x, 0.0));
    let row = u32(max(viewport.y + viewport.w - frag_coord_xy.y, 0.0));
    let x = (column + 3u * (row % 3u) + 1u + start.x) % 5u;
    let y = (row + 3u * (column % 3u) + 1u + start.y) % 7u;
    return vec2<f32>(LAMP_SHADOW_STEPS_X[x], LAMP_SHADOW_STEPS_Y[y]);
}

/// How much of a lamp the point `world_position` sees through the shadow map of
/// Bevy's light `light_id`: 1 is lit and 0 is in shadow.
///
/// The map is the lamp's own rectangle. A point behind the lamp, nearer than
/// the near plane or beside the rectangle is lit, and the shadow fades out over
/// the outer 1/32 of the map on each side. The seven comparisons count the
/// same. `kernel` scales their distances, which are in pixels of the map
/// (`lamp_shadow_kernel` in `swtor_lights.rs`).
fn swtor_fetch_lamp_shadow(light_id: u32, world_position: vec3<f32>, kernel: f32) -> f32 {
    let shadow = spot_shadow::spot_shadow_view(light_id);
    let projected = spot_shadow::spot_shadow_project(shadow, world_position);
    if !projected.valid {
        return 1.0;
    }
    let weight = swtor_shadow_edge_fade(projected.uv);
    if weight <= 0.0 {
        return 1.0;
    }
    let texel = shadow.params.x;
    let centre = clamp(projected.uv, vec2<f32>(texel), vec2<f32>(1.0 - texel));
    let jitter = swtor_lamp_jitter * (1.25 * kernel * texel);
    // A pixel that moves its samples farther also moves its surface farther
    // toward the lamp.
    let lift = 0.0375 * (abs(jitter.x) + abs(jitter.y));
    // The empty map holds a depth of 0, so nothing past its far plane may
    // compare below that.
    let depth = max(projected.depth + shadow.params.y + lift, 0.0);

    let spread = 1.875 * kernel * texel;
    var sum: f32 = 0.0;
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        let offset = LAMP_SHADOW_OUTER[i] * vec2<f32>(0.5, 1.0) * spread;
        sum = sum + spot_shadow::spot_shadow_compare(shadow, centre + jitter + offset, depth);
    }
    for (var i: u32 = 0u; i < 3u; i = i + 1u) {
        let offset = LAMP_SHADOW_INNER[i] * spread;
        sum = sum
            + spot_shadow::spot_shadow_compare(shadow, centre + jitter * 0.666 + offset, depth);
    }
    return mix(1.0, sum / 7.0, weight);
}

/// Whether Bevy's light `light_id` holds the shadow map of the lamp at
/// `lamp_position`.
fn swtor_is_lamp_shadow(light_id: u32, lamp_position: vec3<f32>) -> bool {
    let light = &view_bindings::clustered_lights.data[light_id];
    let apart = (*light).position_radius.xyz - lamp_position;
    return ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u
        && dot(apart, apart) < 0.04;
}

/// Reads a lamp's shadow map for one pixel. Every kind of lamp has one aimed
/// map, which a Bevy spot light at the lamp's position draws. The light list
/// names that spot light in `flags_meta.w`. When it names none yet, the pixel's
/// own light cluster is searched.
fn swtor_fetch_local_shadow(
    in: PbrInput,
    view_z: f32,
    light: GpuSwtorLocalLight,
    L: vec3<f32>,
) -> SwtorLampShadow {
    if (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) == 0u
        || (light.flags_meta.y & SWTOR_LIGHT_FLAG_CASTS_SHADOWS) == 0u
    {
        return swtor_no_lamp_shadow();
    }
    let lifted = swtor_local_min_shadow(light);
    if lifted >= 0.999 {
        return swtor_no_lamp_shadow();
    }
    // Hair has the widest limit in [`swtor_lamp_shadow_term`]. A surface turned
    // farther away than that is dark whatever the map holds.
    let facing = dot(in.world_normal, L);
    if facing + 0.8 <= 0.0 {
        return SwtorLampShadow(true, 0.0, lifted, facing);
    }

    let hint_id = light.flags_meta.w;
    var shadow_id = 0xFFFFFFFFu;
    if hint_id < arrayLength(&view_bindings::clustered_lights.data)
        && swtor_is_lamp_shadow(hint_id, light.pos_range.xyz)
    {
        shadow_id = hint_id;
    } else {
        let cluster_index = clustering::view_fragment_cluster_index(
            in.frag_coord.xy,
            view_z,
            in.is_orthographic,
        );
        let ranges = clustering::unpack_clusterable_object_index_ranges(cluster_index);
        for (var i: u32 = ranges.first_spot_light_index_offset;
                i < ranges.first_reflection_probe_index_offset;
                i = i + 1u) {
            let cid = clustering::get_clusterable_object_id(i);
            if swtor_is_lamp_shadow(cid, light.pos_range.xyz) {
                shadow_id = cid;
                break;
            }
        }
    }
    if shadow_id == 0xFFFFFFFFu {
        return swtor_no_lamp_shadow();
    }
    // The search can find another spot light for each pixel, so the chip would
    // keep the map's numbers once for each of them.
    var visible: f32 = 1.0;
    loop {
        let drawn = one_at_a_time(shadow_id);
        if drawn == shadow_id {
            visible = swtor_fetch_lamp_shadow(drawn, in.world_position.xyz, light.map_and_shadow.z);
            break;
        }
    }
    return SwtorLampShadow(true, visible, lifted, facing);
}

/// Evaluates geometry, `lightIlluminationMap` (gobo), `lightFalloffMap`, and
/// shadow visibility for one `GpuSwtorLocalLight`.
fn swtor_sample_local_light(
    in: PbrInput,
    view_z: f32,
    light: GpuSwtorLocalLight,
    surface_bit: u32,
    gobo_tex: SwtorTexture,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> SwtorLocalSample {
    if (light.flags_meta.y & surface_bit) == 0u || light.color_intensity.w <= 0.0001 {
        return swtor_unlit_sample();
    }
    let to_light = light.pos_range.xyz - in.world_position.xyz;
    let dist_sq = dot(to_light, to_light);
    let light_type = light.flags_meta.x;
    if light_type != SWTOR_LIGHT_TYPE_OMNI && light_type != SWTOR_LIGHT_TYPE_DIRECTIONAL {
        let range_m = light.pos_range.w;
        if dist_sq > range_m * range_m {
            return swtor_unlit_sample();
        }
    }
    let dist = sqrt(max(dist_sq, 1e-6));
    let L = select(to_light / dist, -light.dir_cos_outer.xyz, light_type == SWTOR_LIGHT_TYPE_DIRECTIONAL);
    let from_light = -to_light;

    let has_gobo = (light.flags_meta.y & SWTOR_LIGHT_FLAG_HAS_GOBO) != 0u
        && light.gobo_uv_rect.z > 0.0
        && light.gobo_uv_rect.w > 0.0;
    let has_falloff = (light.flags_meta.y & SWTOR_LIGHT_FLAG_HAS_FALLOFF) != 0u
        && light.map_and_shadow.x >= 0.0;

    var illum_rgb = vec3<f32>(1.0);
    var falloff_rgb = vec3<f32>(0.0);

    if light_type == SWTOR_LIGHT_TYPE_OMNI || light_type == SWTOR_LIGHT_TYPE_DIRECTIONAL {
        // Oriented local-space separable projection: XY maps to `lightIlluminationMap`
        // and Z maps to `lightFalloffMap` with asymmetric rear falloff scaling.
        let half_ext = max(light.extents_rear.xyz, vec3<f32>(0.1));
        let local_x = dot(from_light, light.proj_right_cos_inner.xyz);
        let local_y = dot(from_light, light.proj_up_tan_outer.xyz);
        let local_z = dot(from_light, light.dir_cos_outer.xyz);

        let u_illum = local_x / (2.0 * half_ext.x) + 0.5;
        let v_illum = local_y / (2.0 * half_ext.y) + 0.5;
        let z_raw = local_z / (2.0 * half_ext.z) + 0.5;
        let inv_rear = max(light.extents_rear.w, 0.01);
        let z_rear = 0.5 - (0.5 - z_raw) * inv_rear;
        let u_falloff = select(z_rear, z_raw, z_raw > 0.5);

        if u_illum < 0.0 || u_illum > 1.0
            || v_illum < 0.0 || v_illum > 1.0
            || u_falloff < 0.0 || u_falloff > 1.0
        {
            return swtor_unlit_sample();
        }

        let nx = (u_illum - 0.5) * 2.0;
        let ny = (v_illum - 0.5) * 2.0;
        let nz = (u_falloff - 0.5) * 2.0;

        if has_gobo {
            let atlas_uv = light.gobo_uv_rect.xy
                + vec2<f32>(u_illum, v_illum) * light.gobo_uv_rect.zw;
            illum_rgb = tex_level(gobo_tex, ramp_samp, atlas_uv, 0.0).rgb;
        } else if has_falloff {
            let rf_xy = clamp(1.0 - (nx * nx + ny * ny), 0.0, 1.0);
            illum_rgb = vec3<f32>(rf_xy * rf_xy);
        }

        if has_falloff {
            let u = clamp(u_falloff, 0.0078125, 0.9921875);
            falloff_rgb = tex_level(
                falloff_ramp_tex,
                ramp_samp,
                vec2<f32>(u, light.map_and_shadow.x),
                0.0,
            ).rgb;
        } else if has_gobo {
            let rf_z = clamp(1.0 - nz * nz, 0.0, 1.0);
            falloff_rgb = vec3<f32>(rf_z * rf_z);
        } else {
            let rf = clamp(1.0 - (nx * nx + ny * ny + nz * nz), 0.0, 1.0);
            falloff_rgb = vec3<f32>(rf * rf);
        }
    } else {
        // Spot (`3`) and Projected (`4`): forward projective frustum along `dir`
        // bounded by per-axis half-extents `(half_x, half_y, half_z)`.
        let half_box = max(light.extents_rear.xyz, vec3<f32>(0.1));
        let range = half_box.z;
        let z_proj = dot(from_light, light.dir_cos_outer.xyz);
        if z_proj <= 0.01 || z_proj >= range {
            return swtor_unlit_sample();
        }

        let z_norm = z_proj / range;
        if has_falloff {
            // Falloff curves are centered at `u = 0.5` (origin) to `u = 1.0` (far plane).
            let u_falloff = clamp(0.5 + 0.5 * z_norm, 0.0078125, 0.9921875);
            falloff_rgb = tex_level(
                falloff_ramp_tex,
                ramp_samp,
                vec2<f32>(u_falloff, light.map_and_shadow.x),
                0.0,
            ).rgb;
        } else {
            let rf = clamp(1.0 - z_norm * z_norm, 0.0, 1.0);
            falloff_rgb = vec3<f32>(rf * rf);
        }

        // Preserve authored non-uniform XY frustum aspect ratios (`half_x / half_z`,
        // `half_y / half_z`) while keeping `tan(outer_angle)` for uniform spots.
        let non_uniform_xy = abs(half_box.x - half_box.y) > 0.01 || abs(half_box.x - half_box.z) > 0.01;
        let tan_x = select(light.proj_up_tan_outer.w, half_box.x / range, non_uniform_xy);
        let tan_y = select(light.proj_up_tan_outer.w, half_box.y / range, non_uniform_xy);
        let half_ext_x = max(z_proj * tan_x, 0.01);
        let half_ext_y = max(z_proj * tan_y, 0.01);
        let u_local = dot(from_light, light.proj_right_cos_inner.xyz) / (2.0 * half_ext_x) + 0.5;
        let v_local = dot(from_light, light.proj_up_tan_outer.xyz) / (2.0 * half_ext_y) + 0.5;

        if light_type == SWTOR_LIGHT_TYPE_PROJECTED {
            if u_local < 0.0 || u_local > 1.0 || v_local < 0.0 || v_local > 1.0 {
                return swtor_unlit_sample();
            }
            if has_gobo {
                let atlas_uv = light.gobo_uv_rect.xy
                    + vec2<f32>(u_local, v_local) * light.gobo_uv_rect.zw;
                illum_rgb = tex_level(gobo_tex, ramp_samp, atlas_uv, 0.0).rgb;
            } else {
                let edge = min(min(u_local, 1.0 - u_local), min(v_local, 1.0 - v_local));
                illum_rgb = vec3<f32>(clamp(edge * 8.0, 0.0, 1.0));
            }
        } else if has_gobo {
            if u_local < 0.0 || u_local > 1.0 || v_local < 0.0 || v_local > 1.0 {
                return swtor_unlit_sample();
            }
            let atlas_uv = light.gobo_uv_rect.xy
                + vec2<f32>(u_local, v_local) * light.gobo_uv_rect.zw;
            illum_rgb = tex_level(gobo_tex, ramp_samp, atlas_uv, 0.0).rgb;
        } else {
            let cd = dot(light.dir_cos_outer.xyz, -L);
            let cos_outer = light.dir_cos_outer.w;
            let cos_inner = max(light.proj_right_cos_inner.w, cos_outer + 0.001);
            let cone = clamp((cd - cos_outer) / (cos_inner - cos_outer), 0.0, 1.0);
            if cone <= 0.001 {
                return swtor_unlit_sample();
            }
            illum_rgb = vec3<f32>(cone * cone);
        }
    }

    // The game leaves out a pixel where the picture has almost no green, even
    // when it has red or blue.
    if illum_rgb.g < 0.0078125 {
        return swtor_unlit_sample();
    }
    let atten_rgb = illum_rgb * falloff_rgb;
    if dot(vec3<f32>(1.0), atten_rgb) < 0.0078125 {
        return swtor_unlit_sample();
    }

    var shadow = swtor_no_lamp_shadow();
    // A world surface turned this far away takes nothing from the lamp's shadow.
    // Skin and hair still do.
    let faces = surface_bit == SWTOR_SURFACE_CHARACTER
        || max(dot(normalize(in.N), L), dot(normalize(in.world_normal), L)) > -0.1;
    if faces {
        shadow = swtor_fetch_local_shadow(in, view_z, light, L);
    }
    return SwtorLocalSample(true, L, atten_rgb, shadow);
}

/// The game's `minShadowValue` for one local light: how far its shadows are
/// lifted toward fully lit. The game measures the camera's distance from the
/// light, less the light's reach times the square root of 2, in game units of
/// 10 m. The floor is 0 within 2.5 units (25 m) and rises to 1 at 3 units
/// (30 m), so a lamp's shadows fade out as the camera leaves it behind.
fn swtor_local_min_shadow(light: GpuSwtorLocalLight) -> f32 {
    let cam = view_bindings::view.world_position;
    let reach_m = light.pos_range.w * 1.4142135;
    let d_units = (distance(cam, light.pos_range.xyz) - reach_m) / 10.0;
    return clamp((d_units - 2.5) * 2.0, 0.0, 1.0);
}

/// The ambient occlusion the character shaders use for lamps. It takes the
/// world's curve, not the squared one of their sun light.
fn swtor_character_lamp_ao() -> f32 {
    return swtor_uber_ao(swtor_kept_ssao);
}

/// The brightness factor of a lamp's ramp colour. Ambient occlusion darkens it
/// less where the lamp's light arrives. With `ao` at 1 it is 1.05.
fn swtor_lamp_ao_brightness(shadow: f32, ao: f32) -> f32 {
    return (clamp(shadow - 0.15, 0.0, 1.0) * (1.0 - ao) + ao) * (1.0 + 0.05 * ao);
}

/// Evaluates one SWTOR additive `Uber` local light pass (`Uber.hlsl`). `ao` is
/// the ambient occlusion, already on the curve the surface's shader uses. With
/// `ao` at 1 this is the variant without ambient occlusion.
fn swtor_uber_local_light(
    N: vec3<f32>,
    V: vec3<f32>,
    L: vec3<f32>,
    atten_rgb: vec3<f32>,
    shadow: SwtorLampShadow,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    light: GpuSwtorLocalLight,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    ao: f32,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let ndotl = dot(N, L);
    let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    let shadow_term = swtor_lamp_shadow_term(shadow, term, 0.4);

    let lamp_ramp = swtor_sample_local_ramp(light, ndotl, shadow_term * ao, falloff_ramp_tex, ramp_samp);
    let wrap_back = clamp(clamp(0.25 - ndotl, 0.0, 1.0) + shadow_term, 0.0, 1.0) * 0.45;
    let light_boost = 0.5 + shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + wrap_back;
    let eff_light = lamp_ramp * (swtor_lamp_ao_brightness(shadow_term, ao) * light_boost) * light.color_intensity.rgb * atten_rgb;

    if dot(vec3<f32>(1.0), eff_light) < 0.0078125 {
        return vec3<f32>(0.0);
    }

    var spec = vec3<f32>(0.0);
    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_SPECULAR) != 0u {
        let spec_shadow = clamp(shadow_term * 2.0 + 0.3333, 0.0, 1.0) * ao;
        let R = reflect(-L, N);
        let rdotv = clamp(dot(R, V), 0.0, 1.0);
        let spec_power = min(gloss.a * spec_power_scale + 1.0, swtor_local_max_spec_power);
        let spec_term = pow(rdotv, spec_power);
        spec = eff_light * (spec_shadow * gloss.rgb) * spec_term;
    }

    var lit = diffuse_srgb * eff_light + spec;

    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_REFLECT) != 0u {
        let ndotv = dot(N, V);
        let rim_gloss = clamp(dot(gloss.rgb, vec3<f32>(0.5)), 0.0, 1.0) * 0.6 + 0.15;
        let rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0);
        let rim_fresnel = clamp((0.5 - abs(ndotv)) * 2.5, 0.0, 1.0);
        let rim_factor = select(0.0, ao * ao * rim_fresnel * rim_gloss * rim_up, abs(ndotv) <= 1.0);
        lit = mix(lit, eff_light * 1.5, rim_factor);
    }

    if apply_contrast_gamma {
        let gamma = 1.08 - 0.13 * (ndotl * shadow_term);
        lit = pow(max(lit, vec3<f32>(1e-5)), vec3<f32>(gamma));
    }

    return lit;
}

/// Evaluates one active SWTOR-native local light for `Uber` / world surfaces.
/// `ao` is the raw ambient occlusion for the `Uber` shaders and the curved one
/// for `Creature`. It is 1 for the shaders that read none in their lamp pass,
/// which are glass, ice and terrain.
fn swtor_eval_uber_local_light_one(
    in: PbrInput,
    N: vec3<f32>,
    geom_N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    view_z: f32,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    surface_bit: u32,
    ao: f32,
    light: GpuSwtorLocalLight,
    gobo_tex: SwtorTexture,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let s = swtor_sample_local_light(in, view_z, light, surface_bit, gobo_tex, falloff_ramp_tex, ramp_samp);
    if !s.valid {
        return vec3<f32>(0.0);
    }
    let eff_N = select(geom_N, N, (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_BUMP) != 0u);
    return swtor_uber_local_light(
        eff_N, V, s.L, s.atten_rgb, s.shadow, diffuse_srgb, gloss, light,
        spec_power_scale, apply_contrast_gamma, ao, falloff_ramp_tex, ramp_samp,
    );
}

/// Evaluates one diffuse-only SWTOR-native local light pass (used by foliage
/// and grass shaders, which omit Phong specular and stylized rim light).
fn swtor_eval_diffuse_local_light_one(
    in: PbrInput,
    N: vec3<f32>,
    geom_N: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    view_z: f32,
    apply_contrast_gamma: bool,
    surface_bit: u32,
    light: GpuSwtorLocalLight,
    gobo_tex: SwtorTexture,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let s = swtor_sample_local_light(in, view_z, light, surface_bit, gobo_tex, falloff_ramp_tex, ramp_samp);
    if !s.valid {
        return vec3<f32>(0.0);
    }
    let eff_N = select(geom_N, N, (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_BUMP) != 0u);
    let ndotl = dot(eff_N, s.L);
    let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    // Plants do not count `term` twice, unlike the other surfaces. A leaf whose
    // unbumped normal is turned well away from the lamp is dark all the same.
    var shadow_term = term;
    if s.shadow.sampled {
        shadow_term = select(
            term * mix(s.shadow.lifted, 1.0, s.shadow.visible),
            0.0,
            s.shadow.facing + 0.4 <= 0.0,
        );
    }

    let lamp_ramp = swtor_sample_local_ramp(light, ndotl, shadow_term, falloff_ramp_tex, ramp_samp);
    let wrap_back = clamp(clamp(0.25 - ndotl, 0.0, 1.0) + shadow_term, 0.0, 1.0) * 0.45;
    let light_boost = 0.5 + shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + wrap_back;
    let eff_light = lamp_ramp * (1.05 * light_boost) * light.color_intensity.rgb * s.atten_rgb;

    if dot(vec3<f32>(1.0), eff_light) < 0.0078125 {
        return vec3<f32>(0.0);
    }

    var lit = diffuse_srgb * eff_light;
    if apply_contrast_gamma {
        let gamma = 1.08 - 0.13 * (ndotl * shadow_term);
        lit = pow(max(lit, vec3<f32>(1e-5)), vec3<f32>(gamma));
    }
    return lit;
}

/// Evaluates one SWTOR `SkinB` local light pass (`SkinB.hlsl`).
fn swtor_skin_local_light(
    N: vec3<f32>,
    geom_N: vec3<f32>,
    V: vec3<f32>,
    L: vec3<f32>,
    atten_rgb: vec3<f32>,
    shadow: SwtorLampShadow,
    skin_diffuse: vec3<f32>,
    base_diffuse: vec3<f32>,
    diffuse_alpha: f32,
    flush_srgb: vec3<f32>,
    flush_mod: vec3<f32>,
    flesh_brightness: f32,
    gloss: vec4<f32>,
    light: GpuSwtorLocalLight,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let ao = swtor_character_lamp_ao();
    let ndotl_raw = dot(N, L);
    let geom_raw = dot(geom_N, L);
    let ndotl = mix(ndotl_raw, ndotl_raw * 0.5 + 0.5, 0.25);
    let geom_ndotl = mix(geom_raw, geom_raw * 0.5 + 0.5, 0.25);
    let term = clamp((ndotl + 0.25) * 6.0, 0.0, 1.0);
    let shadow_raw = swtor_lamp_shadow_term(shadow, term, 0.55);
    let shadow_term = clamp(shadow_raw + 0.15, 0.0, 1.0);

    let ndotl_s = clamp(ndotl * 0.9477 + 0.0523, 0.0, 1.0);
    let geom_s = clamp(geom_ndotl * 0.865 + 0.135, 0.0, 1.0);
    let scatter_r = mix(ndotl_s, geom_s, 0.54);
    let scatter_gb = min(mix(ndotl_s, geom_s, 0.21), scatter_r + 0.03);
    let scatter_t = clamp(ndotl_raw + 0.85, 0.0, 1.0);
    let u_r = mix(ndotl, scatter_r, scatter_t);
    let u_gb = mix(ndotl, scatter_gb, scatter_t);
    let ramp_r = swtor_sample_local_ramp(light, u_r, shadow_term * ao, falloff_ramp_tex, ramp_samp).r;
    let ramp_gb = swtor_sample_local_ramp(light, u_gb, shadow_term * ao, falloff_ramp_tex, ramp_samp).gb;
    let wrap_back_r = clamp(clamp(0.25 - u_r, 0.0, 1.0) + shadow_term, 0.0, 1.0) * 0.2;
    let wrap_back_gb = clamp(clamp(0.25 - u_gb, 0.0, 1.0) + shadow_term, 0.0, 1.0) * 0.2;
    let boost_r = 0.75 + shadow_term * 0.10 * clamp(u_r, 0.0, 1.0) + wrap_back_r;
    let boost_gb = 0.75 + shadow_term * 0.10 * clamp(u_gb, 0.0, 1.0) + wrap_back_gb;
    var ramp_rgb = vec3<f32>(ramp_r * boost_r, ramp_gb.x * boost_gb, ramp_gb.y * boost_gb)
        * swtor_lamp_ao_brightness(shadow_term, ao);

    let wrap_u = mix(ndotl, ndotl_raw * 0.5 - 0.5, 0.35);
    let wrap_ramp = swtor_sample_local_ramp(light, wrap_u, 0.0, falloff_ramp_tex, ramp_samp)
        * (0.75 + clamp(0.25 - wrap_u, 0.0, 1.0) * 0.2)
        * (ao * (1.0 + 0.05 * ao));
    let wrap_weight = clamp(-0.75 * ndotl_raw, 0.0, 1.0);
    ramp_rgb = mix(ramp_rgb, wrap_ramp, wrap_weight);

    let eff_light = ramp_rgb * light.color_intensity.rgb * atten_rgb;
    if dot(vec3<f32>(1.0), eff_light) < 0.0078125 {
        return vec3<f32>(0.0);
    }

    var spec = vec3<f32>(0.0);
    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_SPECULAR) != 0u {
        let spec_shadow = clamp(shadow_raw * 2.0 + 0.333, 0.0, 1.0) * ao;
        let R = reflect(-L, N);
        let rdotv = clamp(dot(R, V), 0.0, 1.0);
        let spec_power = min(gloss.a * 64.0 + 1.0, swtor_local_max_spec_power);
        let spec_term = pow(rdotv, spec_power);
        spec = (spec_shadow * gloss.rgb) * spec_term * clamp(ndotl * 6.0, 0.0, 1.0);
    }

    let ndotv = dot(N, V);
    let flesh_velvet = clamp((geom_s - 0.27) * 3.0, 0.0, 1.0) * flesh_brightness;
    let surface_col = skin_diffuse + spec * flush_mod + base_diffuse * flush_srgb * flesh_velvet;
    var lit = clamp(surface_col * eff_light, vec3<f32>(0.0), vec3<f32>(1.0));

    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_REFLECT) != 0u {
        let gloss_sum = clamp(dot(gloss.rgb, vec3<f32>(1.0)), 0.0, 0.35);
        let rim_up = clamp(N.y + 1.0, 0.0, 1.0);
        let rim_fresnel = clamp((clamp(1.0 - ndotv, 0.0, 1.0) - 0.35) * 1.90476, 0.0, 1.0) * diffuse_alpha;
        let rim_factor = clamp(ao * ao * (0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel, 0.0, 1.0);
        lit = mix(lit, eff_light * 1.5, rim_factor);
    }
    return lit;
}

/// Evaluates one active SWTOR-native local light for `SkinB` characters.
fn swtor_eval_skin_local_light_one(
    in: PbrInput,
    N: vec3<f32>,
    geom_N: vec3<f32>,
    V: vec3<f32>,
    skin_diffuse: vec3<f32>,
    base_diffuse: vec3<f32>,
    flush_srgb: vec3<f32>,
    flush_mod: vec3<f32>,
    flesh_brightness: f32,
    gloss: vec4<f32>,
    view_z: f32,
    light: GpuSwtorLocalLight,
    gobo_tex: SwtorTexture,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let s = swtor_sample_local_light(
        in, view_z, light, SWTOR_SURFACE_CHARACTER, gobo_tex, falloff_ramp_tex, ramp_samp,
    );
    if !s.valid {
        return vec3<f32>(0.0);
    }
    let eff_N = select(geom_N, N, (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_BUMP) != 0u);
    return swtor_skin_local_light(
        eff_N, geom_N, V, s.L, s.atten_rgb, s.shadow, skin_diffuse, base_diffuse,
        in.material.base_color.a, flush_srgb, flush_mod, flesh_brightness, gloss,
        light, falloff_ramp_tex, ramp_samp,
    );
}

/// Evaluates one active SWTOR-native local light for `HairC` characters
/// matching `HairC.hlsl`.
fn swtor_eval_hair_local_light_one(
    in: PbrInput,
    N: vec3<f32>,
    geom_N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    hair_tint: vec3<f32>,
    gloss: vec4<f32>,
    palette_mask_b: f32,
    has_dir_map: bool,
    dir_tex: SwtorTexture,
    dir_samp: SwtorSampler,
    view_z: f32,
    light: GpuSwtorLocalLight,
    gobo_tex: SwtorTexture,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let s = swtor_sample_local_light(
        in, view_z, light, SWTOR_SURFACE_CHARACTER, gobo_tex, falloff_ramp_tex, ramp_samp,
    );
    if !s.valid {
        return vec3<f32>(0.0);
    }
    let eff_N = select(geom_N, N, (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_BUMP) != 0u);
    let ao = swtor_character_lamp_ao();
    let ndotl_raw = dot(eff_N, s.L);
    let ndotv = dot(eff_N, V);
    let back_t = clamp(-ndotl_raw, 0.0, 1.0) * 0.5;
    let ndotl = mix((0.5 - 0.5 * ndotl_raw) * 0.65 + ndotl_raw, ndotl_raw, back_t);
    let term = clamp((ndotl + 0.5) * 6.0, 0.0, 1.0);
    let shadow_term = swtor_lamp_shadow_term(s.shadow, term, 0.8);

    let ramp_col = swtor_sample_local_ramp(light, ndotl, shadow_term * ao, falloff_ramp_tex, ramp_samp)
        * swtor_lamp_ao_brightness(shadow_term, ao);
    let wrap_back = clamp(clamp(0.25 - ndotl, 0.0, 1.0) + shadow_term, 0.0, 1.0) * 0.45;
    let light_boost = 0.5 + shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + wrap_back;
    let eff_light = ramp_col * light_boost * light.color_intensity.rgb * s.atten_rgb;
    if dot(vec3<f32>(1.0), eff_light) < 0.0078125 {
        return vec3<f32>(0.0);
    }

    var spec_total = vec3<f32>(0.0);
    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_SPECULAR) != 0u {
        var aniso_spec = vec3<f32>(0.0);
        if has_dir_map {
            let dir_lut = tex_level(
                dir_tex,
                dir_samp,
                vec2<f32>(clamp(ndotl, 0.0, 1.0), clamp(ndotv, 0.0, 1.0)),
                0.0,
            ).rgb;
            let dir_hi = clamp(
                clamp(dir_lut * dir_lut - vec3<f32>(0.025), vec3<f32>(0.0), vec3<f32>(1.0)) * 2.0,
                vec3<f32>(0.0),
                vec3<f32>(1.0),
            );
            let dir_soft = clamp((hair_tint + gloss.rgb) * dir_lut * 0.3333, vec3<f32>(0.0), vec3<f32>(1.0));
            aniso_spec = dir_hi * gloss.rgb + dir_soft;
        }
        // Ambient occlusion dims this highlight and not the anisotropic one.
        let spec_shadow = clamp(shadow_term * 2.0 + 0.333, 0.0, 1.0) * ao;
        let R = reflect(-s.L, eff_N);
        let rdotv = clamp(dot(R, V), 0.0, 1.0);
        let spec_power = min(gloss.a * 64.0 + 1.0, swtor_local_max_spec_power);
        let spec_term = pow(rdotv, spec_power);
        let phong_spec = (spec_shadow * gloss.rgb * hair_tint) * spec_term * clamp(ndotl * 6.0, 0.0, 1.0);
        let aniso_w = select(0.0, palette_mask_b, has_dir_map);
        spec_total = mix(phong_spec, aniso_spec, aniso_w);
    }

    var base_col = clamp(eff_light * diffuse_srgb, vec3<f32>(0.0), vec3<f32>(1.0));
    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_REFLECT) != 0u {
        let rim_color = eff_light * (vec3<f32>(0.75) + hair_tint * 0.5) * 1.5;
        let gloss_sum = clamp(dot(gloss.rgb * gloss.a, vec3<f32>(1.0)), 0.0, 0.35);
        let rim_up = clamp(eff_N.y + 1.0, 0.0, 1.0);
        let rim_fresnel = clamp((clamp(1.0 - ndotv, 0.0, 1.0) - 0.1) * 1.2903226, 0.0, 1.0);
        let rim_factor = clamp(ao * ao * (0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel, 0.0, 1.0);
        base_col = mix(base_col, rim_color, rim_factor);
    }
    return base_col + spec_total * eff_light;
}

/// Evaluates one active SWTOR-native local light for `Garment` characters
/// matching `Garment.hlsl`.
fn swtor_eval_garment_local_light_one(
    in: PbrInput,
    N: vec3<f32>,
    geom_N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    metallic: f32,
    view_z: f32,
    light: GpuSwtorLocalLight,
    gobo_tex: SwtorTexture,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let s = swtor_sample_local_light(
        in, view_z, light, SWTOR_SURFACE_CHARACTER, gobo_tex, falloff_ramp_tex, ramp_samp,
    );
    if !s.valid {
        return vec3<f32>(0.0);
    }
    let gloss_diff_att = 1.0 - clamp(dot(gloss.rgb, vec3<f32>(1.0)) * 0.5, 0.0, 1.0) * 0.25;
    let eff_N = select(geom_N, N, (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_BUMP) != 0u);
    let ao = swtor_character_lamp_ao();
    let ndotl = dot(eff_N, s.L);
    let ndotv = dot(eff_N, V);
    let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    let shadow_term = swtor_lamp_shadow_term(s.shadow, term, 0.4);

    let h_fwd_raw = s.L + V;
    let h_fwd = h_fwd_raw * inverseSqrt(max(dot(h_fwd_raw, h_fwd_raw), 1e-6));
    let sheen_fwd = clamp(pow(abs(dot(eff_N, h_fwd)), 7.0), 0.0, 1.0) * clamp(ndotl * 4.0, 0.0, 1.0);
    let h_back_raw = V - s.L;
    let h_back = h_back_raw * inverseSqrt(max(dot(h_back_raw, h_back_raw), 1e-6));
    let sheen_back = clamp(pow(abs(dot(eff_N, h_back)), 7.0), 0.0, 1.0) * clamp(-ndotl * 4.0, 0.0, 1.0);
    let sheen_t = clamp((ndotl + 0.125) * 4.0, 0.0, 1.0);
    let sheen_combined = mix(sheen_back, sheen_fwd, sheen_t);

    let gloss_sum = clamp(dot(gloss.rgb, vec3<f32>(1.0)), 0.0, 0.35);
    let rim_up = clamp(eff_N.y + 1.0, 0.0, 1.0);
    let rim_fresnel = clamp((clamp(1.0 - ndotv, 0.0, 1.0) - 0.25) * 1.6, 0.0, 1.0);
    let rim_base = clamp(ao * ao * (0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel, 0.0, 1.0);

    let rim_inv = max(1.0 - 1.5 * rim_base, 0.0);
    let diff_dark = mix(1.0, rim_inv * rim_inv, clamp((metallic - 0.333) * 2.0, 0.0, 1.0));
    let metal_eff = metallic * max(1.0 - 2.0 * rim_base, 0.0);

    let sc = clamp(sheen_combined, 0.0, 1.0);
    let band1 = clamp((metal_eff - 0.333) * 3.0, 0.0, 1.0);
    let band2 = clamp((metal_eff - 0.666) * 3.0, 0.0, 1.0);
    let ramp_u = mix(mix(ndotl, sheen_combined, band1), sheen_combined, band2);
    let lit_mod = mix(mix(1.0, mix(0.85, 1.0, sc), band1), mix(0.5, 1.0, sc), band2);
    let dark_mod = mix(mix(1.0, 0.85, band1), 0.5, band2);
    let sheen_mod = mix(dark_mod, lit_mod, clamp(ndotl * 2.0, 0.0, 1.0));

    let ramp_col = swtor_sample_local_ramp(light, ramp_u, shadow_term * ao, falloff_ramp_tex, ramp_samp)
        * swtor_lamp_ao_brightness(shadow_term, ao);
    let wrap_back = clamp(clamp(0.25 - ndotl, 0.0, 1.0) + shadow_term, 0.0, 1.0) * 0.45;
    let light_boost = 0.5 + shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + wrap_back;
    let eff_light = ramp_col * (light_boost * sheen_mod) * light.color_intensity.rgb * s.atten_rgb;
    if dot(vec3<f32>(1.0), eff_light) < 0.0078125 {
        return vec3<f32>(0.0);
    }

    var spec = vec3<f32>(0.0);
    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_SPECULAR) != 0u {
        let spec_shadow = clamp(shadow_term * 2.0 + 0.333, 0.0, 1.0) * ao;
        let R = reflect(-s.L, eff_N);
        let rdotv = clamp(dot(R, V), 0.0, 1.0);
        let spec_power = min(gloss.a * 64.0 + 1.0, swtor_local_max_spec_power);
        let spec_term = pow(rdotv, spec_power);
        spec = (spec_shadow * gloss.rgb) * spec_term * clamp(ndotl * 6.0, 0.0, 1.0);
    }

    var lit = clamp(eff_light * (diffuse_srgb * diff_dark * gloss_diff_att + spec), vec3<f32>(0.0), vec3<f32>(1.0));
    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_REFLECT) != 0u {
        lit = mix(lit, eff_light * 1.5, rim_base);
    }
    return lit;
}

/// Evaluates one active SWTOR-native local light for `Eye` characters matching
/// `Eye.hlsl`.
fn swtor_eval_eye_local_light_one(
    in: PbrInput,
    N_fwd: vec3<f32>,
    N_inv: vec3<f32>,
    geom_N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    gloss_rgb: vec3<f32>,
    iris_mask: f32,
    view_z: f32,
    light: GpuSwtorLocalLight,
    gobo_tex: SwtorTexture,
    falloff_ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let s = swtor_sample_local_light(
        in, view_z, light, SWTOR_SURFACE_CHARACTER, gobo_tex, falloff_ramp_tex, ramp_samp,
    );
    if !s.valid {
        return vec3<f32>(0.0);
    }
    let use_bump = (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_BUMP) != 0u;
    let eff_fwd = select(geom_N, N_fwd, use_bump);
    let eff_inv = select(geom_N, N_inv, use_bump);

    let ndotl_fwd_raw = dot(eff_fwd, s.L);
    let ndotl_inv_raw = dot(eff_inv, s.L);
    let ndotl_fwd_half = ndotl_fwd_raw * 0.5 + 0.5;
    let ndotl_fwd = mix(ndotl_fwd_raw, ndotl_fwd_half, 0.35);
    let ndotl_inv = mix(ndotl_inv_raw, ndotl_inv_raw * 0.5 + 0.5, 0.35);
    let term = clamp((ndotl_inv + 0.1) * 6.0, 0.0, 1.0);
    let shadow_term = swtor_lamp_shadow_term(s.shadow, term, 0.4);

    let ramp_col = swtor_sample_local_ramp(light, ndotl_inv, shadow_term, falloff_ramp_tex, ramp_samp);
    let eff_light = ramp_col * light.color_intensity.rgb * s.atten_rgb;
    if dot(vec3<f32>(1.0), eff_light) < 0.0078125 {
        return vec3<f32>(0.0);
    }

    var spec = vec3<f32>(0.0);
    if (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_SPECULAR) != 0u {
        let R_iris = reflect(-eff_fwd, eff_inv);
        let iris_spec = diffuse_srgb * gloss_rgb * 1.2 * (iris_mask * 2.5 + 0.5)
            * pow(clamp(dot(R_iris, V), 0.0, 1.0), 9.0)
            * clamp(ndotl_fwd * 6.0, 0.0, 1.0);
        let L_cornea = normalize(V * 0.6 + s.L * vec3<f32>(0.4, 0.2, 0.4));
        let R_cornea = reflect(-L_cornea, eff_fwd);
        let cornea_gate = clamp(mix(ndotl_fwd, ndotl_fwd_half, 0.5) * 6.0, 0.0, 1.0);
        let cornea_glint = pow(clamp(dot(R_cornea, V), 0.0, 1.0), 25.0)
            * (iris_mask * 1.1)
            * cornea_gate;
        spec = iris_spec + vec3<f32>(cornea_glint);
    }

    return eff_light * (diffuse_srgb + spec);
}

// ---------------------------------------------------------------------------
// Per-material alpha-channel bloom mask (`oC0.w`) and clip-space fog
// ---------------------------------------------------------------------------

/// Computes SWTOR's per-material specular bloom contribution:
/// `max(0.0, dot(vec3(0.333333), light * gloss_rgb) * (shadow * spec_term - bloomParams1.z) * bloomParams1.w)`.
/// The game's character shaders take the gloss colour alone, so they pass a
/// `light` of 1. The bloom pass multiplies this mask by the lit colour. Only
/// `UberHueable` weighs the gloss by the light, as the world's shaders do.
/// The `MINSPEC` tier writes no specular bloom.
fn swtor_spec_bloom(
    light: vec3<f32>,
    gloss_rgb: vec3<f32>,
    shadow: f32,
    spec_term: f32,
    bloom_params_zw: vec2<f32>,
) -> f32 {
#ifdef MINSPEC
    return 0.0;
#else
    let spec_lum = dot(vec3<f32>(0.333333, 0.333333, 0.333333), light * gloss_rgb);
    return max(0.0, spec_lum * (shadow * spec_term - bloom_params_zw.x) * bloom_params_zw.y);
#endif
}

/// Computes SWTOR's per-material render-target alpha bloom mask (`oC0.w`):
/// `alphaAsBloomAmount.y * min(opacity, DiffuseTextureAlphaMax)
///  + (spec_bloom + bloomParams.x * emissive_bloom) * alphaAsBloomAmount.x`.
///
/// For alpha-blended materials (`AlphaMode::Blend`, etc.), preserves `opacity`
/// so hardware alpha blending remains intact. A character preview has no
/// bloom pass, and the HUD draws its picture over a window: there the alpha of
/// a solid surface is its coverage.
fn swtor_output_bloom_alpha(
    material_flags: u32,
    opacity: f32,
    spec_bloom: f32,
    emissive_bloom: f32,
    lighting: SwtorTexture,
    alpha_as_bloom_amount: vec2<f32>,
    diffuse_alpha_max: f32,
) -> f32 {
    // Bevy `STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS` = 0b111 << 29:
    // 0 = Opaque, 1 = Mask, >= 2 = Blend / Premultiplied / Add / Multiply.
    let alpha_mode_bits = (material_flags >> 29u) & 7u;
    if alpha_mode_bits >= 2u {
        return opacity;
    }
    if swtor_preview_view() {
        return 1.0;
    }
    let mask = alpha_as_bloom_amount.y * min(opacity, diffuse_alpha_max)
        + (spec_bloom + swtor_read_bloom_params(lighting).x * emissive_bloom) * alpha_as_bloom_amount.x;
    return clamp(mask, 0.0, 1.0);
}

/// Applies SWTOR's two-color distance fog using full-precision `f32` fog
/// numbers and clip-space distance `length(clip_pos.xyz)`. When
/// `apply_sky_fog` is true (`Uber` world geometry), blends toward
/// `FogColorSky` and multiplies the amount by that colour's own factor;
/// character shaders pass `false`.
fn swtor_apply_fog_ex(
    lit_srgb: vec3<f32>,
    world_pos: vec3<f32>,
    lighting: SwtorTexture,
    apply_sky_fog: bool,
) -> vec4<f32> {
    let flags_and_sky_boost = swtor_room_field(lighting, ROOM_FLAGS_AND_SKY_BOOST);
    if flags_and_sky_boost.y < 0.5 {
        return vec4<f32>(lit_srgb, 0.0);
    }
    let fog_distances = swtor_room_field(lighting, ROOM_FOG_DISTANCES);
    let fog_near_min = swtor_room_field(lighting, ROOM_FOG_NEAR_MIN);
    let fog_far_max = swtor_room_field(lighting, ROOM_FOG_FAR_MAX);

    let cam_pos = view_bindings::view.world_position;
    let delta = world_pos - cam_pos;
    let view_dist = length(delta);
    let dist = swtor_clip_fog_distance(world_pos);

    let fog_start = max(fog_distances.x, 1.0);
    let fog_ramp = max(fog_distances.y, 1.0);
    let fog_min = fog_near_min.w;
    let fog_max = fog_far_max.w;
    let fog_span = max(fog_max - fog_min, 0.0);

    var fog_amt = clamp(dist / fog_start, 0.0, 1.0) * fog_min
        + clamp((dist - fog_start) / fog_ramp, 0.0, 1.0) * fog_span;

    let is_two_color = flags_and_sky_boost.z > 0.5;
    let colors_start = fog_distances.z;
    let colors_end = max(fog_distances.w, colors_start + 1.0);
    let color_t = clamp((dist - colors_start) / (colors_end - colors_start), 0.0, 1.0);
    var fog_col = select(
        fog_near_min.rgb,
        mix(fog_near_min.rgb, fog_far_max.rgb, color_t),
        is_two_color,
    );

    if is_two_color && apply_sky_fog {
        // A factor of 1 changes nothing, and a smaller one thins the fog.
        let sky_factor = flags_and_sky_boost.w;
        let sky_t = clamp(((world_pos.y - cam_pos.y) * 1.75) / max(view_dist, 0.001), 0.0, 1.0);
        fog_col = mix(fog_col, swtor_room_field(lighting, ROOM_FOG_SKY).rgb, sky_t);
        fog_amt = fog_amt * (1.0 + sky_t * (sky_factor - 1.0));
    }

    let clamped_amt = clamp(fog_amt, 0.0, 1.0);
    return vec4<f32>(mix(lit_srgb, fog_col, clamped_amt), clamped_amt);
}

/// Applies SWTOR's two-color sky-elevation distance fog (`Uber` world geometry).
fn swtor_apply_fog(
    lit_srgb: vec3<f32>,
    world_pos: vec3<f32>,
    lighting: SwtorTexture,
) -> vec4<f32> {
    return swtor_apply_fog_ex(lit_srgb, world_pos, lighting, true);
}

/// Applies SWTOR's two-color distance fog for characters without `FogColorSky`
/// elevation blending or its factor.
fn swtor_apply_character_fog(
    lit_srgb: vec3<f32>,
    world_pos: vec3<f32>,
    lighting: SwtorTexture,
) -> vec4<f32> {
    return swtor_apply_fog_ex(lit_srgb, world_pos, lighting, false);
}

/// Evaluates an 8x8 ordered screen-space dither threshold in `[0, 1)` for
/// character `*_fade` player-dissolve testing (`oneMinusDissolveFadeFactor`).
fn swtor_player_dissolve_threshold(frag_coord: vec2<f32>) -> f32 {
    let px = u32(frag_coord.x) & 7u;
    let py = u32(frag_coord.y) & 7u;
    let x0 = px & 1u;
    let y0 = py & 1u;
    let x1 = (px >> 1u) & 1u;
    let y1 = (py >> 1u) & 1u;
    let x2 = (px >> 2u) & 1u;
    let y2 = (py >> 2u) & 1u;
    let b0 = ((x0 ^ y0) << 1u) | y0;
    let b1 = ((x1 ^ y1) << 1u) | y1;
    let b2 = ((x2 ^ y2) << 1u) | y2;
    let index = (b0 << 4u) | (b1 << 2u) | b2;
    return (f32(index) + 0.5) / 64.0;
}

/// Returns true when a fragment should be discarded by the character `*_fade`
/// screen-space player-dissolve pass.
fn swtor_player_dissolve_should_discard(frag_coord: vec2<f32>, dissolve_factor: f32) -> bool {
    if dissolve_factor <= 0.001 {
        return false;
    }
    if dissolve_factor >= 0.999 {
        return true;
    }
    return swtor_player_dissolve_threshold(frag_coord) < dissolve_factor;
}

/// Evaluates the soft grazing-angle velvet scatter contribution for character
/// materials compiled with `#usesFur` (`UsesFur`).
fn swtor_fur_sheen(N: vec3<f32>, V: vec3<f32>, ndotl: f32, diffuse_srgb: vec3<f32>) -> vec3<f32> {
    let ndotv = clamp(abs(dot(N, V)), 0.0, 1.0);
    let grazing = pow(1.0 - ndotv, 2.5);
    let wrap_light = 0.35 + 0.65 * clamp(ndotl * 0.5 + 0.5, 0.0, 1.0);
    return diffuse_srgb * (grazing * wrap_light * 0.45);
}
