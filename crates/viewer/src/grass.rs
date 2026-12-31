//! The material of terrain grass (`Grass` `.mat` shaders).
//!
//! A blade is one card that always faces the camera. A field of them lies
//! about ten layers deep on the screen, so the depth prepass draws the cards
//! first with nothing but the alpha test, and the main pass then lights only
//! the nearest card of each pixel.
//!
//! Every blade belongs to one of five batches, each with a reach of its own.
//! A blade sinks into the ground as the camera gets as far away as its batch
//! reaches, so a field thins out with distance and has no edge.
//!
//! Bending Grass, which the game does not have, leans the blades away from
//! characters. One small image holds what bends them ([`write_bends`]). Every
//! kind's material holds that image, so no material changes with it.
//!
//! Cuttable Grass, which the game does not have either, works the same way. A
//! second image ([`CUTS`]) is a map of the ground that says where and when a
//! lightsaber cut the grass, how high, and at what tilt.

use std::sync::OnceLock;

use bevy::asset::{embedded_asset, uuid_handle};
use bevy::mesh::{MeshVertexAttribute, MeshVertexBufferLayoutRef, VertexFormat};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, MeshPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, CompareFunction, Extent3d, RenderPipelineDescriptor, ShaderType,
    SpecializedMeshPipelineError, TextureDimension, TextureFormat,
};
use bevy::shader::{ShaderDefVal, ShaderRef};

use crate::uber::SwtorRoomHandle;

/// Where a corner of a card lies from its foot, in metres: how far to the
/// side, and how high.
pub const ATTRIBUTE_CORNER: MeshVertexAttribute =
    MeshVertexAttribute::new("Grass_Corner", 0x5357_7211, VertexFormat::Float32x2);
/// The place in the sprite sheet.
pub const ATTRIBUTE_SHEET: MeshVertexAttribute =
    MeshVertexAttribute::new("Grass_Sheet", 0x5357_7212, VertexFormat::Unorm16x2);
/// The ground's normal under the blade.
pub const ATTRIBUTE_GROUND: MeshVertexAttribute =
    MeshVertexAttribute::new("Grass_Ground", 0x5357_7213, VertexFormat::Snorm8x4);
/// The colour that multiplies the texture, in display space. The alpha byte
/// is the number of the blade's batch.
pub const ATTRIBUTE_TINT: MeshVertexAttribute =
    MeshVertexAttribute::new("Grass_Tint", 0x5357_7214, VertexFormat::Unorm8x4);

/// How many batches the blades are split into.
pub const BATCHES: usize = 5;
/// The least alpha a texel needs to be drawn, as the game's grass materials
/// have it.
const ALPHA_CUTOFF: f32 = 0.5;

/// How far each batch reaches at the game's four grass draw distances, in
/// metres. The last number of a row is the draw distance.
const REACHES: [[f32; BATCHES]; 4] = [
    [35.0, 44.0, 54.0, 61.0, 64.0],
    [35.0, 44.0, 60.0, 81.0, 100.0],
    [35.0, 44.0, 65.0, 99.0, 150.0],
    [35.0, 57.0, 87.0, 132.0, 200.0],
];

/// How far each batch reaches at a draw distance of `reach` metres. A distance
/// between two of the game's own is mixed from both. One outside them scales
/// the nearest.
pub fn batch_reaches(reach: f32) -> [f32; BATCHES] {
    let last = |row: &[f32; BATCHES]| row[BATCHES - 1];
    for pair in REACHES.windows(2) {
        let (near, far) = (&pair[0], &pair[1]);
        if reach > last(near) && reach <= last(far) {
            let share = (reach - last(near)) / (last(far) - last(near));
            return std::array::from_fn(|k| near[k] + (far[k] - near[k]) * share);
        }
    }
    let row = if reach <= last(&REACHES[0]) {
        &REACHES[0]
    } else {
        &REACHES[REACHES.len() - 1]
    };
    row.map(|r| r * reach / last(row))
}

/// Between which two distances a blade of a batch sinks into the ground, in
/// metres. The game starts 16 m before the reach and ends 6 m before it. A
/// batch that reaches less than the game's shortest one sinks over a
/// shorter way.
pub fn sinks_between(reach: f32) -> (f32, f32) {
    let short = (reach / REACHES[0][0]).min(1.0);
    (reach - 16.0 * short, reach - 6.0 * short)
}

/// The most bends the shader gets at once.
pub const MAX_BENDS: usize = 32;
/// One texel for the whole list, and two for each bend.
const BEND_TEXELS: usize = 1 + 2 * MAX_BENDS;
/// The image with the bends, which every [`GrassMaterial`] holds. Its size
/// never changes, so Bevy writes new numbers into the same GPU texture and the
/// materials' bind groups stay as they are.
pub const BENDS: Handle<Image> = uuid_handle!("2b7e64d0-93f1-4c1d-8a57-e1c0d4f6b932");

/// Something that bends the grass: a character, and the path it has just
/// walked, along which the grass straightens again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrassBend {
    /// The character's feet, in metres.
    pub feet: Vec3,
    /// How far from the character or its path the grass bends, in metres.
    pub radius: f32,
    /// The end of the path behind the character, where the grass is straight
    /// again. It is at the feet while the character stands still.
    pub trail: Vec3,
    /// From 0 for nothing to 1 for the whole bend.
    pub strength: f32,
}

/// What `grass.wgsl` reads for `bends`: how many there are with the circle on
/// the ground around them all, and then two texels for each. The rest stays 0.
/// Bends past [`MAX_BENDS`] are left out.
pub fn bend_texels(bends: &[GrassBend]) -> Vec<Vec4> {
    let mut texels = vec![Vec4::ZERO; BEND_TEXELS];
    let bends = &bends[..bends.len().min(MAX_BENDS)];
    if bends.is_empty() {
        return texels;
    }
    let mut min = Vec2::INFINITY;
    let mut max = Vec2::NEG_INFINITY;
    for (bend, pair) in bends.iter().zip(texels[1..].chunks_exact_mut(2)) {
        for end in [bend.feet.xz(), bend.trail.xz()] {
            min = min.min(end - bend.radius);
            max = max.max(end + bend.radius);
        }
        pair[0] = bend.feet.extend(bend.radius);
        pair[1] = bend.trail.extend(bend.strength);
    }
    let centre = (min + max) * 0.5;
    let reach = (max - min).length() * 0.5;
    texels[0] = Vec4::new(bends.len() as f32, centre.x, centre.y, reach);
    texels
}

/// The image for [`BENDS`], with no bends in it.
pub fn bend_image() -> Image {
    crate::bindless::number_image(BEND_TEXELS, &bend_texels(&[]))
}

/// Gives the shader new texels from [`bend_texels`]. This uploads the image,
/// so call it only when they have changed.
pub fn write_bends(images: &mut Assets<Image>, texels: &[Vec4]) {
    if let Some(mut image) = images.get_mut(&BENDS) {
        image.data = Some(crate::bindless::number_bytes(texels));
    }
}

/// How many cells the map of cuts has on a side, and how wide a cell is in
/// metres. The map repeats over the ground every 102.4 m.
pub const CUT_SIDE: usize = 512;
pub const CUT_CELL: f32 = 0.2;
/// How far from the camera a cut shows along each axis, in metres.
pub const CUT_RANGE: f32 = 48.0;
/// The least that is left of a cut blade, in metres.
pub const CUT_LOWEST: f32 = 0.1;
/// How far below a blade's foot a lightsaber may pass and still cut it.
pub const CUT_DEEP: f32 = 1.0;
/// How long cut grass stays short, how long all of it then takes to grow back,
/// and how far it has grown by the end, in seconds and metres.
pub const CUT_STAYS_SECS: f32 = 45.0;
pub const CUT_GROWS_SECS: f32 = 20.0;
pub const CUT_GROWS: f32 = 2.5;
/// The cards of one cut do not grow back together. Each starts up to this many
/// seconds late, and the quickest takes this many seconds.
pub const CUT_LATE_SECS: f32 = 6.0;
pub const CUT_QUICK_SECS: f32 = 10.0;
/// The batch number of a clipping. The shader draws one where it is put: it
/// does not sink, sway, bend or get cut.
pub const LOOSE: u8 = BATCHES as u8;
/// The image with the cuts, which every [`GrassMaterial`] holds. As with
/// [`BENDS`], its size never changes.
pub const CUTS: Handle<Image> = uuid_handle!("8c1f0a57-6d2e-4b93-a4c8-35e97b10d2f6");

/// The cell of the ground that `at` (x and z, in metres) lies in.
pub fn cut_cell(at: Vec2) -> IVec2 {
    (at / CUT_CELL).floor().as_ivec2()
}

/// How far the quickest card of a cut has grown back `age` seconds after the
/// cut was made, in metres.
pub fn cut_growth(age: f32) -> f32 {
    let grown = ((age - CUT_STAYS_SECS) / CUT_QUICK_SECS).clamp(0.0, 1.0);
    grown * grown * CUT_GROWS
}

/// What the shader reads for a cell that was cut at the world height `height`
/// (metres) in its middle, `clock` seconds after the shader's clock last
/// started over. `tilt` is how far the cut rises for each metre along x and z.
pub fn cut_texel(height: f32, tilt: Vec2, clock: f32) -> [u16; 4] {
    let height = (height * 100.0).floor() as i32 as u16;
    let [x, z] = (tilt * 1000.0).round().to_array().map(|t| t as i16 as u16);
    [height, (clock * 16.0).floor() as u16 + 1, x, z]
}

/// The image for [`CUTS`], with nothing cut.
pub fn cut_image() -> Image {
    Image::new_fill(
        Extent3d {
            width: CUT_SIDE as u32,
            height: CUT_SIDE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0; 8],
        TextureFormat::Rgba16Uint,
        bevy::asset::RenderAssetUsages::default(),
    )
}

/// Gives the shader the new texels of some cells. `None` is a cell that is
/// whole. This uploads the image, so call it only when something has changed.
pub fn write_cuts(images: &mut Assets<Image>, cells: &[(IVec2, Option<[u16; 4]>)]) {
    let Some(mut image) = images.get_mut(&CUTS) else {
        return;
    };
    let Some(data) = image.data.as_mut() else {
        return;
    };
    for (cell, texel) in cells {
        let at = cell
            .rem_euclid(IVec2::splat(CUT_SIDE as i32))
            .as_usizevec2();
        let texel = texel.unwrap_or_default().map(u16::to_le_bytes);
        let start = (at.y * CUT_SIDE + at.x) * 8;
        data[start..start + 8].copy_from_slice(texel.as_flattened());
    }
}

/// The numbers of a grass kind that its shader reads.
#[derive(ShaderType, Debug, Clone, Copy, PartialEq)]
pub struct GrassUniform {
    /// Where the blades of the first four batches start to sink.
    sink_start: Vec4,
    /// Where the blades of the first four batches are gone.
    sink_end: Vec4,
    /// Where the fifth batch starts to sink and is gone, the least alpha that
    /// is drawn, and how much light shines through a blade.
    last_batch: Vec4,
    /// The numbers of the sway, in the places a plant's `vegetationParams1`
    /// and `vegetationParams2` have them. They are the same for every kind,
    /// because the game's grass sways by a formula of its own and does not
    /// read its material's numbers for it.
    wind1: Vec4,
    wind2: Vec4,
}

impl GrassUniform {
    fn new(reach: f32, backlight: f32) -> Self {
        let sinks = batch_reaches(reach).map(sinks_between);
        Self {
            sink_start: Vec4::from_array(std::array::from_fn(|k| sinks[k].0)),
            sink_end: Vec4::from_array(std::array::from_fn(|k| sinks[k].1)),
            last_batch: Vec4::new(sinks[4].0, sinks[4].1, ALPHA_CUTOFF, backlight),
            wind1: Vec4::new(1.0, 1.0, 1.6, 4.0),
            wind2: Vec4::new(5.0, 1.0, 0.0, 0.0),
        }
    }
}

/// One kind of grass.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct GrassMaterial {
    #[uniform(0)]
    blades: GrassUniform,
    #[texture(1)]
    #[sampler(2)]
    diffuse: Handle<Image>,
    #[texture(3)]
    #[sampler(4)]
    ramp: Handle<Image>,
    /// The room's lighting numbers, for the scrolling light mask.
    #[texture(5, filterable = false)]
    lighting: Handle<Image>,
    #[texture(6)]
    #[sampler(7)]
    cloud: Handle<Image>,
    #[texture(8)]
    cloud_mask: Handle<Image>,
    /// What bends the grass, the same image for every kind.
    #[texture(9, filterable = false)]
    bends: Handle<Image>,
    /// Where the grass is cut, the same image for every kind.
    #[texture(10, sample_type = "u_int")]
    cuts: Handle<Image>,
}

impl GrassMaterial {
    /// Grass with the sprite sheet `diffuse`, lit as `room` is, that is drawn
    /// up to `reach` metres away. `backlight` is how much light shines through
    /// a blade, the third number of the material's `vegetationParams2`.
    pub fn new(diffuse: Handle<Image>, room: &SwtorRoomHandle, reach: f32, backlight: f32) -> Self {
        Self {
            blades: GrassUniform::new(reach, backlight),
            diffuse,
            ramp: room.ramp.clone(),
            lighting: room.lighting.clone(),
            cloud: room.cloud_texture.clone(),
            cloud_mask: room.cloud_mask_texture.clone(),
            bends: BENDS,
            cuts: CUTS,
        }
    }

    /// Changes how far away the grass is drawn, in metres. What the kind's
    /// material says stays.
    pub fn set_reach(&mut self, reach: f32) {
        self.blades = GrassUniform::new(reach, self.blades.last_batch.w);
    }

    /// Lays out the vertex attributes for `grass.wgsl`. Where `in_prepass` is
    /// set and the camera has a depth prepass, the main pass lights only the
    /// pixels whose depth equals the depth the prepass wrote. Without one it
    /// tests the alpha and writes the depth itself.
    fn specialize_pipeline(
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        mesh_key: MeshPipelineKey,
        in_prepass: bool,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            ATTRIBUTE_CORNER.at_shader_location(1),
            ATTRIBUTE_SHEET.at_shader_location(2),
            ATTRIBUTE_GROUND.at_shader_location(3),
            ATTRIBUTE_TINT.at_shader_location(4),
        ])?];
        // A card is seen from both sides.
        descriptor.primitive.cull_mode = None;
        let prepass = descriptor
            .vertex
            .shader_defs
            .iter()
            .any(|d| matches!(d, ShaderDefVal::Bool(name, true) if name == "PREPASS_PIPELINE"));
        if !prepass
            && in_prepass
            && mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS)
            && let Some(depth) = descriptor.depth_stencil.as_mut()
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            depth.depth_compare = Some(CompareFunction::Equal);
            depth.depth_write_enabled = Some(false);
            fragment.shader_defs.push("GRASS_DEPTH_DRAWN".into());
        }
        Ok(())
    }
}

/// Whether grass is drawn in the depth prepass. `OPENHERO_GRASS_PREPASS=0`
/// turns it off, to compare the two ways.
fn grass_prepass() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| grass_prepass_from(std::env::var("OPENHERO_GRASS_PREPASS").ok().as_deref()))
}

fn grass_prepass_from(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("0")
}

impl Material for GrassMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://viewer/grass.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/grass.wgsl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://viewer/grass.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/grass.wgsl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(ALPHA_CUTOFF)
    }

    fn enable_prepass() -> bool {
        grass_prepass()
    }

    /// The game's grass casts no shadow.
    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        Self::specialize_pipeline(descriptor, layout, key.mesh_key, grass_prepass())
    }
}

/// Marks a mesh of blades.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrassMesh {
    /// The batch in it that reaches farthest.
    pub last_batch: usize,
}

/// Registers the grass shader and [`GrassMaterial`].
pub struct GrassPlugin;

impl Plugin for GrassPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "grass.wgsl");
        app.world_mut()
            .resource_mut::<Assets<Image>>()
            .insert(&BENDS, bend_image())
            .expect("an asset with a fixed id can always be added");
        app.world_mut()
            .resource_mut::<Assets<Image>>()
            .insert(&CUTS, cut_image())
            .expect("an asset with a fixed id can always be added");
        app.add_plugins(MaterialPlugin::<GrassMaterial>::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::uuid::Uuid;
    use bevy::mesh::VertexAttributeValues;
    use bevy::render::render_resource::{
        DepthStencilState, DownlevelFlags, FragmentState, VertexState,
    };
    use bevy::shader::{Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ValidateShader};

    #[test]
    fn the_batches_reach_as_far_as_in_the_game() {
        for row in REACHES {
            assert_eq!(batch_reaches(row[4]), row);
        }
        // Halfway between two of the game's distances.
        let mixed = batch_reaches(125.0);
        for (reach, wanted) in mixed.into_iter().zip([35.0, 44.0, 62.5, 90.0, 125.0]) {
            assert!((reach - wanted).abs() < 1e-3, "{mixed:?}");
        }
        for reach in 10..=300 {
            let reach = reach as f32;
            let batches = batch_reaches(reach);
            assert!((batches[4] - reach).abs() < 1e-3, "{reach}");
            assert!(batches.is_sorted(), "{reach}: {batches:?}");
            for batch in batches {
                let (start, end) = sinks_between(batch);
                assert!(0.0 < start && start < end && end < batch, "{reach}");
            }
        }
        assert_eq!(sinks_between(35.0), (19.0, 29.0));
        assert_eq!(sinks_between(150.0), (134.0, 144.0));
    }

    #[test]
    fn the_shader_gets_the_five_sinking_distances() {
        let blades = GrassUniform::new(150.0, 0.75);
        assert_eq!(blades.sink_start, Vec4::new(19.0, 28.0, 49.0, 83.0));
        assert_eq!(blades.sink_end, Vec4::new(29.0, 38.0, 59.0, 93.0));
        assert_eq!(blades.last_batch, Vec4::new(134.0, 144.0, 0.5, 0.75));
        // A new reach keeps the light that shines through this kind.
        let mut material = GrassMaterial::new(default(), &default(), 60.0, 0.75);
        material.set_reach(150.0);
        assert_eq!(material.blades, blades);
    }

    fn bend(x: f32, trail_x: f32) -> GrassBend {
        GrassBend {
            feet: Vec3::new(x, 2.0, 5.0),
            radius: 1.0,
            trail: Vec3::new(trail_x, 2.0, 5.0),
            strength: 0.5,
        }
    }

    #[test]
    fn the_circle_around_the_bends_holds_them_all() {
        let bends = [bend(10.0, 7.0), bend(-4.0, -4.0), bend(0.0, 3.0)];
        let texels = bend_texels(&bends);
        assert_eq!(texels.len(), BEND_TEXELS);
        assert_eq!(texels[0].x, 3.0);
        let centre = Vec2::new(texels[0].y, texels[0].z);
        for (n, bend) in bends.iter().enumerate() {
            assert_eq!(texels[1 + 2 * n], bend.feet.extend(bend.radius));
            assert_eq!(texels[2 + 2 * n], bend.trail.extend(bend.strength));
            for end in [bend.feet.xz(), bend.trail.xz()] {
                assert!(end.distance(centre) + bend.radius <= texels[0].w + 1e-4);
            }
        }
        assert!(texels[7..].iter().all(|t| *t == Vec4::ZERO));
        // No bends are all zeros, and too many are cut off.
        assert!(bend_texels(&[]).iter().all(|t| *t == Vec4::ZERO));
        let many = bend_texels(&[bend(1.0, 1.0); MAX_BENDS + 5]);
        assert_eq!((many.len(), many[0].x), (BEND_TEXELS, MAX_BENDS as f32));
    }

    /// Bevy reuses the GPU texture only while the image's description stays
    /// the same, and the materials would keep an old texture otherwise.
    #[test]
    fn new_bends_keep_the_images_size() {
        let mut images = Assets::<Image>::default();
        let empty = bend_image();
        let before = empty.texture_descriptor.clone();
        images.insert(&BENDS, empty).unwrap();
        write_bends(&mut images, &bend_texels(&[bend(1.0, 0.0)]));
        let image = images.get(&BENDS).unwrap();
        assert_eq!(image.texture_descriptor, before);
        let data = image.data.as_ref().unwrap();
        assert_eq!(data.len(), BEND_TEXELS * 16);
        assert_eq!(data[..4], 1.0f32.to_le_bytes());
        // Every kind holds the one image.
        let material = GrassMaterial::new(default(), &default(), 60.0, 1.0);
        assert_eq!(material.bends, BENDS);
    }

    /// The prepass has the bend only if the image is bound there too.
    #[test]
    fn both_passes_bend_the_grass_alike() {
        let shader = include_str!("grass.wgsl");
        let bound = shader.find("var bends: texture_2d<f32>;").unwrap();
        let main_only = shader.find("#ifndef PREPASS_PIPELINE").unwrap();
        assert!(bound < main_only);
        assert_eq!(shader.matches("fn blade_bend(").count(), 1);
        assert_eq!(shader.matches("blade_bend(vertex.foot").count(), 1);
        let position = shader
            .split("fn blade_position(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        assert!(position.contains("blade_bend(vertex.foot"));
        assert!(!position.contains("#if"));
    }

    fn card() -> MeshVertexBufferLayoutRef {
        let mut mesh = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3]);
        mesh.insert_attribute(ATTRIBUTE_CORNER, vec![[0.0f32; 2]; 3]);
        mesh.insert_attribute(
            ATTRIBUTE_SHEET,
            VertexAttributeValues::Unorm16x2(vec![[0; 2]; 3]),
        );
        mesh.insert_attribute(
            ATTRIBUTE_GROUND,
            VertexAttributeValues::Snorm8x4(vec![[0; 4]; 3]),
        );
        mesh.insert_attribute(
            ATTRIBUTE_TINT,
            VertexAttributeValues::Unorm8x4(vec![[0; 4]; 3]),
        );
        mesh.get_mesh_vertex_buffer_layout(&mut bevy::mesh::MeshVertexBufferLayouts::default())
    }

    fn pipeline(key: MeshPipelineKey, prepass: bool, on: bool) -> RenderPipelineDescriptor {
        let mut descriptor = RenderPipelineDescriptor {
            vertex: VertexState::default(),
            fragment: Some(FragmentState::default()),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: default(),
                bias: default(),
            }),
            ..default()
        };
        if prepass {
            descriptor
                .vertex
                .shader_defs
                .push("PREPASS_PIPELINE".into());
        }
        GrassMaterial::specialize_pipeline(&mut descriptor, &card(), key, on)
            .expect("grass pipeline");
        descriptor
    }

    #[test]
    fn the_main_pass_lights_only_what_the_prepass_drew() {
        let test = MeshPipelineKey::MAY_DISCARD;
        let with_depth = test | MeshPipelineKey::DEPTH_PREPASS;
        for (what, key, prepass, on, leans) in [
            ("the pass after a prepass", with_depth, false, true, true),
            ("the prepass", with_depth, true, true, false),
            ("a camera without a prepass", test, false, true, false),
            ("the prepass turned off", with_depth, false, false, false),
        ] {
            let made = pipeline(key, prepass, on);
            let depth = made.depth_stencil.expect("depth state");
            let compare = if leans {
                CompareFunction::Equal
            } else {
                CompareFunction::GreaterEqual
            };
            assert_eq!(depth.depth_compare, Some(compare), "{what}");
            assert_eq!(depth.depth_write_enabled, Some(!leans), "{what}");
            let told = made
                .fragment
                .expect("fragment state")
                .shader_defs
                .contains(&"GRASS_DEPTH_DRAWN".into());
            assert_eq!(told, leans, "{what}");
            assert_eq!(made.primitive.cull_mode, None, "{what}");
        }
    }

    #[test]
    fn a_corner_takes_32_bytes() {
        let made = pipeline(MeshPipelineKey::MAY_DISCARD, false, true);
        let buffer = &made.vertex.buffers[0];
        assert_eq!(buffer.array_stride, 32);
        let offsets: Vec<_> = buffer.attributes.iter().map(|a| a.offset).collect();
        assert_eq!(offsets, [0, 12, 20, 24, 28]);
    }

    #[test]
    fn grass_is_in_the_prepass_unless_turned_off_and_casts_nothing() {
        assert!(grass_prepass_from(None));
        assert!(grass_prepass_from(Some("1")));
        assert!(!grass_prepass_from(Some("0")));
        assert!(!GrassMaterial::enable_shadows());
        let material = GrassMaterial::new(default(), &default(), 60.0, 1.0);
        assert_eq!(material.alpha_mode(), AlphaMode::Mask(0.5));
    }

    fn load_stub(
        _: &(),
        _: ShaderCacheSource<'_>,
        _: &ValidateShader,
    ) -> Result<(), ShaderCacheError> {
        Ok(())
    }

    /// Every variant of the shader that the renderer can ask for assembles.
    #[test]
    fn grass_wgsl_compiles_in_every_pass() {
        let id = |n: u128| AssetId::<Shader>::Uuid {
            uuid: Uuid::from_u128(0x5074_0000_0000_4000_8000_0000_0000_1000 | n),
        };
        let mut cache =
            ShaderCache::new((), Default::default(), DownlevelFlags::empty(), load_stub);
        let stubs = [
            (
                "bevy_pbr::mesh_view_bindings",
                r#"
struct View {
    view_from_world: mat4x4<f32>,
    unjittered_clip_from_world: mat4x4<f32>,
    world_position: vec3<f32>,
    mip_bias: f32,
}
struct Globals { time: f32 }
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(11) var<uniform> globals: Globals;
"#,
            ),
            (
                "bevy_pbr::view_transformations",
                "fn position_world_to_clip(p: vec3<f32>) -> vec4<f32> { return vec4<f32>(p, 1.0); }",
            ),
            (
                "bevy_pbr::prepass_bindings",
                r#"
struct PreviousViewUniforms { clip_from_world: mat4x4<f32> }
@group(0) @binding(2) var<uniform> previous_view_uniforms: PreviousViewUniforms;
"#,
            ),
            (
                "bevy_pbr::pbr_types",
                "struct PbrInput { world_position: vec4<f32>, frag_coord: vec4<f32> }",
            ),
            (
                "bevy_pbr::pbr_functions",
                r#"
#import bevy_pbr::pbr_types::PbrInput
fn main_pass_post_lighting_processing(in: PbrInput, c: vec4<f32>) -> vec4<f32> { return c; }
"#,
            ),
            // The real one is checked with the character shaders. These are
            // the signatures the grass relies on.
            (
                "viewer::swtor_lighting",
                r#"
const SWTOR_MIN_RETURN_COLOR: vec3<f32> = vec3<f32>(0.005882, 0.005882, 0.005882);
fn swtor_eval_fog_no_sky(
    p: vec3<f32>, t2: vec4<f32>, t3: vec4<f32>, t4: vec4<f32>, t5: vec4<f32>, t6: vec4<f32>,
) -> vec4<f32> { return t6; }
fn swtor_linear_to_srgb(c: vec3<f32>) -> vec3<f32> { return c; }
fn swtor_srgb_to_linear(c: vec3<f32>) -> vec3<f32> { return c; }
fn swtor_world_sun_mask(
    lighting: texture_2d<f32>, p: vec3<f32>, cloud: texture_2d<f32>, samp: sampler,
    mask: texture_2d<f32>,
) -> f32 { return 1.0; }
"#,
            ),
            (
                "viewer::swtor_foliage_lighting",
                r#"
fn swtor_grass_lighting(
    p: vec3<f32>, ground: vec3<f32>, view_z: f32, texel: vec3<f32>, tint: vec3<f32>,
    sheet_v: f32, strength: f32, sun: f32, ramp: texture_2d<f32>, samp: sampler,
) -> vec3<f32> { return texel * tint; }
"#,
            ),
        ];
        for (n, (path, body)) in stubs.into_iter().enumerate() {
            let source = format!("#define_import_path {path}\n{body}\n");
            cache.set_shader(id(n as u128 + 1), Shader::from_wgsl(source, path));
        }
        let grass = id(100);
        cache.set_shader(
            grass,
            Shader::from_wgsl(include_str!("grass.wgsl"), "viewer/grass.wgsl"),
        );
        let passes: [&[&str]; 5] = [
            &[],
            &["GRASS_DEPTH_DRAWN"],
            &["PREPASS_PIPELINE"],
            &[
                "PREPASS_PIPELINE",
                "PREPASS_FRAGMENT",
                "MOTION_VECTOR_PREPASS",
            ],
            &["PREPASS_PIPELINE", "PREPASS_FRAGMENT", "NORMAL_PREPASS"],
        ];
        for names in passes {
            let mut defs = vec![ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 3)];
            defs.extend(names.iter().map(|name| ShaderDefVal::from(*name)));
            if let Err(err) = cache.get(0, grass, &defs) {
                panic!("grass.wgsl with {names:?}: {err:?}");
            }
        }
    }

    /// The map of cuts is read by the shader's own numbers.
    #[test]
    fn the_shader_and_the_map_of_cuts_agree() {
        let shader = include_str!("grass.wgsl");
        for line in [
            format!("const CUT_SIDE: i32 = {CUT_SIDE};"),
            format!("const CUT_CELL: f32 = {CUT_CELL:?};"),
            format!("const CUT_RANGE: f32 = {CUT_RANGE:?};"),
            format!("const CUT_LOWEST: f32 = {CUT_LOWEST:?};"),
            format!("const CUT_DEEP: f32 = {CUT_DEEP:?};"),
            format!("const CUT_STAYS_SECS: f32 = {CUT_STAYS_SECS:?};"),
            format!("const CUT_GROWS_SECS: f32 = {CUT_GROWS_SECS:?};"),
            format!("const CUT_GROWS: f32 = {CUT_GROWS:?};"),
            format!("const CUT_LATE_SECS: f32 = {CUT_LATE_SECS:?};"),
            format!("const CUT_QUICK_SECS: f32 = {CUT_QUICK_SECS:?};"),
            format!("const LOOSE: u32 = {LOOSE}u;"),
        ] {
            assert!(shader.contains(&line), "{line}");
        }
        // What shows never repeats inside the range.
        assert!(2.0 * CUT_RANGE < CUT_SIDE as f32 * CUT_CELL);
        // The last card to start still has time to grow back.
        assert!(CUT_LATE_SECS + CUT_QUICK_SECS <= CUT_GROWS_SECS);
    }

    #[test]
    fn a_cut_lands_in_its_own_cell_and_goes_again() {
        let mut images = Assets::<Image>::default();
        images.insert(&CUTS, cut_image()).unwrap();
        let cell = cut_cell(Vec2::new(-0.1, 110.0));
        assert_eq!(cell, IVec2::new(-1, 550));
        let texel = cut_texel(-3.25, Vec2::new(0.5, -1.0), 3599.99);
        assert_eq!(
            texel,
            [(65536 - 325) as u16, 57600, 500, (65536 - 1000) as u16]
        );
        let at = ((550 - 512) * CUT_SIDE + 511) * 8;
        write_cuts(&mut images, &[(cell, Some(texel))]);
        let read = |images: &Assets<Image>| images.get(&CUTS).unwrap().data.clone().unwrap();
        let data = read(&images);
        assert_eq!(
            data[at..at + 8],
            *texel.map(u16::to_le_bytes).as_flattened()
        );
        // The low byte of 57600 is 0.
        assert_eq!(data.iter().filter(|b| **b != 0).count(), 7);
        write_cuts(&mut images, &[(cell, None)]);
        assert!(read(&images).iter().all(|b| *b == 0));
    }

    /// The depth test only works when both passes work out the very same
    /// position, and one shadow look-up is all the game's grass gets.
    #[test]
    fn the_shader_keeps_to_one_position_and_one_shadow_tap() {
        let shader = include_str!("grass.wgsl");
        assert_eq!(shader.matches("@invariant").count(), 2);
        assert_eq!(shader.matches("fn blade_position(").count(), 1);
        assert_eq!(shader.matches("position_world_to_clip(").count(), 1);
        let shared = include_str!("swtor_lighting.wgsl");
        let foliage = include_str!("swtor_foliage_lighting.wgsl");
        for (source, name) in [
            (foliage, "fn swtor_grass_lighting("),
            (shared, "fn swtor_fetch_directional_shadow_single("),
        ] {
            let body = source
                .split(name)
                .nth(1)
                .and_then(|rest| rest.split("\n}\n").next())
                .expect(name);
            let taps = body.matches("swtor_fetch_directional_shadow").count()
                + body.matches("swtor_sample_cascade_pcf1(").count();
            assert_eq!(taps, 1, "{name}");
            for costly in ["pcf7(", "pcf3(", "_tiered("] {
                assert!(!body.contains(costly), "{name} calls {costly}");
            }
        }
    }
}
