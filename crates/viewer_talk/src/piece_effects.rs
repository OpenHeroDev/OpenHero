//! What scenes have changed among the effects of the area around them.
//!
//! Some placeables have pieces that are effects: the fire and steam in a
//! damaged hallway, or the noise of a battle outside the ship. A cutscene
//! shows and hides such a piece by the placeable's record and the piece's
//! number. The change lasts past the end of the scene, until another scene
//! changes it back or the player leaves the area. A scene the player leaves
//! part way is undone, as the rest of what it changed is.
//!
//! This only remembers the changes. `viewer_area::area_stream::room_effects`
//! runs the effects of rooms and of placeables, and asks here first, so an
//! effect never runs once for the scene and once for the placeable's state.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use bevy::prelude::*;
use swtor_world::areas::ParsedArea;
use viewer::*;

/// A piece of a placeable: its `plc.` record in lower case, and its number,
/// from 1.
type Piece = (String, usize);

/// Whether scenes have shown or hidden each piece. A piece no scene named is
/// not listed.
#[derive(Default)]
struct Changes {
    now: BTreeMap<Piece, bool>,
    /// The last scene that changed something, by its number, and what was
    /// changed before it.
    before: Option<(u64, BTreeMap<Piece, bool>)>,
}

impl Changes {
    fn set(&mut self, scene: Option<u64>, piece: Piece, shown: bool) {
        if let Some(scene) = scene
            && self.before.as_ref().is_none_or(|(id, _)| *id != scene)
        {
            self.before = Some((scene, self.now.clone()));
        }
        self.now.insert(piece, shown);
    }

    /// Takes back what `scene` changed.
    fn undo(&mut self, scene: u64) {
        if let Some((_, before)) = self.before.take_if(|(id, _)| *id == scene) {
            self.now = before;
        }
    }
}

/// The pieces that scenes have shown and hidden in the current area.
#[derive(Resource, Default)]
pub struct PieceEffects {
    /// The area that all of this belongs to.
    area: Weak<ParsedArea>,
    changes: Changes,
}

impl PieceEffects {
    /// Notes that `scene` shows or hides a piece. The change of a scene without
    /// a number is never undone.
    pub fn set(&mut self, scene: Option<u64>, record: String, piece: usize, shown: bool) {
        self.changes
            .set(scene, (record.to_ascii_lowercase(), piece), shown);
    }

    /// Whether any scene has changed a piece here.
    pub fn is_empty(&self) -> bool {
        self.changes.now.is_empty()
    }

    /// Whether a scene has shown or hidden piece `number` of `record`, which
    /// is in lower case. `None` leaves the piece to the placeable's own state.
    pub fn shown(&self, record: &str, number: usize) -> Option<bool> {
        if self.is_empty() {
            return None;
        }
        self.changes.now.get(&(record.to_string(), number)).copied()
    }
}

/// Forgets the changes of an area the player has left. This runs before the
/// scene, so what a scene changes always belongs to the area it plays in.
pub(crate) fn follow_area(
    mut effects: ResMut<PieceEffects>,
    parsed: Option<Res<openhero_state::ParsedAreaCache>>,
) {
    let area = parsed.map_or_else(Weak::new, |parsed| Arc::downgrade(&parsed.0));
    if !Weak::ptr_eq(&area, &effects.area) {
        *effects = PieceEffects { area, ..default() };
    }
}

/// Takes back what a scene changed when the player leaves it part way.
pub(crate) fn run(game: Res<Game>, mut effects: ResMut<PieceEffects>) {
    if let Some(left) = game.scene.cancelled() {
        effects.changes.undo(left.from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(effects: &mut PieceEffects, scene: Option<u64>, number: usize, shown: bool) {
        effects.set(scene, "plc.Hall".into(), number, shown);
    }

    #[test]
    fn a_piece_no_scene_named_is_left_to_its_own_state() {
        let mut effects = PieceEffects::default();
        assert_eq!(effects.shown("plc.hall", 1), None);
        set(&mut effects, None, 1, true);
        set(&mut effects, None, 2, false);
        assert_eq!(effects.shown("plc.hall", 1), Some(true));
        assert_eq!(effects.shown("plc.hall", 2), Some(false));
        assert_eq!(effects.shown("plc.hall", 3), None);
        assert_eq!(effects.shown("plc.door", 1), None);
    }

    #[test]
    fn a_scene_left_part_way_takes_back_only_its_own_changes() {
        let mut effects = PieceEffects::default();
        set(&mut effects, Some(1), 1, true);
        set(&mut effects, Some(2), 1, false);
        set(&mut effects, Some(2), 2, true);
        // The first scene is over, so nothing takes it back any more.
        effects.changes.undo(1);
        assert_eq!(effects.shown("plc.hall", 1), Some(false));
        effects.changes.undo(2);
        assert_eq!(effects.shown("plc.hall", 1), Some(true));
        assert_eq!(effects.shown("plc.hall", 2), None);
        set(&mut effects, Some(3), 3, true);
        effects.changes.undo(2);
        assert_eq!(effects.shown("plc.hall", 3), Some(true));
    }

    #[test]
    fn leaving_the_area_forgets_what_scenes_changed() {
        let area = || {
            openhero_state::ParsedAreaCache(Arc::new(ParsedArea {
                area_id: String::new(),
                area_bytes: vec![],
                area: fmt_swtor::area::Area {
                    rooms: vec![],
                    assets: vec![],
                    paths: vec![],
                    name: String::new(),
                    id: 0,
                },
                rooms: vec![],
                room_schemes: vec![],
            }))
        };
        let mut app = App::new();
        app.init_resource::<PieceEffects>()
            .insert_resource(area())
            .add_systems(Update, follow_area);
        app.update();
        set(
            &mut app.world_mut().resource_mut::<PieceEffects>(),
            None,
            1,
            true,
        );
        app.update();
        assert!(!app.world().resource::<PieceEffects>().is_empty());
        app.insert_resource(area());
        app.update();
        assert!(app.world().resource::<PieceEffects>().is_empty());
    }
}
