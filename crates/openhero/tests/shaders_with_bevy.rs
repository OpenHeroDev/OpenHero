//! Builds the game's shaders together with Bevy's own files.
//!
//! The other shader tests put short stand-ins in the place of Bevy's files.
//! They cannot notice a mistake in `third_party/bevy_pbr`, or a name that only
//! a stand-in has. The tests here take the files that the game takes. They need
//! no graphics card.

use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use bevy::asset::AssetId;
use bevy::asset::uuid::Uuid;
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::render_resource::DownlevelFlags;
use bevy::render::settings::{RenderCreation, WgpuFeatures, WgpuSettings};
use bevy::shader::{
    Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal, ShaderImport,
    ValidateShader,
};

/// The graphics cards that get shaders of their own.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Card {
    /// Materials share their bind groups, and a group of pixels does its work
    /// for one material at a time. This is the Steam Deck.
    OneAtATime,
    /// Materials share their bind groups.
    Shared,
    /// Each material has a bind group of its own, and the lamps come from an
    /// image.
    Separate,
}

impl Card {
    const ALL: [Card; 3] = [Card::OneAtATime, Card::Shared, Card::Separate];

    fn settings(self) -> &'static [&'static str] {
        match self {
            Card::OneAtATime => &[
                "BINDLESS",
                "ONE_AT_A_TIME",
                "SURFACE_LAMPS_ARE_USABLE",
                "MULTIPLE_LIGHT_PROBES_IN_ARRAY",
                "MULTIPLE_LIGHTMAPS_IN_ARRAY",
                "IRRADIANCE_VOLUMES_ARE_USABLE",
            ],
            Card::Shared => &[
                "BINDLESS",
                "SURFACE_LAMPS_ARE_USABLE",
                "MULTIPLE_LIGHT_PROBES_IN_ARRAY",
                "MULTIPLE_LIGHTMAPS_IN_ARRAY",
                "IRRADIANCE_VOLUMES_ARE_USABLE",
            ],
            Card::Separate => &[],
        }
    }

    /// How many storage buffers a shader can use.
    fn storage_buffers(self) -> u32 {
        match self {
            Card::OneAtATime | Card::Shared => 16,
            Card::Separate => 4,
        }
    }
}

/// What Bevy tells every shader of the main pass in the game.
const MAIN_PASS: &[&str] = &[
    "MESH_PIPELINE",
    "VERTEX_OUTPUT_INSTANCE_INDEX",
    "VERTEX_POSITIONS",
    "VERTEX_NORMALS",
    "VERTEX_UVS",
    "VERTEX_UVS_A",
    "VERTEX_TANGENTS",
    "SCREEN_SPACE_AMBIENT_OCCLUSION",
    "DEPTH_PREPASS",
    "VIEW_PROJECTION_PERSPECTIVE",
    "TONEMAP_IN_SHADER",
    "TONEMAP_METHOD_NONE",
    "DEBAND_DITHER",
    "SHADOW_FILTER_METHOD_GAUSSIAN",
    "STANDARD_MATERIAL_NORMAL_MAP",
];

/// What Bevy tells a shader of the early pass. A shadow map adds
/// `SHADOW_MAP_PASS`.
const EARLY_PASS: &[&str] = &[
    "PREPASS_PIPELINE",
    "VERTEX_OUTPUT_INSTANCE_INDEX",
    "DEPTH_PREPASS",
    "VERTEX_POSITIONS",
    "VERTEX_UVS",
    "VERTEX_UVS_A",
    "STANDARD_MATERIAL_NORMAL_MAP",
];

/// Each shader of the main pass, with the settings of its own that change the
/// most of it. The first part of a name is the crate.
const MAIN_PASS_SHADERS: &[(&str, &[&[&str]])] = &[
    (
        "viewer/uber",
        &[
            &[],
            &["SWTOR_WORLD_ENVMAP"],
            &["UBER_SCROLLING"],
            &["UBER_ROCK", "MAY_DISCARD"],
            &["UBER_ENV_BLEND"],
            &["MINSPEC"],
        ],
    ),
    ("viewer/skin", &[&["USE_PALETTE"], &["MINSPEC"]]),
    ("viewer/garment", &[&["USE_PALETTE"], &["MINSPEC"]]),
    (
        "viewer/garment_scrolling",
        &[&["USE_PALETTE"], &["MINSPEC"]],
    ),
    (
        "viewer/hair",
        &[&["MAY_DISCARD", "USE_PALETTE"], &["MINSPEC"]],
    ),
    ("viewer/eye", &[&[], &["MINSPEC"]]),
    (
        "viewer/creature",
        &[&[], &["SWTOR_WORLD_ENVMAP"], &["MINSPEC"]],
    ),
    ("viewer/uber_hueable", &[&[], &["SWTOR_WORLD_ENVMAP"]]),
    (
        "viewer/atlas_char",
        &[
            &["ATLAS_BODY", "USE_ENVMAP"],
            &["ATLAS_BODY", "USES_FUR"],
            &["ATLAS_HEAD", "USE_ENVMAP"],
            &["HQ_CHAR", "USE_ENVMAP"],
        ],
    ),
    (
        "viewer/vegetation",
        &[
            &["MAY_DISCARD"],
            &["VEGETATION_DEPTH_DRAWN", "VEGETATION_SWAY"],
        ],
    ),
    ("viewer/vegetation_vertex", &[&[], &["VEGETATION_SWAY"]]),
    ("viewer/grass", &[&[], &["GRASS_DEPTH_DRAWN"]]),
    ("viewer/glass", &[&[]]),
    ("viewer/ice", &[&[]]),
    ("viewer/terrain_splat", &[&[]]),
    ("viewer/terrain_hms", &[&[]]),
    ("viewer/water", &[&[]]),
    ("viewer/waterfall", &[&[]]),
    ("viewer/flat", &[&[]]),
    ("viewer/skydome", &[&[]]),
    ("viewer/opacity_fade", &[&[], &["VERTEX_COLORS"]]),
    ("viewer/force_ghost", &[&[]]),
    ("viewer/hologram", &[&[]]),
    (
        "viewer/animated_flipbook",
        &[
            &["AFB_NORMAL", "AFB_UV0", "AFB_ALPHA_BLEND"],
            &["AFB_NORMAL", "AFB_UV0", "AFB_ADDITIVE"],
            &["AFB_OPAQUE", "AFB_COVERAGE_ALPHA"],
        ],
    ),
    (
        "viewer/animated_uv",
        &[
            &[
                "AUV_NORMAL",
                "AUV_UV0",
                "AUV_UV1",
                "AUV_UV2",
                "AUV_ALPHA_BLEND",
            ],
            &["AUV_NORMAL", "AUV_UV0", "AUV_ADDITIVE"],
            &["AUV_OPAQUE"],
        ],
    ),
    (
        "viewer/animated_vfx",
        &[
            &[
                "AVFX_NORMAL",
                "AVFX_UV0",
                "VERTEX_COLORS",
                "AVFX_ALPHA_BLEND",
                "AVFX_LAYER2",
                "AVFX_LAYER3",
                "AVFX_DISTORTION",
                "AVFX_FRESNEL",
                "AVFX_HUE",
            ],
            &["AVFX_NORMAL", "AVFX_UV0", "AVFX_ADDITIVE"],
            &["AVFX_OPAQUE", "AVFX_COVERAGE_ALPHA"],
        ],
    ),
    ("viewer_fx/blaster_bolt", &[&[], &["VERTEX_COLORS"]]),
    (
        "viewer_fx/distortion",
        &[&["SCREEN_SPACE_TRANSMISSION", "VERTEX_COLORS"]],
    ),
    (
        "viewer_fx/post_accum_blend",
        &[&["SCREEN_SPACE_TRANSMISSION"]],
    ),
    ("viewer_fx/projector_decal", &[&[], &["VERTEX_COLORS"]]),
    ("viewer_fx/saber_blade", &[&[]]),
    (
        "viewer_fx/soft_particle",
        &[
            &["VERTEX_COLORS"],
            &["VERTEX_COLORS", "PARTICLE_HUE", "PARTICLE_MASK"],
            &["VERTEX_COLORS", "PARTICLE_LIT"],
        ],
    ),
];

/// The materials of these always have a bind group of their own.
const NEVER_SHARED: &[&str] = &["viewer/grass", "viewer_fx/saber_blade"];

/// The shaders of the early pass and of the shadow maps. Without one of them,
/// what it draws is not drawn at all.
const EARLY_PASS_SHADERS: &[&str] = &[
    "viewer/swtor_prepass",
    "viewer/atlas_char_prepass",
    "viewer/vegetation_vertex",
    "viewer/grass",
    "render/pbr_prepass",
];

fn id(number: usize) -> AssetId<Shader> {
    AssetId::Uuid {
        uuid: Uuid::from_u128(0x5079_0000_0000_4000_8000_0000_0000_0000 | number as u128),
    }
}

/// A shader file of the game, such as "viewer/uber".
fn of_the_game(name: &str) -> Shader {
    let (owner, file) = name.split_once('/').expect("the name starts with a crate");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../{owner}/src/{file}.wgsl"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} cannot be read: {error}", path.display()));
    Shader::from_wgsl(text, format!("{name}.wgsl"))
}

/// Starts Bevy without a graphics card and takes the shader files that it
/// loads, until nothing that they or the files in `game` need is missing.
fn of_bevy(game: &[Shader]) -> Vec<Shader> {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::window::WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            ..default()
        },
        RenderPlugin {
            render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                backends: None,
                ..default()
            })),
            ..default()
        },
        ImagePlugin::default(),
        bevy::mesh::MeshPlugin,
        bevy::camera::CameraPlugin,
        bevy::light::LightPlugin,
        bevy::core_pipeline::CorePipelinePlugin,
        bevy::pbr::PbrPlugin::default(),
    ));
    app.finish();
    app.cleanup();
    // Bevy only asks for this one once it has a graphics card.
    let _kept: Handle<Shader> = app
        .world()
        .resource::<AssetServer>()
        .load("embedded://bevy_core_pipeline/fullscreen_vertex_shader/fullscreen.wgsl");
    let mut missing = HashSet::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        app.update();
        let loaded = app.world().resource::<Assets<Shader>>();
        let shaders: Vec<&Shader> = loaded.iter().map(|(_, shader)| shader).collect();
        let known: HashSet<&ShaderImport> = shaders
            .iter()
            .copied()
            .chain(game)
            .map(|shader| &shader.import_path)
            .collect();
        missing = shaders
            .iter()
            .copied()
            .chain(game)
            .flat_map(|shader| &shader.imports)
            .filter(|import| !known.contains(import))
            .cloned()
            .collect();
        if missing.is_empty() {
            return shaders.into_iter().cloned().collect();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("these shader files are missing: {missing:?}");
}

/// Every shader file that is needed, Bevy's and the game's.
fn files() -> &'static [Shader] {
    static FILES: OnceLock<Vec<Shader>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut files: Vec<Shader> = [
            "viewer/swtor_lighting",
            "viewer/swtor_char_lighting",
            "viewer/swtor_foliage_lighting",
            "viewer/swtor_terrain_lighting",
            "viewer/swtor_tex",
            "viewer/swtor_prepass",
            "viewer/atlas_char_prepass",
        ]
        .into_iter()
        .chain(MAIN_PASS_SHADERS.iter().map(|(name, _)| *name))
        .map(of_the_game)
        .collect();
        let bevy = of_bevy(&files);
        files.extend(bevy);
        files
    })
}

/// What the graphics driver would check when the game loads the shader.
fn check(
    _: &(),
    source: ShaderCacheSource<'_>,
    _: &ValidateShader,
) -> Result<(), ShaderCacheError> {
    let ShaderCacheSource::Naga(module) = source else {
        panic!("the cache is expected to hand over assembled modules");
    };
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .subgroup_stages(naga::valid::ShaderStages::FRAGMENT)
    .subgroup_operations(naga::valid::SubgroupOperationSet::all())
    .validate(&module)
    .map_err(|error| ShaderCacheError::CreateShaderModule(error.emit_to_string("")))?;
    Ok(())
}

struct Builder {
    cache: ShaderCache<(), ()>,
    card: Card,
}

impl Builder {
    fn new(card: Card) -> Self {
        let mut cache = ShaderCache::new((), WgpuFeatures::all(), DownlevelFlags::all(), check);
        for (number, shader) in files().iter().enumerate() {
            cache.set_shader(id(number), shader.clone());
        }
        Self { cache, card }
    }

    /// Builds the shader `name`, such as "viewer/uber".
    fn build(&mut self, name: &str, pass: &[&str], own: &[&str]) {
        let number = files()
            .iter()
            .position(|shader| shader.path.ends_with(&format!("{name}.wgsl")))
            .unwrap_or_else(|| panic!("there is no shader {name}"));
        let shared = !NEVER_SHARED.contains(&name);
        let mut settings: Vec<ShaderDefVal> = [pass, self.card.settings(), own]
            .concat()
            .into_iter()
            .filter(|setting| shared || !["BINDLESS", "ONE_AT_A_TIME"].contains(setting))
            .map(|name| ShaderDefVal::Bool(name.into(), true))
            .collect();
        settings.extend([
            ShaderDefVal::UInt(
                "AVAILABLE_STORAGE_BUFFER_BINDINGS".into(),
                self.card.storage_buffers(),
            ),
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 3),
            ShaderDefVal::UInt("TONEMAPPING_LUT_TEXTURE_BINDING_INDEX".into(), 18),
            ShaderDefVal::UInt("TONEMAPPING_LUT_SAMPLER_BINDING_INDEX".into(), 19),
            ShaderDefVal::Int("SCREEN_SPACE_SPECULAR_TRANSMISSION_BLUR_TAPS".into(), 8),
        ]);
        if let Err(error) = self.cache.get(0, id(number), &settings) {
            panic!(
                "{name} does not build with {own:?} for a card of the kind {:?}: {error}",
                self.card
            );
        }
    }
}

fn the_main_pass_builds(card: Card) {
    let mut builder = Builder::new(card);
    for (name, looks) in MAIN_PASS_SHADERS {
        for own in *looks {
            builder.build(name, MAIN_PASS, own);
        }
    }
}

#[test]
fn the_main_pass_builds_for_the_steam_deck() {
    the_main_pass_builds(Card::OneAtATime);
}

#[test]
fn the_main_pass_builds_for_cards_that_share_materials() {
    the_main_pass_builds(Card::Shared);
}

#[test]
fn the_main_pass_builds_for_older_cards() {
    the_main_pass_builds(Card::Separate);
}

#[test]
fn the_early_pass_and_the_shadow_maps_build() {
    for card in Card::ALL {
        let mut builder = Builder::new(card);
        for name in EARLY_PASS_SHADERS {
            for holes in [&[][..], &["MAY_DISCARD"][..]] {
                builder.build(name, EARLY_PASS, holes);
                builder.build(name, EARLY_PASS, &[holes, &["SHADOW_MAP_PASS"]].concat());
            }
        }
    }
}
