use crate::descriptors::Descriptors;
use crate::globals::Globals;
use crate::surface::region::Region;
use fnv::FnvHashMap;
use std::fmt::{Debug, Formatter};
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

type PoolInner<T> = Mutex<Vec<T>>;
type Constructor<Type, Description> = Box<dyn Fn(&Descriptors, &Description) -> Type>;

/// OpenHero patch: how many globals a pool keeps. Every region of the stage
/// needs its own, and the one that was used the longest ago makes room.
const MAX_GLOBALS: usize = 256;

/// OpenHero patch: a texture size that this many frames did not use is dropped.
const MAX_IDLE_FRAMES: u64 = 300;

#[derive(Debug, Default)]
pub struct TexturePool {
    pools: FnvHashMap<TextureKey, SizedPool>,
    globals_cache: FnvHashMap<GlobalsKey, CachedGlobals>,
    /// OpenHero patch: counts the calls of `end_frame`.
    frame: u64,
    /// OpenHero patch: counts the calls of `get_globals`.
    globals_uses: u64,
}

/// OpenHero patch: the textures of one size and kind.
#[derive(Debug)]
struct SizedPool {
    textures: BufferPool<(wgpu::Texture, wgpu::TextureView), AlwaysCompatible>,
    /// Bytes of every texture made here. The pool keeps its textures until it
    /// is dropped, so this is also what it holds.
    bytes: Arc<AtomicU64>,
    /// The frame that took a texture from here last.
    last_used: u64,
}

/// OpenHero patch: globals, and the count of `globals_uses` at their last use.
#[derive(Debug)]
struct CachedGlobals {
    globals: Arc<Globals>,
    last_used: u64,
}

impl TexturePool {
    pub fn new() -> Self {
        Default::default()
    }

    pub fn get_texture(
        &mut self,
        descriptors: &Descriptors,
        size: wgpu::Extent3d,
        usage: wgpu::TextureUsages,
        format: wgpu::TextureFormat,
        sample_count: u32,
    ) -> PoolEntry<(wgpu::Texture, wgpu::TextureView), AlwaysCompatible> {
        let key = TextureKey {
            size,
            usage,
            format,
            sample_count,
        };
        let pool = self.pools.entry(key).or_insert_with(|| {
            let label = if cfg!(feature = "render_debug_labels") {
                use std::sync::atomic::{AtomicU32, Ordering};
                static ID_COUNT: AtomicU32 = AtomicU32::new(0);
                let id = ID_COUNT.fetch_add(1, Ordering::Relaxed);
                create_debug_label!("Pooled texture {}", id)
            } else {
                None
            };
            let bytes = Arc::new(AtomicU64::new(0));
            let made = bytes.clone();
            let textures = BufferPool::new(Box::new(
                move |descriptors: &Descriptors, _: &AlwaysCompatible| {
                    made.fetch_add(texture_bytes(size, format, sample_count), Ordering::Relaxed);
                    let texture = descriptors.device.create_texture(&wgpu::TextureDescriptor {
                        label: label.as_deref(),
                        size,
                        mip_level_count: 1,
                        sample_count,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        view_formats: &[format],
                        usage,
                    });
                    let view = texture.create_view(&Default::default());
                    (texture, view)
                },
            ));
            SizedPool {
                textures,
                bytes,
                last_used: 0,
            }
        });
        pool.last_used = self.frame;
        pool.textures.take(descriptors, AlwaysCompatible)
    }

    /// Bytes of texture memory this pool holds, in use or waiting for reuse.
    pub fn held_bytes(&self) -> u64 {
        self.pools
            .values()
            .map(|pool| pool.bytes.load(Ordering::Relaxed))
            .sum()
    }

    /// OpenHero patch: lets go of textures that recent frames did not use, for a
    /// pool that lives across frames. It keeps at most `idle_budget` bytes of
    /// textures in sizes that the frame that just ended did not use. The sizes
    /// that were used last are kept first.
    pub fn end_frame(&mut self, idle_budget: u64) {
        let frame = self.frame;
        self.frame += 1;
        let idle = self
            .pools
            .iter()
            .filter(|(_, pool)| pool.last_used < frame)
            .map(|(key, pool)| {
                let bytes = pool.bytes.load(Ordering::Relaxed);
                (*key, frame - pool.last_used, bytes)
            })
            .collect();
        for key in sizes_to_drop(idle, idle_budget) {
            self.pools.remove(&key);
        }
    }

    pub fn get_globals(
        &mut self,
        descriptors: &Descriptors,
        stage: wgpu::Extent3d,
        region: Region,
    ) -> Arc<Globals> {
        let key = GlobalsKey { stage, region };
        self.globals_uses += 1;
        if self.globals_cache.len() >= MAX_GLOBALS && !self.globals_cache.contains_key(&key) {
            let oldest = self
                .globals_cache
                .iter()
                .min_by_key(|(_, cached)| cached.last_used)
                .map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                self.globals_cache.remove(&oldest);
            }
        }
        let cached = self
            .globals_cache
            .entry(key)
            .or_insert_with(|| CachedGlobals {
                globals: Arc::new(Globals::new(
                    &descriptors.device,
                    &descriptors.bind_layouts.globals,
                    stage,
                    region,
                )),
                last_used: 0,
            });
        cached.last_used = self.globals_uses;
        cached.globals.clone()
    }
}

/// OpenHero patch: which idle sizes `TexturePool::end_frame` drops. Each entry
/// of `idle` is a size, the number of frames since its last use and its bytes.
fn sizes_to_drop<K>(mut idle: Vec<(K, u64, u64)>, budget: u64) -> Vec<K> {
    idle.sort_by_key(|(_, frames, _)| *frames);
    let mut kept = 0;
    idle.into_iter()
        .filter_map(|(key, frames, bytes)| {
            if frames <= MAX_IDLE_FRAMES && kept + bytes <= budget {
                kept += bytes;
                None
            } else {
                Some(key)
            }
        })
        .collect()
}

/// The size of a pooled texture's pixels: one mip, every sample.
fn texture_bytes(size: wgpu::Extent3d, format: wgpu::TextureFormat, sample_count: u32) -> u64 {
    u64::from(size.width)
        * u64::from(size.height)
        * u64::from(size.depth_or_array_layers)
        * u64::from(sample_count)
        * u64::from(format.block_copy_size(None).unwrap_or(4))
}

#[derive(Copy, Clone, Debug, Hash, Eq, PartialEq)]
struct TextureKey {
    size: wgpu::Extent3d,
    usage: wgpu::TextureUsages,
    format: wgpu::TextureFormat,
    sample_count: u32,
}

#[derive(Copy, Clone, Debug, Hash, Eq, PartialEq)]
struct GlobalsKey {
    stage: wgpu::Extent3d,
    region: Region,
}

pub trait BufferDescription: Clone + Debug {
    type Cost: Ord;

    /// If the potential buffer represented by this description (`self`)
    /// fits another existing buffer and its description (`other`),
    /// return the cost to use that buffer instead of making a new one.
    ///
    /// Cost is an arbitrary unit, but lower is better.
    /// None means that the other buffer cannot be used in place of this one.
    fn cost_to_use(&self, other: &Self) -> Option<Self::Cost>;
}

#[derive(Clone, Debug)]
pub struct AlwaysCompatible;

impl BufferDescription for AlwaysCompatible {
    type Cost = ();

    fn cost_to_use(&self, _other: &Self) -> Option<()> {
        Some(())
    }
}

pub struct BufferPool<Type, Description: BufferDescription> {
    available: Arc<PoolInner<(Type, Description)>>,
    constructor: Constructor<Type, Description>,
}

impl<Type, Description: BufferDescription> Debug for BufferPool<Type, Description> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BufferPool").finish()
    }
}

impl<Type, Description: BufferDescription> BufferPool<Type, Description> {
    pub fn new(constructor: Constructor<Type, Description>) -> Self {
        Self {
            available: Arc::new(Mutex::new(vec![])),
            constructor,
        }
    }

    pub fn take(
        &self,
        descriptors: &Descriptors,
        description: Description,
    ) -> PoolEntry<Type, Description> {
        let mut guard = self
            .available
            .lock()
            .expect("Should not be able to lock recursively");
        let mut best: Option<(Description::Cost, usize)> = None;
        for i in 0..guard.len() {
            if let Some(cost) = description.cost_to_use(&guard[i].1) {
                if let Some(best) = &mut best {
                    if best.0 > cost {
                        *best = (cost, i);
                    }
                } else if best.is_none() {
                    best = Some((cost, i));
                }
            }
        }

        let (item, used_description) = if let Some((_, best)) = best {
            guard.swap_remove(best)
        } else {
            let item = (self.constructor)(descriptors, &description);
            (item, description)
        };
        PoolEntry {
            item: Some(item),
            description: used_description,
            pool: Arc::downgrade(&self.available),
        }
    }
}

pub struct PoolEntry<Type, Description: BufferDescription> {
    item: Option<Type>,
    description: Description,
    pool: Weak<PoolInner<(Type, Description)>>,
}

impl<Type: PartialEq, Description: BufferDescription> PartialEq for PoolEntry<Type, Description> {
    fn eq(&self, other: &Self) -> bool {
        Weak::ptr_eq(&self.pool, &other.pool) && self.item.eq(&other.item)
    }
}

impl<Type, Description: BufferDescription> Debug for PoolEntry<Type, Description>
where
    Type: Debug,
{
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PoolEntry").field(&self.item).finish()
    }
}

impl<Type, Description: BufferDescription> Drop for PoolEntry<Type, Description> {
    fn drop(&mut self) {
        if let Some(item) = self.item.take()
            && let Some(pool) = self.pool.upgrade()
        {
            pool.lock()
                .expect("Should not be able to lock recursively")
                .push((item, self.description.clone()))
        }
    }
}

impl<Type, Description: BufferDescription> Deref for PoolEntry<Type, Description> {
    type Target = Type;

    fn deref(&self) -> &Self::Target {
        self.item.as_ref().expect("Item should exist until dropped")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_sizes_are_dropped_by_age_and_budget() {
        let idle = vec![
            ("old", MAX_IDLE_FRAMES + 1, 1),
            ("third", 9, 40),
            ("first", 1, 60),
            ("second", 2, 50),
        ];
        // The first and the third fit in 100 bytes, the second does not.
        assert_eq!(sizes_to_drop(idle.clone(), 100), ["second", "old"]);
        assert_eq!(sizes_to_drop(idle.clone(), 1000), ["old"]);
        assert_eq!(sizes_to_drop(idle, 0), ["first", "second", "third", "old"]);
    }
}
