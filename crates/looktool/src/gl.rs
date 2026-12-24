//! The tool's own 3D view: an OpenGL 3.3 Core / GLES 3.00 renderer that draws
//! either a legacy [`Scene`] or an Outfit Designer [`DesignerScene`] into an
//! offscreen buffer and copies it into the egui region it is given.
//!
//! Everything the renderer creates lives behind one lock, because the
//! window builds a scene on one thread and the callback draws on the GL
//! thread. Nothing from the install is stored.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use eframe::egui::{self, PaintCallbackInfo};
use egui_glow::glow::HasContext as _;
use egui_glow::{CallbackFn, Painter, glow};
use glam::{Mat4 as GlamMat4, Quat, Vec3};

use crate::anim::CharacterRigPlayer;
use crate::scene::{
    DesignerMaterial, DesignerScene, DesignerShaderKind, PaletteParams, SaberBladeSpec, Scene,
    SkinnedMeshData, Texture, WeaponAttachment,
};
use crate::shaders::{
    BONE_UBO_BINDING, MAX_BONE_PALETTE, SceneLighting, ShaderProgramKind, assemble_shader,
    lighting_for_preset,
};
use crate::url::{CameraCoords, OutfitSlot, ScenePreset, WeaponStance};

const DEFAULT_FOV_RAD: f32 = 0.8;

/// Named camera framing presets for the Outfit Designer viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CameraPreset {
    FullBody,
    UpperBody,
    Head,
    Weapons,
    Reset,
}

impl CameraPreset {
    /// All five camera presets in toolbar order.
    pub const ALL: [CameraPreset; 5] = [
        Self::FullBody,
        Self::UpperBody,
        Self::Head,
        Self::Weapons,
        Self::Reset,
    ];

    /// Human-readable label for UI pills.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::FullBody => "Full Body",
            Self::UpperBody => "Upper Body",
            Self::Head => "Head",
            Self::Weapons => "Weapons",
            Self::Reset => "Reset",
        }
    }

    /// Canonical [`CameraCoords`] for this preset.
    pub const fn coords(self) -> CameraCoords {
        match self {
            Self::FullBody | Self::Reset => CameraCoords {
                turn: 0.0,
                zoom: 0.0,
                x: 0.0,
                y: 0.0,
            },
            Self::UpperBody => CameraCoords {
                turn: 0.0,
                zoom: 0.52,
                x: 0.0,
                y: -0.10,
            },
            Self::Head => CameraCoords {
                turn: 0.0,
                zoom: 1.0,
                x: 0.0,
                y: 0.0,
            },
            Self::Weapons => CameraCoords {
                turn: -35.0,
                zoom: 0.22,
                x: 0.0,
                y: -0.05,
            },
        }
    }
}

/// How far the camera has been turned and zoomed around the look's middle.
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub target: [f32; 3],
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            yaw: 0.55,
            pitch: 0.10,
            distance: 2.6,
            target: [0.0, 0.9, 0.0],
        }
    }
}

impl Camera {
    /// A camera that looks at the whole scene from a little to one side.
    pub fn fit(&mut self, centre: [f32; 3], radius: f32) {
        self.target = centre;
        self.distance = radius * 3.2 + 0.25;
        self.yaw = 0.55;
        self.pitch = 0.10;
    }

    /// Where the camera stands.
    pub fn eye(&self) -> [f32; 3] {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        [
            self.target[0] + self.distance * cos_pitch * sin_yaw,
            self.target[1] + self.distance * sin_pitch,
            self.target[2] + self.distance * cos_pitch * cos_yaw,
        ]
    }

    /// Turns the camera: a drag across the window turns it, a drag up or
    /// down tilts it as far as straight above and straight below.
    pub fn turn(&mut self, across: f32, down: f32) {
        self.yaw -= across * 0.01;
        self.pitch = (self.pitch + down * 0.01).clamp(-1.5, 1.5);
    }

    /// Moves the camera in or out by a factor below or above one.
    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(0.1, 200.0);
    }

    /// View matrix from `eye` looking at `target`.
    fn view(&self) -> Mat4 {
        look_at(self.eye(), self.target, [0.0, 1.0, 0.0])
    }
}

#[derive(Debug, Clone, Copy)]
struct FramingBounds {
    body_center: [f32; 3],
    head_center: [f32; 3],
    d_far: f32,
    d_near: f32,
}

impl Default for FramingBounds {
    fn default() -> Self {
        compute_framing_bounds([-0.4, 0.0, -0.3], [0.4, 1.8, 0.3], [0.0, 1.62, 0.0])
    }
}

fn sanitize_bounds(
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
    head_center: [f32; 3],
) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let valid_min = bounds_min.iter().all(|v| v.is_finite());
    let valid_max = bounds_max.iter().all(|v| v.is_finite());
    if !valid_min || !valid_max {
        return ([-0.4, 0.0, -0.3], [0.4, 1.8, 0.3], [0.0, 1.62, 0.0]);
    }
    let min = [
        bounds_min[0].min(bounds_max[0]),
        bounds_min[1].min(bounds_max[1]),
        bounds_min[2].min(bounds_max[2]),
    ];
    let max = [
        bounds_min[0].max(bounds_max[0]),
        bounds_min[1].max(bounds_max[1]),
        bounds_min[2].max(bounds_max[2]),
    ];
    let head = if head_center.iter().all(|v| v.is_finite()) {
        head_center
    } else {
        [
            (min[0] + max[0]) * 0.5,
            min[1] + (max[1] - min[1]) * 0.85,
            (min[2] + max[2]) * 0.5,
        ]
    };
    (min, max, head)
}

fn compute_framing_bounds(
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
    head_center: [f32; 3],
) -> FramingBounds {
    let (min, max, head) = sanitize_bounds(bounds_min, bounds_max, head_center);
    let body_center = [
        (min[0] + max[0]) * 0.5,
        (min[1] + max[1]) * 0.5,
        (min[2] + max[2]) * 0.5,
    ];
    let height = (max[1] - min[1]).max(0.25);
    let width = (max[0] - min[0]).max(max[2] - min[2]).max(0.25);
    let half_tan = (DEFAULT_FOV_RAD * 0.5).tan();
    let d_h = (height * 0.58) / half_tan;
    let d_w = (width * 0.65) / half_tan;
    let d_far = d_h.max(d_w).clamp(1.2, 25.0);
    let d_near = (0.26 / half_tan)
        .min(d_far * 0.45)
        .clamp(0.32, d_far * 0.85);
    FramingBounds {
        body_center,
        head_center: head,
        d_far,
        d_near,
    }
}

fn smoothstep(z: f32) -> f32 {
    let z = z.clamp(0.0, 1.0);
    z * z * (3.0 - 2.0 * z)
}

fn inv_smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (0.5 - ((1.0 - 2.0 * t).clamp(-1.0, 1.0).asin() / 3.0).sin()).clamp(0.0, 1.0)
}

fn wrap_degrees_180(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    let mut d = (deg + 180.0).rem_euclid(360.0) - 180.0;
    if d == -180.0 && deg > 0.0 {
        d = 180.0;
    }
    d
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Converts [`CameraCoords`] (`turn, zoom, x, y`) into a concrete [`Camera`]
/// using smoothstep + log-distance interpolation between full-body bounds and
/// `head_center`.
pub fn coords_to_camera(
    coords: CameraCoords,
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
    head_center: [f32; 3],
) -> Camera {
    let c = coords.clamped();
    let framing = compute_framing_bounds(bounds_min, bounds_max, head_center);
    let t = smoothstep(c.zoom);
    let distance = framing.d_far * (framing.d_near / framing.d_far).powf(t);
    let base_target = lerp3(framing.body_center, framing.head_center, t);
    let yaw = (-c.turn).to_radians();
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let right_xz = [cos_yaw, 0.0, -sin_yaw];
    let target = [
        base_target[0] + right_xz[0] * c.x,
        base_target[1] + c.y,
        base_target[2] + right_xz[2] * c.x,
    ];
    Camera {
        yaw,
        pitch: 0.06 * (1.0 - t),
        distance,
        target,
    }
}

/// Converts a [`Camera`] back into [`CameraCoords`] (`turn, zoom, x, y`)
/// relative to the character's framing bounds and `head_center`.
pub fn camera_to_coords(
    camera: &Camera,
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
    head_center: [f32; 3],
) -> CameraCoords {
    let framing = compute_framing_bounds(bounds_min, bounds_max, head_center);
    let dist = if camera.distance.is_finite() {
        camera.distance.clamp(framing.d_near, framing.d_far)
    } else {
        framing.d_far
    };
    let denom = (framing.d_near / framing.d_far).ln();
    let t = if denom.abs() > 1e-6 {
        ((dist / framing.d_far).ln() / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let zoom = inv_smoothstep(t);
    let yaw = if camera.yaw.is_finite() {
        camera.yaw
    } else {
        0.0
    };
    let turn = wrap_degrees_180(-yaw.to_degrees());
    let base_target = lerp3(framing.body_center, framing.head_center, t);
    let target = if camera.target.iter().all(|v| v.is_finite()) {
        camera.target
    } else {
        base_target
    };
    let delta = sub(target, base_target);
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let right_xz = [cos_yaw, 0.0, -sin_yaw];
    let x = dot(delta, right_xz);
    let y = delta[1];
    CameraCoords { turn, zoom, x, y }.clamped()
}

/// The tool's preview, shared with the paint callback.
#[derive(Clone)]
pub struct Preview {
    inner: Arc<Mutex<Inner>>,
}

impl Default for Preview {
    fn default() -> Self {
        Self::new()
    }
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            inner: Arc::new(Mutex::new(Inner::default())),
        }
    }

    /// Hands the renderer a legacy NPC look to draw, and points the camera at it.
    /// The scene is uploaded by the next frame that paints.
    pub fn set_scene(&self, scene: Scene) {
        let mut inner = lock(&self.inner);
        inner.designer_mode = false;
        inner.pending_designer = None;
        inner.camera.fit(scene.centre(), scene.radius());
        inner.fit = Some((scene.centre(), scene.radius()));
        inner.notes = scene.notes.clone();
        inner.pending = Some(scene);
    }

    /// Hands the renderer an Outfit Designer [`DesignerScene`] to draw using
    /// the character shader pipeline, bone UBO, weapons, blades, and platform disc.
    pub fn set_designer_scene(&self, scene: &DesignerScene) {
        let mut inner = lock(&self.inner);
        let first_designer = !inner.designer_mode;
        inner.designer_mode = true;
        inner.pending = None;

        let (min, max, head) =
            sanitize_bounds(scene.bounds_min, scene.bounds_max, scene.head_center);
        inner.designer_bounds = (min, max, head);
        inner.notes = scene.diagnostics.clone();

        let prev_pitch = inner.camera.pitch;
        let coords = inner.camera_coords;
        let mut cam = coords_to_camera(coords, min, max, head);
        if !first_designer && prev_pitch.is_finite() {
            cam.pitch = prev_pitch;
        }
        inner.camera = cam;
        inner.fit = Some((scene.centre(), scene.radius()));
        inner.pending_designer = Some(PendingDesignerScene::from_scene(scene));
    }

    /// Selects the active lighting and backdrop preset.
    pub fn set_scene_preset(&self, preset: ScenePreset) {
        lock(&self.inner).scene_preset = preset;
    }

    /// Returns the active lighting and backdrop preset.
    pub fn scene_preset(&self) -> ScenePreset {
        lock(&self.inner).scene_preset
    }

    /// Updates the weapon stance (`Drawn` or `Stowed`), switching weapon sockets
    /// and lightsaber blade visibility.
    pub fn set_weapon_stance(&self, stance: WeaponStance) {
        lock(&self.inner).weapon_stance = stance;
    }

    /// Returns the active weapon stance.
    pub fn weapon_stance(&self) -> WeaponStance {
        lock(&self.inner).weapon_stance
    }

    /// Enables or disables sampling `ui_character_portrait_lightramp.dds` when loaded.
    pub fn set_use_lightramp(&self, enabled: bool) {
        lock(&self.inner).use_lightramp = enabled;
    }

    /// Returns whether portrait lightramp DDS sampling is enabled when available.
    pub fn use_lightramp(&self) -> bool {
        lock(&self.inner).use_lightramp
    }

    /// Sets the camera directly from 4-float [`CameraCoords`] (`turn, zoom, x, y`).
    pub fn set_camera_coords(&self, coords: CameraCoords) {
        let mut inner = lock(&self.inner);
        let clamped = coords.clamped();
        inner.camera_coords = clamped;
        let (min, max, head) = inner.designer_bounds;
        inner.camera = coords_to_camera(clamped, min, max, head);
    }

    /// Returns the current camera framing expressed as [`CameraCoords`].
    pub fn camera_coords(&self) -> CameraCoords {
        let inner = lock(&self.inner);
        if inner.designer_mode {
            inner.camera_coords
        } else {
            let (min, max, head) = inner.designer_bounds;
            camera_to_coords(&inner.camera, min, max, head)
        }
    }

    /// Applies one of the named [`CameraPreset`] framings.
    pub fn apply_camera_preset(&self, preset: CameraPreset) {
        self.set_camera_coords(preset.coords());
    }

    /// Puts the camera back where it started.
    pub fn reset_view(&self) {
        let mut inner = lock(&self.inner);
        if inner.designer_mode {
            inner.camera_coords = CameraCoords::default();
            let (min, max, head) = inner.designer_bounds;
            inner.camera = coords_to_camera(inner.camera_coords, min, max, head);
        } else if let Some((centre, radius)) = inner.fit {
            inner.camera.fit(centre, radius);
        }
    }

    pub fn turn(&self, across: f32, down: f32) {
        let mut inner = lock(&self.inner);
        inner.camera.turn(across, down);
        if inner.designer_mode {
            let (min, max, head) = inner.designer_bounds;
            let derived = camera_to_coords(&inner.camera, min, max, head);
            inner.camera_coords = derived;
            let prev_pitch = inner.camera.pitch;
            let mut cam = coords_to_camera(inner.camera_coords, min, max, head);
            cam.pitch = prev_pitch;
            inner.camera = cam;
        }
    }

    pub fn pan(&self, across: f32, down: f32) {
        let mut inner = lock(&self.inner);
        let scale = (inner.camera.distance * 0.002).clamp(0.0005, 0.05);
        if inner.designer_mode {
            let mut coords = inner.camera_coords;
            coords.x = (coords.x - across * scale).clamp(-4.0, 4.0);
            coords.y = (coords.y + down * scale).clamp(-4.0, 4.0);
            inner.camera_coords = coords.clamped();
            let prev_pitch = inner.camera.pitch;
            let (min, max, head) = inner.designer_bounds;
            let mut cam = coords_to_camera(inner.camera_coords, min, max, head);
            cam.pitch = prev_pitch;
            inner.camera = cam;
        } else {
            let (sin_yaw, cos_yaw) = inner.camera.yaw.sin_cos();
            let right = [cos_yaw, 0.0, -sin_yaw];
            inner.camera.target[0] -= right[0] * across * scale;
            inner.camera.target[1] += down * scale;
            inner.camera.target[2] -= right[2] * across * scale;
        }
    }

    pub fn zoom(&self, factor: f32) {
        let mut inner = lock(&self.inner);
        if inner.designer_mode {
            let delta = if factor.is_finite() && factor > 0.0 {
                -factor.ln() * 0.45
            } else {
                0.0
            };
            inner.camera_coords.zoom = (inner.camera_coords.zoom + delta).clamp(0.0, 1.0);
            let prev_pitch = inner.camera.pitch;
            let (min, max, head) = inner.designer_bounds;
            let mut cam = coords_to_camera(inner.camera_coords, min, max, head);
            cam.pitch = prev_pitch;
            inner.camera = cam;
        } else {
            inner.camera.zoom(factor);
        }
    }

    /// Slots or diagnostics the last scene could not draw cleanly.
    pub fn notes(&self) -> Vec<String> {
        lock(&self.inner).notes.clone()
    }

    /// Alias for [`Preview::notes`] returning non-fatal designer diagnostics.
    pub fn diagnostics(&self) -> Vec<String> {
        lock(&self.inner).notes.clone()
    }

    /// What went wrong with the renderer, if anything has.
    pub fn error(&self) -> Option<String> {
        lock(&self.inner).error.clone()
    }

    /// The egui callback that draws the look into `rect`.
    pub fn callback(&self, rect: egui::Rect) -> egui::PaintCallback {
        let inner = self.inner.clone();
        egui::PaintCallback {
            rect,
            callback: Arc::new(CallbackFn::new(
                move |info: PaintCallbackInfo, painter: &Painter| {
                    lock(&inner).paint(painter, &info);
                },
            )),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Draws a view of `preview` at `size`, and answers how the mouse used it:
/// primary drag turns the camera, secondary/middle drag pans, the wheel zooms,
/// and a double click resets the view.
pub fn show(ui: &mut egui::Ui, preview: &Preview, size: egui::Vec2) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    if response.dragged_by(egui::PointerButton::Primary) {
        let delta = response.drag_delta();
        preview.turn(delta.x, delta.y);
    } else if response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        let delta = response.drag_delta();
        preview.pan(delta.x, delta.y);
    } else if response.dragged() {
        let delta = response.drag_delta();
        preview.turn(delta.x, delta.y);
    }
    if response.double_clicked() {
        preview.reset_view();
    }
    if response.hovered() {
        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
        if scroll != 0.0 {
            preview.zoom((1.0 - scroll * 0.002).clamp(0.5, 1.5));
        }
    }
    ui.painter().add(preview.callback(rect));
    response
}

/// Snapshot queued on the UI thread for upload on the GL thread.
struct PendingDesignerScene {
    pieces: Vec<PendingSkinnedPiece>,
    weapons: Vec<PendingWeaponPiece>,
    rig: CharacterRigPlayer,
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
}

struct PendingSkinnedPiece {
    mesh: SkinnedMeshData,
    shader: DesignerShaderKind,
    material: DesignerMaterial,
    overlay: bool,
}

struct PendingWeaponPiece {
    slot: OutfitSlot,
    mesh: SkinnedMeshData,
    shader: DesignerShaderKind,
    material: DesignerMaterial,
    attachment: WeaponAttachment,
}

impl PendingDesignerScene {
    fn from_scene(scene: &DesignerScene) -> Self {
        Self {
            pieces: scene
                .pieces
                .iter()
                .map(|p| PendingSkinnedPiece {
                    mesh: p.mesh.clone(),
                    shader: p.shader,
                    material: p.material.clone(),
                    overlay: p.overlay,
                })
                .collect(),
            weapons: scene
                .weapons
                .iter()
                .map(|w| PendingWeaponPiece {
                    slot: w.slot,
                    mesh: w.mesh.clone(),
                    shader: w.shader,
                    material: w.material.clone(),
                    attachment: w.attachment.clone(),
                })
                .collect(),
            rig: scene.rig.clone(),
            bounds_min: scene.bounds_min,
            bounds_max: scene.bounds_max,
        }
    }
}

/// The renderer's own state: the camera, the scene waiting to be uploaded,
/// and every GL object it has made.
struct Inner {
    camera: Camera,
    camera_coords: CameraCoords,
    scene_preset: ScenePreset,
    weapon_stance: WeaponStance,
    use_lightramp: bool,
    designer_mode: bool,
    designer_bounds: ([f32; 3], [f32; 3], [f32; 3]),
    /// The middle and size of the last look, so the view can be put back.
    fit: Option<([f32; 3], f32)>,
    pending: Option<Scene>,
    pending_designer: Option<PendingDesignerScene>,
    notes: Vec<String>,
    parts: Vec<Part>,
    designer_parts: Vec<DesignerPart>,
    weapon_parts: Vec<WeaponRenderPart>,
    rig: CharacterRigPlayer,
    platform_y: f32,
    platform_radius: f32,
    tex_cache: TextureCache,
    programs: Option<Programs>,
    frame: Option<Frame>,
    error: Option<String>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            camera: Camera::default(),
            camera_coords: CameraCoords::default(),
            scene_preset: ScenePreset::Hangar,
            weapon_stance: WeaponStance::Drawn,
            use_lightramp: false,
            designer_mode: false,
            designer_bounds: ([-0.4, 0.0, -0.3], [0.4, 1.8, 0.3], [0.0, 1.62, 0.0]),
            fit: None,
            pending: None,
            pending_designer: None,
            notes: Vec::new(),
            parts: Vec::new(),
            designer_parts: Vec::new(),
            weapon_parts: Vec::new(),
            rig: CharacterRigPlayer::empty(),
            platform_y: 0.0,
            platform_radius: 0.95,
            tex_cache: TextureCache::default(),
            programs: None,
            frame: None,
            error: None,
        }
    }
}

impl Inner {
    fn paint(&mut self, painter: &Painter, info: &PaintCallbackInfo) {
        let gl = painter.gl();
        let viewport = info.viewport_in_pixels();
        let (width, height) = (viewport.width_px, viewport.height_px);
        let region = (viewport.left_px, viewport.from_bottom_px, width, height);
        if width <= 0 || height <= 0 {
            return;
        }
        unsafe {
            if self.programs.is_none() {
                if std::env::var_os("OPENHERO_GL_TRACE").is_some() {
                    let version = gl.version();
                    let renderer = gl.get_parameter_string(glow::RENDERER);
                    eprintln!(
                        "preview: GL {} (embedded {}), {renderer}",
                        version.major * 10 + version.minor,
                        version.is_embedded
                    );
                }
                match Programs::new(gl) {
                    Ok(programs) => self.programs = Some(programs),
                    Err(e) => return self.fail(e),
                }
            }
            if let Some(scene) = self.pending.take()
                && let Err(e) = self.upload(gl, scene)
            {
                return self.fail(e);
            }
            if let Some(designer) = self.pending_designer.take()
                && let Err(e) = self.upload_designer(gl, designer)
            {
                return self.fail(e);
            }
            if let Err(e) = self.frame(gl, width, height) {
                return self.fail(e);
            }
            let Some(frame) = self.frame.as_ref() else {
                return;
            };
            let Some(programs) = self.programs.as_ref() else {
                return;
            };
            if self.designer_mode {
                self.draw_designer(gl, programs, frame);
            } else {
                self.draw(gl, programs, frame);
            }
            self.blit(gl, programs, frame, region);
        }
    }

    fn fail(&mut self, error: String) {
        if self.error.as_deref() != Some(error.as_str()) {
            eprintln!("preview: {error}");
        }
        self.error = Some(error);
    }

    unsafe fn upload(&mut self, gl: &glow::Context, scene: Scene) -> Result<(), String> {
        unsafe {
            for part in self.parts.drain(..) {
                part.delete(gl);
            }
            for part in self.designer_parts.drain(..) {
                part.delete(gl);
            }
            for part in self.weapon_parts.drain(..) {
                part.mesh.delete(gl);
            }
            self.tex_cache.retain_none(gl);
            for piece in scene.pieces {
                self.parts.push(Part::new(gl, &piece)?);
            }
        }
        Ok(())
    }

    unsafe fn upload_designer(
        &mut self,
        gl: &glow::Context,
        scene: PendingDesignerScene,
    ) -> Result<(), String> {
        unsafe {
            for part in self.parts.drain(..) {
                part.delete(gl);
            }
            for part in self.designer_parts.drain(..) {
                part.delete(gl);
            }
            for part in self.weapon_parts.drain(..) {
                part.mesh.delete(gl);
            }
            self.tex_cache.begin_frame();

            for piece in scene.pieces {
                let uploaded_mesh = UploadedMesh::new(gl, &piece.mesh, &scene.rig.bone_matrices)?;
                let mat = UploadedMaterial::new(gl, &piece.material, &mut self.tex_cache)?;
                self.designer_parts.push(DesignerPart {
                    mesh: uploaded_mesh,
                    shader: piece.shader,
                    material: mat,
                    overlay: piece.overlay,
                });
            }

            for weapon in scene.weapons {
                let uploaded_mesh = UploadedMesh::new(gl, &weapon.mesh, &scene.rig.bone_matrices)?;
                let mat = UploadedMaterial::new(gl, &weapon.material, &mut self.tex_cache)?;
                self.weapon_parts.push(WeaponRenderPart {
                    slot: weapon.slot,
                    mesh: uploaded_mesh,
                    shader: weapon.shader,
                    material: mat,
                    attachment: weapon.attachment,
                });
            }

            self.tex_cache.sweep_unused(gl);
            self.rig = scene.rig;
            self.platform_y = if scene.bounds_min[1].is_finite() {
                scene.bounds_min[1]
            } else {
                0.0
            };
            let span_x = (scene.bounds_max[0] - scene.bounds_min[0]).abs();
            let span_z = (scene.bounds_max[2] - scene.bounds_min[2]).abs();
            let span = span_x.max(span_z);
            self.platform_radius = if span.is_finite() && span > 0.0 {
                (span * 0.72).clamp(0.75, 1.55)
            } else {
                0.95
            };
        }
        Ok(())
    }

    unsafe fn frame(&mut self, gl: &glow::Context, width: i32, height: i32) -> Result<(), String> {
        let current = self
            .frame
            .as_ref()
            .is_some_and(|frame| frame.width == width && frame.height == height);
        if current {
            return Ok(());
        }
        if std::env::var_os("OPENHERO_GL_TRACE").is_some() {
            eprintln!("preview: panel {width}x{height} px");
        }
        unsafe {
            if let Some(old) = self.frame.take() {
                old.delete(gl);
            }
            self.frame = Some(Frame::new(gl, width, height)?);
        }
        Ok(())
    }

    unsafe fn draw(&self, gl: &glow::Context, programs: &Programs, frame: &Frame) {
        let view = self.camera.view();
        let aspect = frame.width as f32 / frame.height.max(1) as f32;
        let projection = perspective(DEFAULT_FOV_RAD, aspect, 0.02, 500.0);
        let mvp = multiply(&projection, &view);
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame.fbo));
            gl.disable(glow::SCISSOR_TEST);
            gl.viewport(0, 0, frame.width, frame.height);
            gl.clear_color(0.13, 0.14, 0.16, 1.0);
            gl.clear_depth_f32(1.0);
            gl.depth_mask(true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            if self.parts.is_empty() {
                return;
            }
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.front_face(glow::CCW);
            gl.use_program(Some(programs.mesh));
            gl.uniform_matrix_4_f32_slice(programs.u_mvp.as_ref(), false, &mvp);
            let has_texture = &programs.u_has_texture;
            let has_normal = &programs.u_has_normal;
            let has_roughness = &programs.u_has_roughness;
            let unlit = &programs.u_unlit;
            let cut = &programs.u_cut;
            let eye = self.camera.eye();
            gl.uniform_3_f32(programs.u_eye.as_ref(), eye[0], eye[1], eye[2]);
            gl.uniform_1_i32(programs.u_texture.as_ref(), 0);
            gl.uniform_1_i32(programs.u_normal.as_ref(), 1);
            gl.uniform_1_i32(programs.u_roughness.as_ref(), 2);
            gl.active_texture(glow::TEXTURE0);
            for blended in [false, true] {
                for part in self.parts.iter().filter(|part| part.blended == blended) {
                    if part.two_sided {
                        gl.disable(glow::CULL_FACE);
                    } else {
                        gl.enable(glow::CULL_FACE);
                        gl.cull_face(glow::BACK);
                    }
                    if blended {
                        gl.enable(glow::BLEND);
                        gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                        gl.depth_mask(false);
                    } else {
                        gl.disable(glow::BLEND);
                        gl.depth_mask(true);
                    }
                    if part.overlay {
                        gl.enable(glow::POLYGON_OFFSET_FILL);
                        gl.polygon_offset(-1.0, -2.0);
                    } else {
                        gl.disable(glow::POLYGON_OFFSET_FILL);
                    }
                    gl.uniform_1_i32(has_texture.as_ref(), i32::from(part.texture.is_some()));
                    gl.uniform_1_i32(has_normal.as_ref(), i32::from(part.normal.is_some()));
                    gl.uniform_1_i32(has_roughness.as_ref(), i32::from(part.roughness.is_some()));
                    gl.uniform_1_i32(unlit.as_ref(), i32::from(part.unlit));
                    gl.uniform_1_f32(cut.as_ref(), part.cut.unwrap_or(0.0));
                    gl.bind_texture(glow::TEXTURE_2D, part.texture);
                    gl.active_texture(glow::TEXTURE1);
                    gl.bind_texture(glow::TEXTURE_2D, part.normal);
                    gl.active_texture(glow::TEXTURE2);
                    gl.bind_texture(glow::TEXTURE_2D, part.roughness);
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_vertex_array(Some(part.vao));
                    gl.draw_elements(glow::TRIANGLES, part.count, glow::UNSIGNED_INT, 0);
                }
            }
            gl.disable(glow::BLEND);
            gl.disable(glow::POLYGON_OFFSET_FILL);
            gl.depth_mask(true);
        }
    }

    unsafe fn draw_designer(&self, gl: &glow::Context, programs: &Programs, frame: &Frame) {
        let view = self.camera.view();
        let aspect = frame.width as f32 / frame.height.max(1) as f32;
        let projection = perspective(DEFAULT_FOV_RAD, aspect, 0.02, 500.0);
        let view_proj = multiply(&projection, &view);
        let eye = self.camera.eye();
        let lighting = lighting_for_preset(self.scene_preset);
        let identity = GlamMat4::IDENTITY.to_cols_array();

        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame.fbo));
            gl.disable(glow::SCISSOR_TEST);
            gl.viewport(0, 0, frame.width, frame.height);
            gl.clear_color(
                lighting.backdrop_bottom[0],
                lighting.backdrop_bottom[1],
                lighting.backdrop_bottom[2],
                1.0,
            );
            gl.clear_depth_f32(1.0);
            gl.depth_mask(true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);

            // 1. Backdrop gradient pass.
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.depth_mask(false);
            gl.use_program(Some(programs.backdrop.program));
            gl.uniform_3_f32(
                programs.backdrop.u_top.as_ref(),
                lighting.backdrop_top[0],
                lighting.backdrop_top[1],
                lighting.backdrop_top[2],
            );
            gl.uniform_3_f32(
                programs.backdrop.u_bottom.as_ref(),
                lighting.backdrop_bottom[0],
                lighting.backdrop_bottom[1],
                lighting.backdrop_bottom[2],
            );
            gl.bind_vertex_array(Some(programs.quad));
            gl.draw_arrays(glow::TRIANGLES, 0, 6);

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.front_face(glow::CCW);

            // 2. Ground platform disc under character feet.
            let disc_model =
                GlamMat4::from_translation(Vec3::new(0.0, self.platform_y - 0.002, 0.0))
                    * GlamMat4::from_scale(Vec3::new(
                        self.platform_radius,
                        1.0,
                        self.platform_radius,
                    ));
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.depth_mask(false);
            gl.disable(glow::CULL_FACE);
            gl.use_program(Some(programs.platform.program));
            gl.uniform_matrix_4_f32_slice(
                programs.platform.u_model.as_ref(),
                false,
                &disc_model.to_cols_array(),
            );
            gl.uniform_matrix_4_f32_slice(
                programs.platform.u_view_proj.as_ref(),
                false,
                &view_proj,
            );
            gl.uniform_3_f32(
                programs.platform.u_platform_color.as_ref(),
                lighting.platform_color[0],
                lighting.platform_color[1],
                lighting.platform_color[2],
            );
            gl.bind_vertex_array(Some(programs.disc.vao));
            gl.draw_elements(glow::TRIANGLES, programs.disc.count, glow::UNSIGNED_INT, 0);

            if self.designer_parts.is_empty() && self.weapon_parts.is_empty() {
                gl.disable(glow::BLEND);
                gl.depth_mask(true);
                return;
            }

            // Bind BonePalette UBO at binding 0.
            gl.bind_buffer_base(
                glow::UNIFORM_BUFFER,
                BONE_UBO_BINDING,
                Some(programs.bone_ubo),
            );

            // 3. Character & armor meshes (opaque first, then blended).
            for blended in [false, true] {
                for part in self
                    .designer_parts
                    .iter()
                    .filter(|p| p.material.blended == blended)
                {
                    self.draw_designer_mesh(
                        gl,
                        programs,
                        &part.mesh,
                        part.shader,
                        &part.material,
                        part.overlay,
                        &identity,
                        &view_proj,
                        eye,
                        &lighting,
                        blended,
                    );
                }
            }

            // 4. Attached weapon hilts (solid pass, then blended).
            let drawn_weapons = self.weapon_stance == WeaponStance::Drawn;
            for blended in [false, true] {
                for weapon in self
                    .weapon_parts
                    .iter()
                    .filter(|w| w.material.blended == blended)
                {
                    let socket =
                        self.resolve_weapon_socket(&weapon.attachment, weapon.slot, drawn_weapons);
                    let model_arr = socket.to_cols_array();
                    self.draw_designer_mesh(
                        gl,
                        programs,
                        &weapon.mesh,
                        weapon.shader,
                        &weapon.material,
                        false,
                        &model_arr,
                        &view_proj,
                        eye,
                        &lighting,
                        blended,
                    );
                }
            }

            // 5. Lightsaber blade core + outer additive glow when stance == Drawn.
            if drawn_weapons && !self.weapon_parts.is_empty() {
                self.draw_saber_blades(gl, programs, &view_proj, eye);
            }

            gl.disable(glow::BLEND);
            gl.disable(glow::POLYGON_OFFSET_FILL);
            gl.depth_mask(true);
            gl.bind_vertex_array(None);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, BONE_UBO_BINDING, None);
            gl.active_texture(glow::TEXTURE0);
        }
    }

    fn resolve_weapon_socket(
        &self,
        att: &WeaponAttachment,
        slot: OutfitSlot,
        drawn: bool,
    ) -> GlamMat4 {
        let bone = if drawn {
            att.drawn_bone.as_str()
        } else {
            att.stowed_bone
                .as_deref()
                .unwrap_or(att.drawn_bone.as_str())
        };
        self.rig.bone_transform(bone).unwrap_or_else(|| match slot {
            OutfitSlot::Offhand => self.rig.left_hand,
            _ => self.rig.right_hand,
        })
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_designer_mesh(
        &self,
        gl: &glow::Context,
        programs: &Programs,
        mesh: &UploadedMesh,
        shader_kind: DesignerShaderKind,
        mat: &UploadedMaterial,
        overlay: bool,
        model: &[f32; 16],
        view_proj: &Mat4,
        eye: [f32; 3],
        lighting: &SceneLighting,
        blended: bool,
    ) {
        let prog = programs.for_designer_shader(shader_kind);
        unsafe {
            if mat.two_sided {
                gl.disable(glow::CULL_FACE);
            } else {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(glow::BACK);
            }
            if blended {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.depth_mask(false);
            } else {
                gl.disable(glow::BLEND);
                gl.depth_mask(true);
            }
            if overlay {
                gl.enable(glow::POLYGON_OFFSET_FILL);
                gl.polygon_offset(-1.0, -2.0);
            } else {
                gl.disable(glow::POLYGON_OFFSET_FILL);
            }

            if mesh.has_skin && !mesh.used_bones.is_empty() {
                let mut palette = [GlamMat4::IDENTITY.to_cols_array(); MAX_BONE_PALETTE];
                let count = mesh.used_bones.len().min(MAX_BONE_PALETTE);
                for (i, &global_idx) in mesh.used_bones.iter().take(count).enumerate() {
                    if let Some(m) = self.rig.bone_matrices.get(global_idx as usize) {
                        palette[i] = m.to_cols_array();
                    }
                }
                gl.bind_buffer(glow::UNIFORM_BUFFER, Some(programs.bone_ubo));
                let byte_len = count * 16;
                let flat: &[f32] = std::slice::from_raw_parts(palette.as_ptr().cast(), byte_len);
                gl.buffer_sub_data_u8_slice(glow::UNIFORM_BUFFER, 0, floats(flat));
            }

            gl.use_program(Some(prog.program));
            prog.bind_common(
                gl,
                model,
                view_proj,
                mesh.has_skin && !mesh.used_bones.is_empty(),
                eye,
                lighting,
                mat,
                self.use_lightramp,
            );

            gl.bind_vertex_array(Some(mesh.vao));
            gl.draw_elements(glow::TRIANGLES, mesh.count, glow::UNSIGNED_INT, 0);
        }
    }

    unsafe fn draw_saber_blades(
        &self,
        gl: &glow::Context,
        programs: &Programs,
        view_proj: &Mat4,
        eye: [f32; 3],
    ) {
        // Deduplicate blades per weapon item/slot if weapon has multiple submeshes.
        let mut seen = Vec::new();
        let prog = &programs.saber;
        unsafe {
            gl.use_program(Some(prog.program));
            gl.uniform_matrix_4_f32_slice(prog.u_view_proj.as_ref(), false, view_proj);
            gl.uniform_3_f32(prog.u_eye.as_ref(), eye[0], eye[1], eye[2]);
            gl.disable(glow::CULL_FACE);

            // Pass 1: inner bright core (opaque).
            gl.disable(glow::BLEND);
            gl.depth_mask(true);
            gl.uniform_1_f32(prog.u_is_glow_pass.as_ref(), 0.0);

            for weapon in &self.weapon_parts {
                let key = (weapon.slot, weapon.attachment.item_id);
                if seen.contains(&key) || weapon.attachment.blades.is_empty() {
                    continue;
                }
                seen.push(key);
                let socket = self.resolve_weapon_socket(&weapon.attachment, weapon.slot, true);
                for blade in &weapon.attachment.blades {
                    let m = saber_blade_model_matrix(socket, blade, blade.core_radius);
                    gl.uniform_matrix_4_f32_slice(prog.u_model.as_ref(), false, &m.to_cols_array());
                    gl.uniform_3_f32(
                        prog.u_core_color.as_ref(),
                        blade.core_color[0],
                        blade.core_color[1],
                        blade.core_color[2],
                    );
                    gl.uniform_3_f32(
                        prog.u_glow_color.as_ref(),
                        blade.glow_color[0],
                        blade.glow_color[1],
                        blade.glow_color[2],
                    );
                    gl.bind_vertex_array(Some(programs.capsule.vao));
                    gl.draw_elements(
                        glow::TRIANGLES,
                        programs.capsule.count,
                        glow::UNSIGNED_INT,
                        0,
                    );
                }
            }

            // Pass 2: outer additive crystal glow aura.
            seen.clear();
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE);
            gl.depth_mask(false);
            gl.uniform_1_f32(prog.u_is_glow_pass.as_ref(), 1.0);

            for weapon in &self.weapon_parts {
                let key = (weapon.slot, weapon.attachment.item_id);
                if seen.contains(&key) || weapon.attachment.blades.is_empty() {
                    continue;
                }
                seen.push(key);
                let socket = self.resolve_weapon_socket(&weapon.attachment, weapon.slot, true);
                for blade in &weapon.attachment.blades {
                    let m = saber_blade_model_matrix(socket, blade, blade.glow_radius);
                    gl.uniform_matrix_4_f32_slice(prog.u_model.as_ref(), false, &m.to_cols_array());
                    gl.uniform_3_f32(
                        prog.u_core_color.as_ref(),
                        blade.core_color[0],
                        blade.core_color[1],
                        blade.core_color[2],
                    );
                    gl.uniform_3_f32(
                        prog.u_glow_color.as_ref(),
                        blade.glow_color[0],
                        blade.glow_color[1],
                        blade.glow_color[2],
                    );
                    gl.bind_vertex_array(Some(programs.capsule.vao));
                    gl.draw_elements(
                        glow::TRIANGLES,
                        programs.capsule.count,
                        glow::UNSIGNED_INT,
                        0,
                    );
                }
            }
        }
    }

    unsafe fn blit(
        &self,
        gl: &glow::Context,
        programs: &Programs,
        frame: &Frame,
        region: (i32, i32, i32, i32),
    ) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.enable(glow::SCISSOR_TEST);
            gl.viewport(region.0, region.1, region.2, region.3);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.use_program(Some(programs.blit));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(frame.colour));
            gl.uniform_1_i32(programs.u_image.as_ref(), 0);
            gl.bind_vertex_array(Some(programs.quad));
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
        }
    }
}

/// Computes the world-space model matrix for a lightsaber blade capsule of
/// `radius` in metres from its hilt `socket` and [`SaberBladeSpec`].
pub fn saber_blade_model_matrix(socket: GlamMat4, blade: &SaberBladeSpec, radius: f32) -> GlamMat4 {
    let origin = Vec3::from_array(blade.origin);
    let dir = Vec3::from_array(blade.direction).normalize_or(Vec3::Y);
    let rot = Quat::from_rotation_arc(Vec3::Y, dir);
    let len = blade.length.max(0.05);
    let r = radius.max(0.002);
    let local = GlamMat4::from_translation(origin)
        * GlamMat4::from_quat(rot)
        * GlamMat4::from_scale(Vec3::new(r, len, r));
    socket * local
}

/// Bounded texture cache keyed by `(Arc::as_ptr, linear)` so shared maps upload once.
#[derive(Default)]
struct TextureCache {
    entries: HashMap<(usize, bool), TextureCacheEntry>,
    generation: u64,
}

struct TextureCacheEntry {
    _keep: Arc<Texture>,
    handle: glow::Texture,
    last_used: u64,
}

impl TextureCache {
    fn begin_frame(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    unsafe fn get_or_upload(
        &mut self,
        gl: &glow::Context,
        tex: &Arc<Texture>,
        linear: bool,
    ) -> Result<glow::Texture, String> {
        let key = (Arc::as_ptr(tex) as usize, linear);
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = self.generation;
            return Ok(entry.handle);
        }
        let handle = unsafe { upload_texture(gl, tex, linear)? };
        self.entries.insert(
            key,
            TextureCacheEntry {
                _keep: Arc::clone(tex),
                handle,
                last_used: self.generation,
            },
        );
        Ok(handle)
    }

    unsafe fn sweep_unused(&mut self, gl: &glow::Context) {
        let current = self.generation;
        let stale: Vec<(usize, bool)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.last_used != current)
            .map(|(k, _)| *k)
            .collect();
        for key in stale {
            if let Some(entry) = self.entries.remove(&key) {
                unsafe { gl.delete_texture(entry.handle) };
            }
        }
    }

    unsafe fn retain_none(&mut self, gl: &glow::Context) {
        for (_, entry) in self.entries.drain() {
            unsafe { gl.delete_texture(entry.handle) };
        }
    }
}

/// Legacy single-pass piece upload.
struct Part {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    count: i32,
    texture: Option<glow::Texture>,
    normal: Option<glow::Texture>,
    roughness: Option<glow::Texture>,
    cut: Option<f32>,
    blended: bool,
    two_sided: bool,
    unlit: bool,
    overlay: bool,
}

impl Part {
    unsafe fn new(gl: &glow::Context, piece: &crate::scene::Piece) -> Result<Self, String> {
        let vertices = piece.positions.len() / 3;
        let mut data = Vec::with_capacity(vertices * 8);
        for vertex in 0..vertices {
            for at in 0..3 {
                data.push(piece.positions[vertex * 3 + at]);
            }
            for at in 0..3 {
                data.push(piece.normals.get(vertex * 3 + at).copied().unwrap_or(0.0));
            }
            data.push(piece.uvs.get(vertex * 2).copied().unwrap_or(0.0));
            data.push(piece.uvs.get(vertex * 2 + 1).copied().unwrap_or(0.0));
        }
        let (vao, vbo, ebo) = unsafe {
            let vao = gl.create_vertex_array().map_err(|e| e.to_string())?;
            let vbo = gl.create_buffer().map_err(|e| e.to_string())?;
            let ebo = gl.create_buffer().map_err(|e| e.to_string())?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, floats(&data), glow::STATIC_DRAW);
            let stride = 8 * std::mem::size_of::<f32>() as i32;
            for (at, size, offset) in [(0, 3, 0), (1, 3, 12), (2, 2, 24)] {
                gl.enable_vertex_attrib_array(at);
                gl.vertex_attrib_pointer_f32(at, size, glow::FLOAT, false, stride, offset);
            }
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
            gl.buffer_data_u8_slice(
                glow::ELEMENT_ARRAY_BUFFER,
                integers(&piece.indices),
                glow::STATIC_DRAW,
            );
            gl.bind_vertex_array(None);
            (vao, vbo, ebo)
        };
        let texture = match &piece.look.texture {
            Some(texture) => Some(unsafe { upload_texture(gl, texture, false)? }),
            None => None,
        };
        let normal = match &piece.look.normal {
            Some(texture) => Some(unsafe { upload_texture(gl, texture, true)? }),
            None => None,
        };
        let roughness = match &piece.look.roughness {
            Some(texture) => Some(unsafe { upload_texture(gl, texture, true)? }),
            None => None,
        };
        Ok(Part {
            vao,
            vbo,
            ebo,
            count: piece.indices.len() as i32,
            texture,
            normal,
            roughness,
            cut: piece.look.cut,
            blended: piece.look.blended,
            two_sided: piece.look.two_sided,
            unlit: piece.look.unlit,
            overlay: piece.overlay,
        })
    }

    unsafe fn delete(self, gl: &glow::Context) {
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_buffer(self.vbo);
            gl.delete_buffer(self.ebo);
            for texture in [self.texture, self.normal, self.roughness]
                .into_iter()
                .flatten()
            {
                gl.delete_texture(texture);
            }
        }
    }
}

struct UploadedMesh {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    count: i32,
    used_bones: Vec<u16>,
    has_skin: bool,
}

impl UploadedMesh {
    unsafe fn new(
        gl: &glow::Context,
        mesh: &SkinnedMeshData,
        rig_bones: &[GlamMat4],
    ) -> Result<Self, String> {
        let vertices = mesh.positions.len();
        let gpu_skinned = mesh.has_skin
            && !mesh.used_bones.is_empty()
            && mesh.used_bones.len() <= MAX_BONE_PALETTE;
        let cpu_fallback =
            mesh.has_skin && mesh.used_bones.len() > MAX_BONE_PALETTE && !rig_bones.is_empty();

        let (positions, normals) = if cpu_fallback {
            mesh.skin_positions_and_normals(rig_bones)
        } else {
            (mesh.positions.clone(), mesh.normals.clone())
        };

        // 22 floats per vertex: pos(3), norm(3), tangent(4), uv0(2), uv1(2), bone_idx(4), bone_w(4).
        let mut data = Vec::with_capacity(vertices * 22);
        for i in 0..vertices {
            let p = positions[i];
            let n = normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            let t = mesh
                .tangents
                .get(i)
                .copied()
                .unwrap_or([1.0, 0.0, 0.0, 1.0]);
            let uv0 = mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
            let uv1 = mesh.uvs1.get(i).copied().unwrap_or(uv0);
            let bi = if gpu_skinned {
                mesh.local_bone_indices.get(i).copied().unwrap_or([0; 4])
            } else {
                [0; 4]
            };
            let bw = if gpu_skinned {
                mesh.bone_weights.get(i).copied().unwrap_or([0.0; 4])
            } else {
                [0.0; 4]
            };
            data.extend_from_slice(&p);
            data.extend_from_slice(&n);
            data.extend_from_slice(&t);
            data.extend_from_slice(&uv0);
            data.extend_from_slice(&uv1);
            data.extend_from_slice(&[
                f32::from(bi[0]),
                f32::from(bi[1]),
                f32::from(bi[2]),
                f32::from(bi[3]),
            ]);
            data.extend_from_slice(&bw);
        }

        let (vao, vbo, ebo) = unsafe {
            let vao = gl.create_vertex_array().map_err(|e| e.to_string())?;
            let vbo = gl.create_buffer().map_err(|e| e.to_string())?;
            let ebo = gl.create_buffer().map_err(|e| e.to_string())?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, floats(&data), glow::STATIC_DRAW);
            let stride = 22 * std::mem::size_of::<f32>() as i32;
            for (loc, size, offset) in [
                (0, 3, 0),
                (1, 3, 12),
                (2, 4, 24),
                (3, 2, 40),
                (4, 2, 48),
                (5, 4, 56),
                (6, 4, 72),
            ] {
                gl.enable_vertex_attrib_array(loc);
                gl.vertex_attrib_pointer_f32(loc, size, glow::FLOAT, false, stride, offset);
            }
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
            gl.buffer_data_u8_slice(
                glow::ELEMENT_ARRAY_BUFFER,
                integers(&mesh.indices),
                glow::STATIC_DRAW,
            );
            gl.bind_vertex_array(None);
            (vao, vbo, ebo)
        };

        Ok(Self {
            vao,
            vbo,
            ebo,
            count: mesh.indices.len() as i32,
            used_bones: if gpu_skinned {
                mesh.used_bones.clone()
            } else {
                Vec::new()
            },
            has_skin: gpu_skinned,
        })
    }

    unsafe fn delete(self, gl: &glow::Context) {
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_buffer(self.vbo);
            gl.delete_buffer(self.ebo);
        }
    }
}

struct UploadedMaterial {
    diffuse: Option<glow::Texture>,
    normal: Option<glow::Texture>,
    specular: Option<glow::Texture>,
    roughness: Option<glow::Texture>,
    emissive: Option<glow::Texture>,
    lightramp: Option<glow::Texture>,
    palette_mask: Option<glow::Texture>,
    direction_map: Option<glow::Texture>,
    raw_rotation: Option<glow::Texture>,
    age_map: Option<glow::Texture>,
    complexion: Option<glow::Texture>,
    cosmetics: Option<glow::Texture>,
    facepaint: Option<glow::Texture>,
    primary_palette: Option<PaletteParams>,
    secondary_palette: Option<PaletteParams>,
    metallic_factor: f32,
    roughness_factor: f32,
    tint_color: [f32; 4],
    hair_color: Option<[f32; 3]>,
    eye_color: Option<[f32; 3]>,
    flush_tone: [f32; 3],
    flesh_brightness: f32,
    rim_width: f32,
    rim_strength: f32,
    cut: Option<f32>,
    blended: bool,
    two_sided: bool,
    unlit: bool,
}

impl UploadedMaterial {
    unsafe fn new(
        gl: &glow::Context,
        mat: &DesignerMaterial,
        cache: &mut TextureCache,
    ) -> Result<Self, String> {
        let upload_opt = |tex: &Option<Arc<Texture>>,
                          linear: bool,
                          cache: &mut TextureCache|
         -> Result<Option<glow::Texture>, String> {
            match tex {
                Some(t) => unsafe { cache.get_or_upload(gl, t, linear).map(Some) },
                None => Ok(None),
            }
        };
        let u8_to_rgb = |rgb: [u8; 3]| -> [f32; 3] {
            [
                f32::from(rgb[0]) / 255.0,
                f32::from(rgb[1]) / 255.0,
                f32::from(rgb[2]) / 255.0,
            ]
        };
        Ok(Self {
            diffuse: upload_opt(&mat.diffuse, false, cache)?,
            normal: upload_opt(&mat.normal, true, cache)?,
            specular: upload_opt(&mat.specular, true, cache)?,
            roughness: upload_opt(&mat.roughness, true, cache)?,
            emissive: upload_opt(&mat.emissive, false, cache)?,
            lightramp: upload_opt(&mat.lightramp, true, cache)?,
            palette_mask: upload_opt(&mat.palette_mask, true, cache)?,
            direction_map: upload_opt(&mat.direction_map, true, cache)?,
            raw_rotation: upload_opt(&mat.raw_rotation, true, cache)?,
            age_map: upload_opt(&mat.age_map, true, cache)?,
            complexion: upload_opt(&mat.complexion, false, cache)?,
            cosmetics: upload_opt(&mat.cosmetics, false, cache)?,
            facepaint: upload_opt(&mat.facepaint, false, cache)?,
            primary_palette: mat.primary_palette,
            secondary_palette: mat.secondary_palette,
            metallic_factor: mat.metallic_factor,
            roughness_factor: mat.roughness_factor,
            tint_color: mat.tint_color,
            hair_color: mat.hair_color.map(u8_to_rgb),
            eye_color: mat.eye_color.map(u8_to_rgb),
            flush_tone: mat.flush_tone,
            flesh_brightness: mat.flesh_brightness,
            rim_width: mat.rim_width,
            rim_strength: mat.rim_strength,
            cut: mat.cut,
            blended: mat.blended,
            two_sided: mat.two_sided,
            unlit: mat.unlit,
        })
    }
}

struct DesignerPart {
    mesh: UploadedMesh,
    shader: DesignerShaderKind,
    material: UploadedMaterial,
    overlay: bool,
}

impl DesignerPart {
    unsafe fn delete(self, gl: &glow::Context) {
        unsafe { self.mesh.delete(gl) };
    }
}

struct WeaponRenderPart {
    slot: OutfitSlot,
    mesh: UploadedMesh,
    shader: DesignerShaderKind,
    material: UploadedMaterial,
    attachment: WeaponAttachment,
}

/// Uploads a `Texture` to OpenGL, using `SRGB8_ALPHA8` for colour maps and
/// `RGBA8` for linear data maps (normals, roughness, palette masks, LUTs).
unsafe fn upload_texture(
    gl: &glow::Context,
    texture: &Texture,
    linear: bool,
) -> Result<glow::Texture, String> {
    unsafe {
        let handle = gl.create_texture().map_err(|e| e.to_string())?;
        gl.bind_texture(glow::TEXTURE_2D, Some(handle));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        let internal = if linear {
            glow::RGBA8 as i32
        } else {
            glow::SRGB8_ALPHA8 as i32
        };
        let (w, h, data) = if texture.width > 0
            && texture.height > 0
            && texture.rgba.len() >= (texture.width as usize) * (texture.height as usize) * 4
        {
            (
                texture.width as i32,
                texture.height as i32,
                texture.rgba.as_slice(),
            )
        } else {
            (1, 1, &[255u8, 255, 255, 255][..])
        };
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            internal,
            w,
            h,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(data)),
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
        Ok(handle)
    }
}

struct Frame {
    fbo: glow::Framebuffer,
    colour: glow::Texture,
    depth: glow::Renderbuffer,
    width: i32,
    height: i32,
}

impl Frame {
    unsafe fn new(gl: &glow::Context, width: i32, height: i32) -> Result<Self, String> {
        unsafe {
            let fbo = gl.create_framebuffer().map_err(|e| e.to_string())?;
            let colour = gl.create_texture().map_err(|e| e.to_string())?;
            gl.bind_texture(glow::TEXTURE_2D, Some(colour));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                width,
                height,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            let depth = gl.create_renderbuffer().map_err(|e| e.to_string())?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, width, height);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(colour),
                0,
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            if status != glow::FRAMEBUFFER_COMPLETE {
                gl.delete_framebuffer(fbo);
                gl.delete_texture(colour);
                gl.delete_renderbuffer(depth);
                return Err(format!(
                    "the preview's offscreen buffer is not complete ({status:#x})"
                ));
            }
            Ok(Frame {
                fbo,
                colour,
                depth,
                width,
                height,
            })
        }
    }

    unsafe fn delete(self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.fbo);
            gl.delete_texture(self.colour);
            gl.delete_renderbuffer(self.depth);
        }
    }
}

struct StaticMesh {
    vao: glow::VertexArray,
    _vbo: glow::Buffer,
    _ebo: glow::Buffer,
    count: i32,
}

struct CharacterShaderProgram {
    program: glow::Program,
    u_model: Option<glow::UniformLocation>,
    u_view_proj: Option<glow::UniformLocation>,
    u_has_skin: Option<glow::UniformLocation>,
    u_eye: Option<glow::UniformLocation>,
    u_key_dir: Option<glow::UniformLocation>,
    u_key_color: Option<glow::UniformLocation>,
    u_fill_dir: Option<glow::UniformLocation>,
    u_fill_color: Option<glow::UniformLocation>,
    u_rim_dir: Option<glow::UniformLocation>,
    u_rim_color: Option<glow::UniformLocation>,
    u_sky_color: Option<glow::UniformLocation>,
    u_ground_color: Option<glow::UniformLocation>,
    u_exposure: Option<glow::UniformLocation>,
    u_diffuse: Option<glow::UniformLocation>,
    u_normal: Option<glow::UniformLocation>,
    u_specular: Option<glow::UniformLocation>,
    u_roughness: Option<glow::UniformLocation>,
    u_emissive: Option<glow::UniformLocation>,
    u_lightramp: Option<glow::UniformLocation>,
    u_palette_mask: Option<glow::UniformLocation>,
    u_direction_map: Option<glow::UniformLocation>,
    u_raw_rotation: Option<glow::UniformLocation>,
    u_age_map: Option<glow::UniformLocation>,
    u_complexion: Option<glow::UniformLocation>,
    u_cosmetics: Option<glow::UniformLocation>,
    u_facepaint: Option<glow::UniformLocation>,
    u_has_diffuse: Option<glow::UniformLocation>,
    u_has_normal: Option<glow::UniformLocation>,
    u_has_specular: Option<glow::UniformLocation>,
    u_has_roughness: Option<glow::UniformLocation>,
    u_has_emissive: Option<glow::UniformLocation>,
    u_has_lightramp: Option<glow::UniformLocation>,
    u_use_lightramp: Option<glow::UniformLocation>,
    u_has_palette_mask: Option<glow::UniformLocation>,
    u_has_direction_map: Option<glow::UniformLocation>,
    u_has_raw_rotation: Option<glow::UniformLocation>,
    u_has_age_map: Option<glow::UniformLocation>,
    u_has_complexion: Option<glow::UniformLocation>,
    u_has_cosmetics: Option<glow::UniformLocation>,
    u_has_facepaint: Option<glow::UniformLocation>,
    u_face_layers_baked: Option<glow::UniformLocation>,
    u_cut: Option<glow::UniformLocation>,
    u_unlit: Option<glow::UniformLocation>,
    u_tint_color: Option<glow::UniformLocation>,
    u_rim_width: Option<glow::UniformLocation>,
    u_rim_strength: Option<glow::UniformLocation>,
    u_flush_tone: Option<glow::UniformLocation>,
    u_flesh_brightness: Option<glow::UniformLocation>,
    u_metallic_factor: Option<glow::UniformLocation>,
    u_roughness_factor: Option<glow::UniformLocation>,
    u_diffuse_recolored: Option<glow::UniformLocation>,
    u_has_primary_palette: Option<glow::UniformLocation>,
    u_has_secondary_palette: Option<glow::UniformLocation>,
    u_pri_hsbc: Option<glow::UniformLocation>,
    u_pri_spec: Option<glow::UniformLocation>,
    u_pri_metal_spec: Option<glow::UniformLocation>,
    u_pri_car_paint: Option<glow::UniformLocation>,
    u_pri_metal_adj: Option<glow::UniformLocation>,
    u_pri_env_adj: Option<glow::UniformLocation>,
    u_sec_hsbc: Option<glow::UniformLocation>,
    u_sec_spec: Option<glow::UniformLocation>,
    u_sec_metal_spec: Option<glow::UniformLocation>,
    u_sec_car_paint: Option<glow::UniformLocation>,
    u_sec_metal_adj: Option<glow::UniformLocation>,
    u_sec_env_adj: Option<glow::UniformLocation>,
    u_hair_color: Option<glow::UniformLocation>,
    u_has_hair_color: Option<glow::UniformLocation>,
    u_eye_color: Option<glow::UniformLocation>,
    u_has_eye_color: Option<glow::UniformLocation>,
}

impl CharacterShaderProgram {
    unsafe fn compile(gl: &glow::Context, kind: ShaderProgramKind) -> Result<Self, String> {
        let (vert_body, frag_body) = kind.sources();
        unsafe {
            let prog = program(gl, vert_body, frag_body)?;
            if let Some(block_idx) = gl.get_uniform_block_index(prog, "BonePalette") {
                gl.uniform_block_binding(prog, block_idx, BONE_UBO_BINDING);
            }
            let loc = |name: &str| gl.get_uniform_location(prog, name);
            Ok(Self {
                program: prog,
                u_model: loc("u_model"),
                u_view_proj: loc("u_view_proj"),
                u_has_skin: loc("u_has_skin"),
                u_eye: loc("u_eye"),
                u_key_dir: loc("u_key_dir"),
                u_key_color: loc("u_key_color"),
                u_fill_dir: loc("u_fill_dir"),
                u_fill_color: loc("u_fill_color"),
                u_rim_dir: loc("u_rim_dir"),
                u_rim_color: loc("u_rim_color"),
                u_sky_color: loc("u_sky_color"),
                u_ground_color: loc("u_ground_color"),
                u_exposure: loc("u_exposure"),
                u_diffuse: loc("u_diffuse"),
                u_normal: loc("u_normal"),
                u_specular: loc("u_specular"),
                u_roughness: loc("u_roughness"),
                u_emissive: loc("u_emissive"),
                u_lightramp: loc("u_lightramp"),
                u_palette_mask: loc("u_palette_mask"),
                u_direction_map: loc("u_direction_map"),
                u_raw_rotation: loc("u_raw_rotation"),
                u_age_map: loc("u_age_map"),
                u_complexion: loc("u_complexion"),
                u_cosmetics: loc("u_cosmetics"),
                u_facepaint: loc("u_facepaint"),
                u_has_diffuse: loc("u_has_diffuse"),
                u_has_normal: loc("u_has_normal"),
                u_has_specular: loc("u_has_specular"),
                u_has_roughness: loc("u_has_roughness"),
                u_has_emissive: loc("u_has_emissive"),
                u_has_lightramp: loc("u_has_lightramp"),
                u_use_lightramp: loc("u_use_lightramp"),
                u_has_palette_mask: loc("u_has_palette_mask"),
                u_has_direction_map: loc("u_has_direction_map"),
                u_has_raw_rotation: loc("u_has_raw_rotation"),
                u_has_age_map: loc("u_has_age_map"),
                u_has_complexion: loc("u_has_complexion"),
                u_has_cosmetics: loc("u_has_cosmetics"),
                u_has_facepaint: loc("u_has_facepaint"),
                u_face_layers_baked: loc("u_face_layers_baked"),
                u_cut: loc("u_cut"),
                u_unlit: loc("u_unlit"),
                u_tint_color: loc("u_tint_color"),
                u_rim_width: loc("u_rim_width"),
                u_rim_strength: loc("u_rim_strength"),
                u_flush_tone: loc("u_flush_tone"),
                u_flesh_brightness: loc("u_flesh_brightness"),
                u_metallic_factor: loc("u_metallic_factor"),
                u_roughness_factor: loc("u_roughness_factor"),
                u_diffuse_recolored: loc("u_diffuse_recolored"),
                u_has_primary_palette: loc("u_has_primary_palette"),
                u_has_secondary_palette: loc("u_has_secondary_palette"),
                u_pri_hsbc: loc("u_pri_hsbc"),
                u_pri_spec: loc("u_pri_spec"),
                u_pri_metal_spec: loc("u_pri_metal_spec"),
                u_pri_car_paint: loc("u_pri_car_paint"),
                u_pri_metal_adj: loc("u_pri_metal_adj"),
                u_pri_env_adj: loc("u_pri_env_adj"),
                u_sec_hsbc: loc("u_sec_hsbc"),
                u_sec_spec: loc("u_sec_spec"),
                u_sec_metal_spec: loc("u_sec_metal_spec"),
                u_sec_car_paint: loc("u_sec_car_paint"),
                u_sec_metal_adj: loc("u_sec_metal_adj"),
                u_sec_env_adj: loc("u_sec_env_adj"),
                u_hair_color: loc("u_hair_color"),
                u_has_hair_color: loc("u_has_hair_color"),
                u_eye_color: loc("u_eye_color"),
                u_has_eye_color: loc("u_has_eye_color"),
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn bind_common(
        &self,
        gl: &glow::Context,
        model: &[f32; 16],
        view_proj: &Mat4,
        has_skin: bool,
        eye: [f32; 3],
        lighting: &SceneLighting,
        mat: &UploadedMaterial,
        use_lightramp: bool,
    ) {
        unsafe {
            gl.uniform_matrix_4_f32_slice(self.u_model.as_ref(), false, model);
            gl.uniform_matrix_4_f32_slice(self.u_view_proj.as_ref(), false, view_proj);
            gl.uniform_1_i32(self.u_has_skin.as_ref(), i32::from(has_skin));
            gl.uniform_3_f32(self.u_eye.as_ref(), eye[0], eye[1], eye[2]);

            gl.uniform_3_f32(
                self.u_key_dir.as_ref(),
                lighting.key_dir[0],
                lighting.key_dir[1],
                lighting.key_dir[2],
            );
            gl.uniform_3_f32(
                self.u_key_color.as_ref(),
                lighting.key_color[0],
                lighting.key_color[1],
                lighting.key_color[2],
            );
            gl.uniform_3_f32(
                self.u_fill_dir.as_ref(),
                lighting.fill_dir[0],
                lighting.fill_dir[1],
                lighting.fill_dir[2],
            );
            gl.uniform_3_f32(
                self.u_fill_color.as_ref(),
                lighting.fill_color[0],
                lighting.fill_color[1],
                lighting.fill_color[2],
            );
            gl.uniform_3_f32(
                self.u_rim_dir.as_ref(),
                lighting.rim_dir[0],
                lighting.rim_dir[1],
                lighting.rim_dir[2],
            );
            gl.uniform_3_f32(
                self.u_rim_color.as_ref(),
                lighting.rim_color[0],
                lighting.rim_color[1],
                lighting.rim_color[2],
            );
            gl.uniform_3_f32(
                self.u_sky_color.as_ref(),
                lighting.sky_color[0],
                lighting.sky_color[1],
                lighting.sky_color[2],
            );
            gl.uniform_3_f32(
                self.u_ground_color.as_ref(),
                lighting.ground_color[0],
                lighting.ground_color[1],
                lighting.ground_color[2],
            );
            gl.uniform_1_f32(self.u_exposure.as_ref(), lighting.exposure);

            let bind_tex = |unit: u32,
                            sampler_loc: &Option<glow::UniformLocation>,
                            has_loc: &Option<glow::UniformLocation>,
                            tex: Option<glow::Texture>| {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, tex);
                gl.uniform_1_i32(sampler_loc.as_ref(), unit as i32);
                gl.uniform_1_i32(has_loc.as_ref(), i32::from(tex.is_some()));
            };

            bind_tex(0, &self.u_diffuse, &self.u_has_diffuse, mat.diffuse);
            bind_tex(1, &self.u_normal, &self.u_has_normal, mat.normal);
            bind_tex(2, &self.u_specular, &self.u_has_specular, mat.specular);
            bind_tex(3, &self.u_roughness, &self.u_has_roughness, mat.roughness);
            bind_tex(4, &self.u_emissive, &self.u_has_emissive, mat.emissive);
            bind_tex(5, &self.u_lightramp, &self.u_has_lightramp, mat.lightramp);
            gl.uniform_1_i32(self.u_use_lightramp.as_ref(), i32::from(use_lightramp));

            // Units 6..9 carry shader-specific maps.
            if self.u_palette_mask.is_some() {
                bind_tex(
                    6,
                    &self.u_palette_mask,
                    &self.u_has_palette_mask,
                    mat.palette_mask,
                );
            } else if self.u_age_map.is_some() {
                bind_tex(6, &self.u_age_map, &self.u_has_age_map, mat.age_map);
            } else if self.u_raw_rotation.is_some() {
                bind_tex(
                    6,
                    &self.u_raw_rotation,
                    &self.u_has_raw_rotation,
                    mat.raw_rotation,
                );
            }
            if self.u_direction_map.is_some() {
                bind_tex(
                    7,
                    &self.u_direction_map,
                    &self.u_has_direction_map,
                    mat.direction_map,
                );
            } else if self.u_complexion.is_some() {
                bind_tex(
                    7,
                    &self.u_complexion,
                    &self.u_has_complexion,
                    mat.complexion,
                );
            }
            if self.u_cosmetics.is_some() {
                bind_tex(8, &self.u_cosmetics, &self.u_has_cosmetics, mat.cosmetics);
            }
            if self.u_facepaint.is_some() {
                bind_tex(9, &self.u_facepaint, &self.u_has_facepaint, mat.facepaint);
            }

            gl.uniform_1_i32(self.u_face_layers_baked.as_ref(), 1);
            gl.uniform_1_i32(self.u_diffuse_recolored.as_ref(), 1);
            gl.uniform_1_f32(self.u_cut.as_ref(), mat.cut.unwrap_or(0.0));
            gl.uniform_1_i32(self.u_unlit.as_ref(), i32::from(mat.unlit));
            gl.uniform_4_f32(
                self.u_tint_color.as_ref(),
                mat.tint_color[0],
                mat.tint_color[1],
                mat.tint_color[2],
                mat.tint_color[3],
            );
            gl.uniform_1_f32(self.u_rim_width.as_ref(), mat.rim_width);
            gl.uniform_1_f32(self.u_rim_strength.as_ref(), mat.rim_strength);
            gl.uniform_3_f32(
                self.u_flush_tone.as_ref(),
                mat.flush_tone[0],
                mat.flush_tone[1],
                mat.flush_tone[2],
            );
            gl.uniform_1_f32(self.u_flesh_brightness.as_ref(), mat.flesh_brightness);
            gl.uniform_1_f32(self.u_metallic_factor.as_ref(), mat.metallic_factor);
            gl.uniform_1_f32(self.u_roughness_factor.as_ref(), mat.roughness_factor);

            gl.uniform_1_i32(
                self.u_has_primary_palette.as_ref(),
                i32::from(mat.primary_palette.is_some()),
            );
            gl.uniform_1_i32(
                self.u_has_secondary_palette.as_ref(),
                i32::from(mat.secondary_palette.is_some()),
            );
            let p1 = mat.primary_palette.unwrap_or_default();
            gl.uniform_4_f32(
                self.u_pri_hsbc.as_ref(),
                p1.hue,
                p1.saturation,
                p1.brightness,
                p1.contrast,
            );
            gl.uniform_3_f32(
                self.u_pri_spec.as_ref(),
                p1.specular[0],
                p1.specular[1],
                p1.specular[2],
            );
            gl.uniform_3_f32(
                self.u_pri_metal_spec.as_ref(),
                p1.metallic_specular[0],
                p1.metallic_specular[1],
                p1.metallic_specular[2],
            );
            gl.uniform_4_f32(
                self.u_pri_car_paint.as_ref(),
                p1.car_paint[0],
                p1.car_paint[1],
                p1.car_paint[2],
                p1.car_paint[3],
            );
            gl.uniform_4_f32(
                self.u_pri_metal_adj.as_ref(),
                p1.metallic_adjust[0],
                p1.metallic_adjust[1],
                p1.metallic_adjust[2],
                p1.metallic_adjust[3],
            );
            gl.uniform_4_f32(
                self.u_pri_env_adj.as_ref(),
                p1.env_map_adjust[0],
                p1.env_map_adjust[1],
                p1.env_map_adjust[2],
                p1.env_map_adjust[3],
            );

            let p2 = mat.secondary_palette.unwrap_or_default();
            gl.uniform_4_f32(
                self.u_sec_hsbc.as_ref(),
                p2.hue,
                p2.saturation,
                p2.brightness,
                p2.contrast,
            );
            gl.uniform_3_f32(
                self.u_sec_spec.as_ref(),
                p2.specular[0],
                p2.specular[1],
                p2.specular[2],
            );
            gl.uniform_3_f32(
                self.u_sec_metal_spec.as_ref(),
                p2.metallic_specular[0],
                p2.metallic_specular[1],
                p2.metallic_specular[2],
            );
            gl.uniform_4_f32(
                self.u_sec_car_paint.as_ref(),
                p2.car_paint[0],
                p2.car_paint[1],
                p2.car_paint[2],
                p2.car_paint[3],
            );
            gl.uniform_4_f32(
                self.u_sec_metal_adj.as_ref(),
                p2.metallic_adjust[0],
                p2.metallic_adjust[1],
                p2.metallic_adjust[2],
                p2.metallic_adjust[3],
            );
            gl.uniform_4_f32(
                self.u_sec_env_adj.as_ref(),
                p2.env_map_adjust[0],
                p2.env_map_adjust[1],
                p2.env_map_adjust[2],
                p2.env_map_adjust[3],
            );

            gl.uniform_1_i32(
                self.u_has_hair_color.as_ref(),
                i32::from(mat.hair_color.is_some()),
            );
            if let Some(hc) = mat.hair_color {
                gl.uniform_3_f32(self.u_hair_color.as_ref(), hc[0], hc[1], hc[2]);
            }
            gl.uniform_1_i32(
                self.u_has_eye_color.as_ref(),
                i32::from(mat.eye_color.is_some()),
            );
            if let Some(ec) = mat.eye_color {
                gl.uniform_3_f32(self.u_eye_color.as_ref(), ec[0], ec[1], ec[2]);
            }
        }
    }
}

struct SaberProgram {
    program: glow::Program,
    u_model: Option<glow::UniformLocation>,
    u_view_proj: Option<glow::UniformLocation>,
    u_eye: Option<glow::UniformLocation>,
    u_core_color: Option<glow::UniformLocation>,
    u_glow_color: Option<glow::UniformLocation>,
    u_is_glow_pass: Option<glow::UniformLocation>,
}

struct PlatformProgram {
    program: glow::Program,
    u_model: Option<glow::UniformLocation>,
    u_view_proj: Option<glow::UniformLocation>,
    u_platform_color: Option<glow::UniformLocation>,
}

struct BackdropProgram {
    program: glow::Program,
    u_top: Option<glow::UniformLocation>,
    u_bottom: Option<glow::UniformLocation>,
}

struct Programs {
    mesh: glow::Program,
    blit: glow::Program,
    quad: glow::VertexArray,
    _quad_vbo: glow::Buffer,
    u_mvp: Option<glow::UniformLocation>,
    u_has_texture: Option<glow::UniformLocation>,
    u_has_normal: Option<glow::UniformLocation>,
    u_has_roughness: Option<glow::UniformLocation>,
    u_unlit: Option<glow::UniformLocation>,
    u_cut: Option<glow::UniformLocation>,
    u_texture: Option<glow::UniformLocation>,
    u_normal: Option<glow::UniformLocation>,
    u_roughness: Option<glow::UniformLocation>,
    u_eye: Option<glow::UniformLocation>,
    u_image: Option<glow::UniformLocation>,

    // Designer shader suite
    skin_b: CharacterShaderProgram,
    garment: CharacterShaderProgram,
    hair_c: CharacterShaderProgram,
    eye: CharacterShaderProgram,
    uber: CharacterShaderProgram,
    saber: SaberProgram,
    platform: PlatformProgram,
    backdrop: BackdropProgram,
    bone_ubo: glow::Buffer,
    capsule: StaticMesh,
    disc: StaticMesh,
}

impl Programs {
    unsafe fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let mesh = program(gl, MESH_VERTEX, MESH_FRAGMENT)?;
            let blit = program(gl, BLIT_VERTEX, BLIT_FRAGMENT)?;
            let u_mvp = gl.get_uniform_location(mesh, "u_mvp");
            let u_has_texture = gl.get_uniform_location(mesh, "u_has_texture");
            let u_has_normal = gl.get_uniform_location(mesh, "u_has_normal");
            let u_has_roughness = gl.get_uniform_location(mesh, "u_has_roughness");
            let u_unlit = gl.get_uniform_location(mesh, "u_unlit");
            let u_cut = gl.get_uniform_location(mesh, "u_cut");
            let u_texture = gl.get_uniform_location(mesh, "u_texture");
            let u_normal = gl.get_uniform_location(mesh, "u_normal");
            let u_roughness = gl.get_uniform_location(mesh, "u_roughness");
            let u_eye = gl.get_uniform_location(mesh, "u_eye");
            let u_image = gl.get_uniform_location(blit, "u_image");
            let quad = gl.create_vertex_array().map_err(|e| e.to_string())?;
            let quad_vbo = gl.create_buffer().map_err(|e| e.to_string())?;
            gl.bind_vertex_array(Some(quad));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(quad_vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, floats(&QUAD), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
            gl.bind_vertex_array(None);

            let skin_b = CharacterShaderProgram::compile(gl, ShaderProgramKind::SkinB)?;
            let garment = CharacterShaderProgram::compile(gl, ShaderProgramKind::Garment)?;
            let hair_c = CharacterShaderProgram::compile(gl, ShaderProgramKind::HairC)?;
            let eye = CharacterShaderProgram::compile(gl, ShaderProgramKind::Eye)?;
            let uber = CharacterShaderProgram::compile(gl, ShaderProgramKind::Uber)?;

            let (sv, sf) = ShaderProgramKind::SaberBlade.sources();
            let saber_prog = program(gl, sv, sf)?;
            let saber = SaberProgram {
                program: saber_prog,
                u_model: gl.get_uniform_location(saber_prog, "u_model"),
                u_view_proj: gl.get_uniform_location(saber_prog, "u_view_proj"),
                u_eye: gl.get_uniform_location(saber_prog, "u_eye"),
                u_core_color: gl.get_uniform_location(saber_prog, "u_core_color"),
                u_glow_color: gl.get_uniform_location(saber_prog, "u_glow_color"),
                u_is_glow_pass: gl.get_uniform_location(saber_prog, "u_is_glow_pass"),
            };

            let (pv, pf) = ShaderProgramKind::PlatformDisc.sources();
            let platform_prog = program(gl, pv, pf)?;
            let platform = PlatformProgram {
                program: platform_prog,
                u_model: gl.get_uniform_location(platform_prog, "u_model"),
                u_view_proj: gl.get_uniform_location(platform_prog, "u_view_proj"),
                u_platform_color: gl.get_uniform_location(platform_prog, "u_platform_color"),
            };

            let (bv, bf) = ShaderProgramKind::Backdrop.sources();
            let backdrop_prog = program(gl, bv, bf)?;
            let backdrop = BackdropProgram {
                program: backdrop_prog,
                u_top: gl.get_uniform_location(backdrop_prog, "u_backdrop_top"),
                u_bottom: gl.get_uniform_location(backdrop_prog, "u_backdrop_bottom"),
            };

            let bone_ubo = gl.create_buffer().map_err(|e| e.to_string())?;
            gl.bind_buffer(glow::UNIFORM_BUFFER, Some(bone_ubo));
            let empty_bones = vec![0.0f32; MAX_BONE_PALETTE * 16];
            gl.buffer_data_u8_slice(
                glow::UNIFORM_BUFFER,
                floats(&empty_bones),
                glow::DYNAMIC_DRAW,
            );
            gl.bind_buffer(glow::UNIFORM_BUFFER, None);

            let capsule = upload_capsule_mesh(gl)?;
            let disc = upload_disc_mesh(gl)?;

            Ok(Programs {
                mesh,
                blit,
                quad,
                _quad_vbo: quad_vbo,
                u_mvp,
                u_has_texture,
                u_has_normal,
                u_has_roughness,
                u_unlit,
                u_cut,
                u_texture,
                u_normal,
                u_roughness,
                u_eye,
                u_image,
                skin_b,
                garment,
                hair_c,
                eye,
                uber,
                saber,
                platform,
                backdrop,
                bone_ubo,
                capsule,
                disc,
            })
        }
    }

    fn for_designer_shader(&self, kind: DesignerShaderKind) -> &CharacterShaderProgram {
        match kind {
            DesignerShaderKind::SkinB => &self.skin_b,
            DesignerShaderKind::Garment => &self.garment,
            DesignerShaderKind::HairC => &self.hair_c,
            DesignerShaderKind::Eye => &self.eye,
            DesignerShaderKind::Uber | DesignerShaderKind::SaberBlade => &self.uber,
        }
    }
}

fn build_capsule_geometry(segments: usize) -> (Vec<f32>, Vec<u32>) {
    // Unit capsule along +Y in [0.0, 1.0] with radius 1.0 in XZ and rounded tip.
    let segs = segments.max(8);
    let ring_ys = [0.0f32, 0.02, 0.94, 0.975, 0.995, 1.0];
    let ring_radii = [0.0f32, 1.0, 1.0, 0.72, 0.35, 0.0];
    let ring_ny = [-1.0f32, 0.0, 0.0, 0.69, 0.93, 1.0];

    let mut verts = Vec::with_capacity(ring_ys.len() * (segs + 1) * 8);
    let mut indices = Vec::new();
    for (r_idx, ((&y, &rad), &ny)) in ring_ys.iter().zip(&ring_radii).zip(&ring_ny).enumerate() {
        let nr = (1.0 - ny * ny).max(0.0).sqrt();
        for s in 0..=segs {
            let theta = (s as f32 / segs as f32) * std::f32::consts::TAU;
            let (sin_t, cos_t) = theta.sin_cos();
            let px = rad * cos_t;
            let pz = rad * sin_t;
            let nx = nr * cos_t;
            let nz = nr * sin_t;
            verts.extend_from_slice(&[px, y, pz, nx, ny, nz, s as f32 / segs as f32, y]);
        }
        if r_idx + 1 < ring_ys.len() {
            let row0 = (r_idx * (segs + 1)) as u32;
            let row1 = ((r_idx + 1) * (segs + 1)) as u32;
            for s in 0..segs as u32 {
                indices.extend_from_slice(&[
                    row0 + s,
                    row0 + s + 1,
                    row1 + s,
                    row0 + s + 1,
                    row1 + s + 1,
                    row1 + s,
                ]);
            }
        }
    }
    (verts, indices)
}

unsafe fn upload_capsule_mesh(gl: &glow::Context) -> Result<StaticMesh, String> {
    let (verts, indices) = build_capsule_geometry(16);
    unsafe {
        let vao = gl.create_vertex_array().map_err(|e| e.to_string())?;
        let vbo = gl.create_buffer().map_err(|e| e.to_string())?;
        let ebo = gl.create_buffer().map_err(|e| e.to_string())?;
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, floats(&verts), glow::STATIC_DRAW);
        let stride = 8 * std::mem::size_of::<f32>() as i32;
        for (loc, size, offset) in [(0, 3, 0), (1, 3, 12), (2, 2, 24)] {
            gl.enable_vertex_attrib_array(loc);
            gl.vertex_attrib_pointer_f32(loc, size, glow::FLOAT, false, stride, offset);
        }
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
        gl.buffer_data_u8_slice(
            glow::ELEMENT_ARRAY_BUFFER,
            integers(&indices),
            glow::STATIC_DRAW,
        );
        gl.bind_vertex_array(None);
        Ok(StaticMesh {
            vao,
            _vbo: vbo,
            _ebo: ebo,
            count: indices.len() as i32,
        })
    }
}

unsafe fn upload_disc_mesh(gl: &glow::Context) -> Result<StaticMesh, String> {
    #[rustfmt::skip]
    let verts: [f32; 20] = [
        -1.0, 0.0, -1.0, 0.0, 0.0,
         1.0, 0.0, -1.0, 1.0, 0.0,
         1.0, 0.0,  1.0, 1.0, 1.0,
        -1.0, 0.0,  1.0, 0.0, 1.0,
    ];
    let indices: [u32; 6] = [0, 1, 2, 0, 2, 3];
    unsafe {
        let vao = gl.create_vertex_array().map_err(|e| e.to_string())?;
        let vbo = gl.create_buffer().map_err(|e| e.to_string())?;
        let ebo = gl.create_buffer().map_err(|e| e.to_string())?;
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, floats(&verts), glow::STATIC_DRAW);
        let stride = 5 * std::mem::size_of::<f32>() as i32;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, 12);
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
        gl.buffer_data_u8_slice(
            glow::ELEMENT_ARRAY_BUFFER,
            integers(&indices),
            glow::STATIC_DRAW,
        );
        gl.bind_vertex_array(None);
        Ok(StaticMesh {
            vao,
            _vbo: vbo,
            _ebo: ebo,
            count: indices.len() as i32,
        })
    }
}

/// The six corners of a quad that covers the whole viewport.
const QUAD: [f32; 12] = [
    -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0,
];

fn header(gl: &glow::Context) -> &'static str {
    crate::shaders::glsl_header(gl.version().is_embedded)
}

const MESH_VERTEX: &str = r#"
layout(location = 0) in vec3 a_position;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec2 a_uv;
uniform mat4 u_mvp;
out vec3 v_normal;
out vec3 v_position;
out vec2 v_uv;
void main() {
    v_normal = a_normal;
    v_position = a_position;
    v_uv = a_uv;
    gl_Position = u_mvp * vec4(a_position, 1.0);
}
"#;

const MESH_FRAGMENT: &str = r#"
in vec3 v_normal;
in vec3 v_position;
in vec2 v_uv;
uniform sampler2D u_texture;
uniform sampler2D u_normal;
uniform sampler2D u_roughness;
uniform int u_has_texture;
uniform int u_has_normal;
uniform int u_has_roughness;
uniform int u_unlit;
uniform float u_cut;
uniform vec3 u_eye;
out vec4 out_colour;

vec3 tangent_normal(vec3 n, vec2 uv, vec3 sample) {
    vec3 dp1 = dFdx(v_position);
    vec3 dp2 = dFdy(v_position);
    vec2 duv1 = dFdx(uv);
    vec2 duv2 = dFdy(uv);
    vec3 dp2perp = cross(dp2, n);
    vec3 dp1perp = cross(n, dp1);
    vec3 t = dp2perp * duv1.x + dp1perp * duv2.x;
    vec3 b = dp2perp * duv1.y + dp1perp * duv2.y;
    float scale = inversesqrt(max(dot(t, t), dot(b, b)) + 1e-12);
    return normalize(mat3(t * scale, b * scale, n) * sample);
}

vec3 lit(vec3 albedo, vec3 n, vec3 v, float roughness) {
    vec3 key = normalize(vec3(0.45, 0.80, 0.55));
    vec3 fill = normalize(vec3(-0.60, 0.25, -0.35));
    float a = max(roughness * roughness, 0.002);
    float f0 = 0.04;
    vec3 out_ = vec3(0.0);
    for (int i = 0; i < 2; ++i) {
        vec3 l = i == 0 ? key : fill;
        float intensity = i == 0 ? 1.15 : 0.3;
        vec3 h = normalize(l + v);
        float ndl = max(dot(n, l), 0.0);
        if (ndl <= 0.0) {
            continue;
        }
        float ndv = max(dot(n, v), 1e-4);
        float ndh = max(dot(n, h), 0.0);
        float d = a * a / (3.14159 * pow(ndh * ndh * (a * a - 1.0) + 1.0, 2.0));
        float k = a * 0.5;
        float g = (ndl / (ndl * (1.0 - k) + k)) * (ndv / (ndv * (1.0 - k) + k));
        float fresnel = f0 + (1.0 - f0) * pow(1.0 - max(dot(h, v), 0.0), 5.0);
        vec3 spec = vec3(d * g * fresnel / (4.0 * ndl * ndv + 1e-4));
        out_ += intensity * ndl * (albedo / 3.14159 + spec);
    }
    return vec3(0.55) * albedo + out_;
}

void main() {
    vec4 texel = u_has_texture == 1
        ? texture(u_texture, v_uv)
        : vec4(0.62, 0.60, 0.57, 1.0);
    if (u_cut > 0.0 && texel.a < u_cut) {
        discard;
    }
    vec3 albedo = max(texel.rgb, 0.0);
    vec3 normal = normalize(v_normal);
    if (!gl_FrontFacing) {
        normal = -normal;
    }
    if (u_has_normal == 1) {
        vec3 sample = texture(u_normal, v_uv).rgb * 2.0 - 1.0;
        normal = tangent_normal(normal, v_uv, sample);
    }
    float roughness = u_has_roughness == 1 ? texture(u_roughness, v_uv).g : 0.8;
    vec3 eye = u_eye - v_position;
    vec3 view = dot(eye, eye) <= 1e-8 ? vec3(0.0, 0.0, 1.0) : normalize(eye);
    vec3 colour = u_unlit == 1 ? albedo : lit(albedo, normal, view, roughness);
    out_colour = vec4(pow(clamp(colour, 0.0, 1.0), vec3(1.0 / 2.2)), texel.a);
}
"#;

const BLIT_VERTEX: &str = r#"
layout(location = 0) in vec2 a_position;
out vec2 v_uv;
void main() {
    v_uv = a_position * 0.5 + 0.5;
    gl_Position = vec4(a_position, 0.0, 1.0);
}
"#;

const BLIT_FRAGMENT: &str = r#"
in vec2 v_uv;
uniform sampler2D u_image;
out vec4 out_colour;
void main() {
    out_colour = texture(u_image, v_uv);
}
"#;

unsafe fn program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
) -> Result<glow::Program, String> {
    unsafe {
        let head = header(gl);
        let handle = gl.create_program().map_err(|e| e.to_string())?;
        let mut shaders = Vec::new();
        for (kind, body) in [
            (glow::VERTEX_SHADER, vertex),
            (glow::FRAGMENT_SHADER, fragment),
        ] {
            let shader = gl.create_shader(kind).map_err(|e| e.to_string())?;
            gl.shader_source(shader, &assemble_shader(gl.version().is_embedded, body));
            let _ = head;
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                let log = gl.get_shader_info_log(shader);
                gl.delete_shader(shader);
                return Err(format!("the preview's shader will not compile: {log}"));
            }
            gl.attach_shader(handle, shader);
            shaders.push(shader);
        }
        gl.link_program(handle);
        for shader in shaders {
            gl.detach_shader(handle, shader);
            gl.delete_shader(shader);
        }
        if !gl.get_program_link_status(handle) {
            let log = gl.get_program_info_log(handle);
            gl.delete_program(handle);
            return Err(format!("the preview's program will not link: {log}"));
        }
        Ok(handle)
    }
}

type Mat4 = [f32; 16];

fn perspective(fov: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov * 0.5).tan();
    let mut m = [0.0; 16];
    m[0] = f / aspect.max(0.0001);
    m[5] = f;
    m[10] = (far + near) / (near - far);
    m[11] = -1.0;
    m[14] = (2.0 * far * near) / (near - far);
    m
}

fn look_at(eye: [f32; 3], centre: [f32; 3], up: [f32; 3]) -> Mat4 {
    let forward = normalize(sub(centre, eye));
    let right = normalize(cross(forward, up));
    let upright = cross(right, forward);
    [
        right[0],
        upright[0],
        -forward[0],
        0.0,
        right[1],
        upright[1],
        -forward[1],
        0.0,
        right[2],
        upright[2],
        -forward[2],
        0.0,
        -dot(right, eye),
        -dot(upright, eye),
        dot(forward, eye),
        1.0,
    ]
}

fn multiply(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [0.0; 16];
    for column in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0;
            for at in 0..4 {
                sum += a[at * 4 + row] * b[column * 4 + at];
            }
            out[column * 4 + row] = sum;
        }
    }
    out
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt();
    if length <= f32::EPSILON {
        return [0.0, 0.0, 1.0];
    }
    [v[0] / length, v[1] / length, v[2] / length]
}

fn floats(values: &[f32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), std::mem::size_of_val(values)) }
}

fn integers(values: &[u32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), std::mem::size_of_val(values)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::assembly::ResolvedOutfit;

    fn project(mvp: &Mat4, point: [f32; 3]) -> [f32; 3] {
        let v = [point[0], point[1], point[2], 1.0];
        let mut out = [0.0; 4];
        for row in 0..4 {
            for at in 0..4 {
                out[row] += mvp[at * 4 + row] * v[at];
            }
        }
        [out[0] / out[3], out[1] / out[3], out[2] / out[3]]
    }

    #[test]
    fn the_point_the_camera_looks_at_lands_in_the_middle_of_the_view() {
        let camera = Camera {
            yaw: 0.0,
            pitch: 0.0,
            distance: 3.0,
            target: [0.0, 1.0, 0.0],
        };
        let view = camera.view();
        let projection = perspective(0.8, 1.5, 0.02, 100.0);
        let mvp = multiply(&projection, &view);
        let middle = project(&mvp, [0.0, 1.0, 0.0]);
        assert!(middle[0].abs() < 1e-5, "{middle:?}");
        assert!(middle[1].abs() < 1e-5, "{middle:?}");
        assert!(middle[2] > -1.0 && middle[2] < 1.0, "{middle:?}");
    }

    #[test]
    fn a_look_beside_the_middle_projects_to_one_side() {
        let camera = Camera {
            yaw: 0.0,
            pitch: 0.0,
            distance: 3.0,
            target: [0.0, 1.0, 0.0],
        };
        let projection = perspective(0.8, 1.0, 0.02, 100.0);
        let mvp = multiply(&projection, &camera.view());
        let right = project(&mvp, [1.0, 1.0, 0.0]);
        assert!(right[0] > 0.1, "{right:?}");
        assert!(right[1].abs() < 1e-5, "{right:?}");
    }

    #[test]
    fn a_point_behind_the_camera_is_not_in_the_view() {
        let camera = Camera {
            yaw: 0.0,
            pitch: 0.0,
            distance: 3.0,
            target: [0.0, 1.0, 0.0],
        };
        let projection = perspective(0.8, 1.0, 0.02, 100.0);
        let mvp = multiply(&projection, &camera.view());
        let behind = project(&mvp, [0.0, 1.0, 4.0]);
        assert!(behind[2] > 1.0, "{behind:?}");
    }

    #[test]
    fn fitting_the_camera_puts_the_whole_look_in_front_of_it() {
        let mut camera = Camera::default();
        camera.fit([0.0, 0.9, 0.0], 0.5);
        let eye = camera.eye();
        let distance = dot(sub(eye, [0.0, 0.9, 0.0]), sub(eye, [0.0, 0.9, 0.0])).sqrt();
        assert!(distance > 0.5, "{distance}");
        assert!(distance < 5.0, "{distance}");
    }

    #[test]
    fn turning_and_zooming_stay_inside_their_limits() {
        let mut camera = Camera::default();
        camera.turn(0.0, 100_000.0);
        assert!(camera.pitch <= 1.5);
        camera.turn(0.0, -100_000.0);
        assert!(camera.pitch >= -1.5);
        camera.zoom(0.000001);
        assert!(camera.distance >= 0.1);
        camera.zoom(1_000_000.0);
        assert!(camera.distance <= 200.0);
    }

    #[test]
    fn a_quad_copies_the_whole_buffer() {
        assert_eq!(QUAD.len(), 12);
        assert!(QUAD.iter().any(|x| *x < 0.0) && QUAD.iter().any(|x| *x > 0.0));
    }

    #[test]
    fn camera_coords_round_trip_cleanly_across_zoom_turn_and_pan() {
        let min = [-0.4, 0.0, -0.25];
        let max = [0.4, 1.75, 0.25];
        let head = [0.0, 1.58, 0.0];

        let samples = [
            CameraCoords {
                turn: 0.0,
                zoom: 0.0,
                x: 0.0,
                y: 0.0,
            },
            CameraCoords {
                turn: -43.6685,
                zoom: 0.0,
                x: 0.0,
                y: 0.0,
            },
            CameraCoords {
                turn: 120.0,
                zoom: 0.25,
                x: -0.35,
                y: 0.42,
            },
            CameraCoords {
                turn: -179.5,
                zoom: 0.72,
                x: 1.5,
                y: -0.8,
            },
            CameraCoords {
                turn: 180.0,
                zoom: 1.0,
                x: 0.0,
                y: 0.0,
            },
        ];

        for expected in samples {
            let cam = coords_to_camera(expected, min, max, head);
            assert!(cam.yaw.is_finite());
            assert!(cam.pitch.is_finite());
            assert!(cam.distance.is_finite() && cam.distance > 0.0);
            assert!(cam.target.iter().all(|v| v.is_finite()));
            let eye = cam.eye();
            assert!(eye.iter().all(|v| v.is_finite()));

            let back = camera_to_coords(&cam, min, max, head);
            assert!(back.is_valid(), "invalid round-trip: {back:?}");
            let turn_diff = wrap_degrees_180(back.turn - expected.turn).abs();
            assert!(
                turn_diff < 1e-3,
                "turn mismatch: expected {}, got {}",
                expected.turn,
                back.turn
            );
            assert!(
                (back.zoom - expected.zoom).abs() < 1e-3,
                "zoom mismatch: expected {}, got {}",
                expected.zoom,
                back.zoom
            );
            assert!(
                (back.x - expected.x).abs() < 1e-3,
                "x mismatch: expected {}, got {}",
                expected.x,
                back.x
            );
            assert!(
                (back.y - expected.y).abs() < 1e-3,
                "y mismatch: expected {}, got {}",
                expected.y,
                back.y
            );
        }
    }

    #[test]
    fn degenerate_and_non_finite_bounds_produce_finite_camera() {
        let degenerate_cases = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            ([1.0, 2.0, 1.0], [-1.0, 0.0, -1.0], [f32::NAN, 0.0, 0.0]),
            ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3], [f32::NAN; 3]),
        ];

        let extreme_coords = [
            CameraCoords {
                turn: f32::NAN,
                zoom: f32::INFINITY,
                x: -99.0,
                y: 99.0,
            },
            CameraCoords {
                turn: -360.0,
                zoom: -2.0,
                x: 4.0,
                y: -4.0,
            },
        ];

        for (min, max, head) in degenerate_cases {
            for coords in extreme_coords {
                let cam = coords_to_camera(coords, min, max, head);
                assert!(cam.yaw.is_finite());
                assert!(cam.pitch.is_finite());
                assert!(cam.distance.is_finite() && cam.distance > 0.0);
                assert!(cam.target.iter().all(|v| v.is_finite()));
                assert!(cam.eye().iter().all(|v| v.is_finite()));
                let back = camera_to_coords(&cam, min, max, head);
                assert!(back.is_valid());
            }
        }
    }

    #[test]
    fn preview_supports_designer_scene_presets_stance_and_camera_presets() {
        let resolved = ResolvedOutfit {
            origin: "jedi_knight".to_string(),
            species: "human".to_string(),
            gender: swtor_world::assembly::Gender::Female,
            body_type: "bfn".to_string(),
            head_model_id: None,
            pcs_id: None,
            skeleton: None,
            skeleton_path: None,
            idle_clip_path: None,
            slider_picks: Vec::new(),
            appearance: fmt_swtor::appearance::Appearance {
                body_type: "bfn".to_string(),
                slots: Vec::new(),
            },
            outfit: fmt_swtor::appearance::Outfit {
                body_type: "bfn".to_string(),
                parts: Vec::new(),
                no_index: Vec::new(),
                unresolved: Vec::new(),
                player: true,
            },
            slots: Vec::new(),
            mainhand: None,
            offhand: None,
            hidden_slots: std::collections::HashSet::new(),
            hidden_attachments: std::collections::HashSet::new(),
            active_tags: std::collections::HashSet::new(),
            excluded_tags: std::collections::HashSet::new(),
        };
        let scene = DesignerScene {
            pieces: Vec::new(),
            weapons: Vec::new(),
            rig: CharacterRigPlayer::empty(),
            bounds_min: [-0.35, 0.0, -0.2],
            bounds_max: [0.35, 1.72, 0.2],
            head_center: [0.0, 1.58, 0.0],
            diagnostics: vec!["diag-1".to_string()],
            resolved,
        };

        let mut preview = Preview::new();
        Preview::set_designer_scene(&mut preview, &scene);
        assert_eq!(preview.diagnostics(), vec!["diag-1".to_string()]);

        for preset in ScenePreset::ALL {
            preview.set_scene_preset(preset);
            assert_eq!(preview.scene_preset(), preset);
        }

        preview.set_weapon_stance(WeaponStance::Stowed);
        assert_eq!(preview.weapon_stance(), WeaponStance::Stowed);
        preview.set_weapon_stance(WeaponStance::Drawn);
        assert_eq!(preview.weapon_stance(), WeaponStance::Drawn);

        for cam_preset in CameraPreset::ALL {
            preview.apply_camera_preset(cam_preset);
            let coords = preview.camera_coords();
            assert!(coords.is_valid());
            assert_eq!(coords, cam_preset.coords());
        }

        preview.set_camera_coords(CameraCoords {
            turn: 250.0,
            zoom: 1.5,
            x: -10.0,
            y: 10.0,
        });
        let clamped = preview.camera_coords();
        assert_eq!(
            clamped,
            CameraCoords {
                turn: 180.0,
                zoom: 1.0,
                x: -4.0,
                y: 4.0,
            }
        );
    }

    #[test]
    fn saber_blade_matrix_and_capsule_geometry_are_finite() {
        let (verts, indices) = build_capsule_geometry(12);
        assert!(!verts.is_empty());
        assert_eq!(indices.len() % 3, 0);
        let blade = SaberBladeSpec {
            origin: [0.0, 0.15, 0.0],
            direction: [0.0, 1.0, 0.0],
            length: 1.05,
            core_color: [1.0, 1.0, 1.0],
            glow_color: [0.2, 0.6, 1.0],
            core_radius: 0.012,
            glow_radius: 0.036,
        };
        let mat = saber_blade_model_matrix(GlamMat4::IDENTITY, &blade, blade.glow_radius);
        assert!(mat.is_finite());
        let tip = (mat * glam::Vec4::new(0.0, 1.0, 0.0, 1.0)).truncate();
        assert!((tip - Vec3::new(0.0, 1.20, 0.0)).length() < 1e-4);
    }

    #[test]
    fn pan_then_turn_then_zoom_keeps_camera_coords_and_target_consistent() {
        let resolved = ResolvedOutfit {
            origin: "jedi_knight".to_string(),
            species: "human".to_string(),
            gender: swtor_world::assembly::Gender::Female,
            body_type: "bfn".to_string(),
            head_model_id: None,
            pcs_id: None,
            skeleton: None,
            skeleton_path: None,
            idle_clip_path: None,
            slider_picks: Vec::new(),
            appearance: fmt_swtor::appearance::Appearance {
                body_type: "bfn".to_string(),
                slots: Vec::new(),
            },
            outfit: fmt_swtor::appearance::Outfit {
                body_type: "bfn".to_string(),
                parts: Vec::new(),
                no_index: Vec::new(),
                unresolved: Vec::new(),
                player: true,
            },
            slots: Vec::new(),
            mainhand: None,
            offhand: None,
            hidden_slots: std::collections::HashSet::new(),
            hidden_attachments: std::collections::HashSet::new(),
            active_tags: std::collections::HashSet::new(),
            excluded_tags: std::collections::HashSet::new(),
        };
        let scene = DesignerScene {
            pieces: Vec::new(),
            weapons: Vec::new(),
            rig: CharacterRigPlayer::empty(),
            bounds_min: [-0.35, 0.0, -0.2],
            bounds_max: [0.35, 1.72, 0.2],
            head_center: [0.0, 1.58, 0.0],
            diagnostics: Vec::new(),
            resolved,
        };

        let preview = Preview::new();
        preview.set_designer_scene(&scene);
        preview.pan(-120.0, 0.0);
        let after_pan = preview.camera_coords();
        assert!(
            after_pan.x > 0.1,
            "expected positive horizontal pan, got {after_pan:?}"
        );

        preview.turn(60.0, -15.0);
        let after_turn = preview.camera_coords();
        assert!(
            (after_turn.x - after_pan.x).abs() > 1e-3,
            "expected turn to sync horizontal pan x ({after_pan:?} -> {after_turn:?})"
        );

        let target_before_noop_zoom = lock(&preview.inner).camera.target;
        let pitch_before_noop_zoom = lock(&preview.inner).camera.pitch;
        preview.zoom(1.0);
        let target_after_noop_zoom = lock(&preview.inner).camera.target;
        let pitch_after_noop_zoom = lock(&preview.inner).camera.pitch;
        for axis in 0..3 {
            assert!(
                (target_after_noop_zoom[axis] - target_before_noop_zoom[axis]).abs() < 1e-5,
                "target jumped on zoom(1.0): {target_before_noop_zoom:?} -> {target_after_noop_zoom:?}"
            );
        }
        assert!((pitch_after_noop_zoom - pitch_before_noop_zoom).abs() < 1e-6);

        let (min, max, head) = lock(&preview.inner).designer_bounds;
        let round_trip = camera_to_coords(&lock(&preview.inner).camera, min, max, head);
        assert!((round_trip.turn - after_turn.turn).abs() < 1e-3);
        assert!((round_trip.x - after_turn.x).abs() < 1e-3);
        assert!((round_trip.y - after_turn.y).abs() < 1e-3);
    }
}
