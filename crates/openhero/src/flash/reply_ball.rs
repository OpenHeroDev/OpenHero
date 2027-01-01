//! The ball of light that the stick moves in a conversation
//! ([`super::reply_stick`]). A shader draws it, because a node's own shadow is
//! too faint to make it glow and leaves its edge sharp.

use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, BlendState, RenderPipelineDescriptor};
use bevy::shader::ShaderRef;

/// How far the glow reaches, in radii of the ball. Its node is this much larger
/// than the ball.
pub(super) const REACH: f32 = 3.4;

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, PartialEq)]
pub(super) struct ReplyBall {
    /// The colour in linear light, and [`REACH`].
    #[uniform(0)]
    look: Vec4,
    /// How far the ball has faded, from 0 for the whole ball to 1. Then there is
    /// only a glow around its place.
    #[uniform(0)]
    faded: f32,
}

impl ReplyBall {
    pub(super) fn new(color: LinearRgba, faded: f32) -> Self {
        Self {
            look: color.to_vec3().extend(REACH),
            faded,
        }
    }
}

impl UiMaterial for ReplyBall {
    fn fragment_shader() -> ShaderRef {
        "embedded://openhero/flash/reply_ball.wgsl".into()
    }

    fn specialize(descriptor: &mut RenderPipelineDescriptor, _key: UiMaterialKey<Self>) {
        if let Some(fragment) = descriptor.fragment.as_mut()
            && let Some(Some(target)) = fragment.targets.first_mut()
        {
            target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        }
    }
}

pub(super) struct ReplyBallPlugin;

impl Plugin for ReplyBallPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "reply_ball.wgsl");
        app.add_plugins(UiMaterialPlugin::<ReplyBall>::default());
    }
}
