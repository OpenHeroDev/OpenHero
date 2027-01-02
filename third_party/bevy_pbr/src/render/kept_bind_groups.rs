//! OpenHero change: this whole file is new. Bind groups stay from one frame to the next here.

use core::{hash::Hash, mem, num::NonZeroU64};

use bevy_platform::collections::HashMap;
use bevy_render::{
    render_resource::{BindGroup, BindGroupEntry, BindGroupLayout, BindingResource, Buffer},
    renderer::RenderDevice,
};

/// The bind groups of the last frame, each at its own place.
///
/// Bevy made many bind groups anew in every frame, although their buffers were the same as in the
/// frame before. [`KeptBindGroups::get`] makes one only if something in it has changed.
pub struct KeptBindGroups<Place> {
    groups: HashMap<Place, KeptBindGroup>,
}

struct KeptBindGroup {
    bindings: Vec<KeptBinding>,
    bind_group: BindGroup,
    is_used: bool,
}

/// What a bind group has at one of its bindings. The buffer is the same one only if it is equal to
/// this one. It cannot be freed while this is here, so no newer buffer can look like it.
struct KeptBinding {
    binding: u32,
    buffer: Buffer,
    offset: u64,
    size: Option<NonZeroU64>,
}

impl KeptBinding {
    /// `None` for anything that is not a buffer.
    fn new(entry: &BindGroupEntry) -> Option<Self> {
        let BindingResource::Buffer(buffer) = &entry.resource else {
            return None;
        };
        Some(Self {
            binding: entry.binding,
            buffer: buffer.buffer.clone().into(),
            offset: buffer.offset,
            size: buffer.size,
        })
    }

    fn is(&self, entry: &BindGroupEntry) -> bool {
        matches!(&entry.resource, BindingResource::Buffer(buffer)
            if self.binding == entry.binding
                && self.offset == buffer.offset
                && self.size == buffer.size
                && *self.buffer == *buffer.buffer)
    }
}

impl<Place> Default for KeptBindGroups<Place> {
    fn default() -> Self {
        Self {
            groups: HashMap::default(),
        }
    }
}

impl<Place: Eq + Hash> KeptBindGroups<Place> {
    /// Returns a bind group with these entries. It is the one that was at this place before, if
    /// that one has the same entries. A place must always ask for the same layout.
    ///
    /// Bind groups with anything else than buffers in them are made anew every time.
    pub fn get(
        &mut self,
        place: Place,
        device: &RenderDevice,
        label: &str,
        layout: impl FnOnce() -> BindGroupLayout,
        entries: &[BindGroupEntry],
    ) -> BindGroup {
        if let Some(kept) = self.groups.get_mut(&place)
            && kept.bindings.len() == entries.len()
            && (kept.bindings.iter().zip(entries)).all(|(kept, entry)| kept.is(entry))
        {
            kept.is_used = true;
            return kept.bind_group.clone();
        }
        let bind_group = device.create_bind_group(label, &layout(), entries);
        let bindings: Option<Vec<_>> = entries.iter().map(KeptBinding::new).collect();
        if let Some(bindings) = bindings {
            self.groups.insert(
                place,
                KeptBindGroup {
                    bindings,
                    bind_group: bind_group.clone(),
                    is_used: true,
                },
            );
        }
        bind_group
    }

    /// Lets go of the bind groups that nobody asked for since the last call. It belongs at the
    /// end of a frame.
    pub fn forget_unused(&mut self) {
        self.groups.retain(|_, kept| mem::take(&mut kept.is_used));
    }
}
