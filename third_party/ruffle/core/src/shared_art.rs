//! Shares prepared pictures and shapes between imports of one file.
//! (OpenHero patch.)
//!
//! Each import of a file is a movie of its own, but the pictures and shapes it
//! defines are the same in all of them, and nothing writes to them once they
//! are prepared. So the second import to draw one uses what the first prepared.

use ruffle_render::backend::{ShapeHandle, ShapeHandleImpl};
use ruffle_render::bitmap::{BitmapHandle, BitmapHandleImpl};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use swf::CharacterId;

/// How far apart, as a ratio, the scales of two shapes may be for one to stand
/// in for the other. A shape prepared for a smaller scale has coarser curves,
/// so this is much stricter than what one import accepts from itself.
const SAME_SCALE: f32 = 1.1;

/// What the imports of a player have prepared and shared.
#[derive(Clone, Copy, Debug, Default)]
pub struct ArtStats {
    pub pictures: u32,
    pub pictures_reused: u32,
    /// The size of the pictures those would have been, unpacked.
    pub picture_bytes_reused: u64,
    pub shapes: u32,
    pub shapes_reused: u32,
}

/// The prepared pictures and shapes of one file. Holds none of them: they go
/// with the last movie that uses them.
#[derive(Debug, Default)]
pub struct SharedArt {
    pictures: RefCell<HashMap<CharacterId, Weak<dyn BitmapHandleImpl>>>,
    shapes: RefCell<HashMap<CharacterId, Vec<SharedShape>>>,
    stats: Rc<Cell<ArtStats>>,
}

#[derive(Debug)]
struct SharedShape {
    scale: f32,
    /// The pictures it is filled with. An importer's symbols can take the
    /// place of the file's own, so two imports may fill one shape differently.
    fills: Vec<Option<Weak<dyn BitmapHandleImpl>>>,
    handle: Weak<dyn ShapeHandleImpl>,
}

impl SharedArt {
    pub(crate) fn new(stats: Rc<Cell<ArtStats>>) -> Self {
        Self {
            stats,
            ..Default::default()
        }
    }

    fn count(&self, change: impl FnOnce(&mut ArtStats)) {
        let mut stats = self.stats.get();
        change(&mut stats);
        self.stats.set(stats);
    }

    /// The picture `id`, if another import prepared it. `bytes` is its size.
    pub(crate) fn picture(&self, id: CharacterId, bytes: u64) -> Option<BitmapHandle> {
        let handle = self.pictures.borrow().get(&id)?.upgrade()?;
        self.count(|s| {
            s.pictures_reused += 1;
            s.picture_bytes_reused += bytes;
        });
        Some(BitmapHandle(handle))
    }

    pub(crate) fn add_picture(&self, id: CharacterId, handle: &BitmapHandle) {
        self.count(|s| s.pictures += 1);
        self.pictures
            .borrow_mut()
            .insert(id, Arc::downgrade(&handle.0));
    }

    /// The shape `id` and the scale it was prepared for, if another import
    /// prepared it for about this scale and with the same pictures.
    pub(crate) fn shape(
        &self,
        id: CharacterId,
        scale: f32,
        fills: &[Option<BitmapHandle>],
    ) -> Option<(f32, ShapeHandle)> {
        let shapes = self.shapes.borrow();
        let found = shapes.get(&id)?.iter().find_map(|shape| {
            let ratio = scale / shape.scale;
            // Not a number when both are zero, which matches nothing.
            let close = (1.0 / SAME_SCALE..=SAME_SCALE).contains(&ratio);
            (close && same_fills(&shape.fills, fills))
                .then(|| shape.handle.upgrade())
                .flatten()
                .map(|handle| (shape.scale, ShapeHandle(handle)))
        })?;
        self.count(|s| s.shapes_reused += 1);
        Some(found)
    }

    pub(crate) fn add_shape(
        &self,
        id: CharacterId,
        scale: f32,
        fills: &[Option<BitmapHandle>],
        handle: &ShapeHandle,
    ) {
        self.count(|s| s.shapes += 1);
        let mut shapes = self.shapes.borrow_mut();
        let known = shapes.entry(id).or_default();
        known.retain(|shape| shape.handle.strong_count() > 0);
        known.push(SharedShape {
            scale,
            fills: fills
                .iter()
                .map(|fill| fill.as_ref().map(|f| Arc::downgrade(&f.0)))
                .collect(),
            handle: Arc::downgrade(&handle.0),
        });
    }
}

/// A `Weak` keeps its address from being used again, so equal addresses are
/// the same picture even after it is gone.
fn same_fills(known: &[Option<Weak<dyn BitmapHandleImpl>>], now: &[Option<BitmapHandle>]) -> bool {
    known.len() == now.len()
        && known.iter().zip(now).all(|pair| match pair {
            (Some(known), Some(now)) => std::ptr::addr_eq(known.as_ptr(), Arc::as_ptr(&now.0)),
            (None, None) => true,
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Fake;
    impl BitmapHandleImpl for Fake {}
    impl ShapeHandleImpl for Fake {}

    fn picture() -> Option<BitmapHandle> {
        Some(BitmapHandle(Arc::new(Fake)))
    }

    #[test]
    fn a_shape_is_shared_only_at_its_scale_and_with_its_pictures() {
        let art = SharedArt::default();
        let (red, blue) = (picture(), picture());
        let shape = ShapeHandle(Arc::new(Fake));
        let fills = [red.clone(), None];
        art.add_shape(1, 1.0, &fills, &shape);

        let (scale, found) = art.shape(1, 1.05, &fills).expect("the same shape");
        assert_eq!(scale, 1.0);
        assert!(Arc::ptr_eq(&found.0, &shape.0));
        assert!(art.shape(1, 1.5, &fills).is_none(), "another scale");
        assert!(art.shape(1, 0.0, &fills).is_none(), "no scale");
        assert!(art.shape(2, 1.0, &fills).is_none(), "another shape");
        assert!(art.shape(1, 1.0, &[blue, None]).is_none());
        assert!(art.shape(1, 1.0, &[red.clone(), red.clone()]).is_none());
        assert!(art.shape(1, 1.0, &[red]).is_none());

        drop((shape, found));
        assert!(art.shape(1, 1.0, &fills).is_none(), "nothing kept it");
    }

    #[test]
    fn a_picture_goes_with_its_last_user() {
        let art = SharedArt::default();
        let picture = picture().unwrap();
        art.add_picture(1, &picture);
        assert_eq!(art.picture(1, 8), Some(picture.clone()));
        assert_eq!(art.stats.get().picture_bytes_reused, 8);
        drop(picture);
        assert!(art.picture(1, 8).is_none());
    }
}
