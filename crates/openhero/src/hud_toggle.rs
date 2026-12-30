//! The key that hides the HUD.
//!
//! The HUD has many parts, and each one decides by itself every frame whether
//! it shows. So nothing here changes their own visibility. While the HUD is
//! hidden, every interface node is marked as not visible after Bevy has worked
//! out what is visible. That also stops hidden buttons from taking clicks.
//!
//! The performance overlay has its own switch and stays. The circles on the
//! ground that show an aimed ability or an enemy attack stay too, because they
//! are part of the fight and not of the interface.

use bevy::prelude::*;

use crate::perf_overlay::{PerfOverlayRoot, PerfOverlayText};
use crate::{Game, LoadingScreen};

type HudNodes<'w, 's> = Query<
    'w,
    's,
    (&'static mut Visibility, &'static mut InheritedVisibility),
    (
        With<Node>,
        Without<PerfOverlayRoot>,
        Without<PerfOverlayText>,
    ),
>;

/// Hides every part of the HUD while [`Game::hud_out_of_sight`] says so. It
/// runs after Bevy's own visibility step.
pub(crate) fn hide_hud(
    mut game: ResMut<Game>,
    loading: Query<(), With<LoadingScreen>>,
    mut was_hidden: Local<bool>,
    mut nodes: HudNodes,
) {
    // The character selection starts with the HUD on.
    if game.hud_hidden && crate::charselect::active() {
        game.hud_hidden = false;
    }
    let hidden = game.hud_out_of_sight() && loading.is_empty();
    if hidden {
        for (_, mut seen) in &mut nodes {
            seen.set_if_neq(InheritedVisibility::HIDDEN);
        }
    } else if *was_hidden {
        // Bevy works a node's visibility out again only after a change.
        for (mut shown, _) in &mut nodes {
            shown.set_changed();
        }
    }
    *was_hidden = hidden;
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::visibility::{VisibilityPlugin, VisibilitySystems};

    #[test]
    fn the_hud_hides_and_each_part_comes_back_as_it_was() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
            .add_plugins(VisibilityPlugin)
            .insert_resource(crate::config::new_game(false))
            .add_systems(
                PostUpdate,
                hide_hud.after(VisibilitySystems::VisibilityPropagate),
            );
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        let child = world.spawn((Node::default(), ChildOf(root))).id();
        let off = world.spawn((Node::default(), Visibility::Hidden)).id();
        let fps = world.spawn((Node::default(), PerfOverlayRoot)).id();
        let in_world = world.spawn(Visibility::default()).id();
        let seen = |app: &App| {
            [root, child, off, fps, in_world]
                .map(|e| app.world().get::<InheritedVisibility>(e).unwrap().get())
        };
        let set = |app: &mut App, change: fn(&mut Game)| {
            change(&mut app.world_mut().resource_mut::<Game>());
            // The parts come back one frame after the change.
            app.update();
            app.update();
        };
        let all = [true, true, false, true, true];
        let none = [false, false, false, true, true];
        set(&mut app, |g| g.creating = false);
        assert_eq!(seen(&app), all);
        set(&mut app, |g| g.hud_hidden = true);
        assert_eq!(seen(&app), none);
        // A part that sets its own visibility every frame stays hidden.
        *app.world_mut().get_mut::<Visibility>(root).unwrap() = Visibility::Visible;
        app.update();
        assert_eq!(seen(&app), none);
        // An open window needs the HUD, and it goes away again afterwards.
        set(&mut app, |g| g.flash_window_open = true);
        assert_eq!(seen(&app), all);
        set(&mut app, |g| g.flash_window_open = false);
        assert_eq!(seen(&app), none);
        // So does a loading screen.
        let screen = app.world_mut().spawn((Node::default(), LoadingScreen)).id();
        app.update();
        app.update();
        assert_eq!(seen(&app), all);
        app.world_mut().despawn(screen);
        app.update();
        assert_eq!(seen(&app), none);
        set(&mut app, |g| g.hud_hidden = false);
        assert_eq!(seen(&app), all);
    }
}
