//! Native floating combat and status text (`SF_GFx_TextRenderer` / `RSS_GUIFlyText`).
//!
//! Manages world-anchored floating numbers and combat callouts (damage,
//! critical hits, healing, deflect/absorb, and experience gains) with smooth
//! upward drift, scale pop, and alpha fade-out.

/// Visual style category for one floating combat text entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlytextKind {
    Damage,
    CriticalDamage,
    IncomingDamage,
    Heal,
    Mitigated,
    Experience,
    Status,
}

impl FlytextKind {
    /// Default RGBA colour for this flytext category.
    pub fn color(self) -> [f32; 4] {
        match self {
            Self::Damage => [1.0, 0.92, 0.35, 1.0],
            Self::CriticalDamage => [1.0, 0.55, 0.15, 1.0],
            Self::IncomingDamage => [1.0, 0.28, 0.25, 1.0],
            Self::Heal => [0.35, 0.95, 0.45, 1.0],
            Self::Mitigated => [0.75, 0.82, 0.92, 1.0],
            Self::Experience => [0.75, 0.48, 1.0, 1.0],
            Self::Status => [0.95, 0.95, 0.98, 1.0],
        }
    }

    /// Base font size in pixels at 1.0 scale.
    pub fn base_size(self) -> f32 {
        match self {
            Self::CriticalDamage => 30.0,
            Self::Damage | Self::IncomingDamage | Self::Heal => 22.0,
            Self::Mitigated | Self::Experience | Self::Status => 18.0,
        }
    }

    /// Total display duration in seconds.
    pub fn duration(self) -> f32 {
        match self {
            Self::CriticalDamage => 1.6,
            Self::Experience => 2.0,
            _ => 1.25,
        }
    }
}

/// One active floating text item in world space.
#[derive(Debug, Clone, PartialEq)]
pub struct FlytextEntry {
    pub id: u64,
    pub text: String,
    pub kind: FlytextKind,
    pub world_pos: [f32; 3],
    pub age: f32,
    pub duration: f32,
    pub horizontal_offset: f32,
}

/// Evaluated screen-space draw state for one flytext item.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedFlytext {
    pub text: String,
    pub world_pos: [f32; 3],
    pub screen_offset_x: f32,
    pub screen_offset_y: f32,
    pub font_size: f32,
    pub base_font_size: f32,
    pub pop_scale: f32,
    pub color: [f32; 4],
}

/// Container and animator for active `SF_GFx_TextRenderer` flytext items.
#[derive(Debug, Default)]
pub struct FlytextQueue {
    next_id: u64,
    entries: Vec<FlytextEntry>,
}

impl FlytextQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spawn(
        &mut self,
        text: impl Into<String>,
        kind: FlytextKind,
        world_pos: [f32; 3],
    ) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        // Deterministic alternating horizontal spread so simultaneous hits do not overlap.
        let spread = match id % 5 {
            0 => 0.0,
            1 => 18.0,
            2 => -18.0,
            3 => 34.0,
            _ => -34.0,
        };
        self.entries.push(FlytextEntry {
            id,
            text: text.into(),
            kind,
            world_pos,
            age: 0.0,
            duration: kind.duration(),
            horizontal_offset: spread,
        });
        id
    }

    pub fn tick(&mut self, dt_secs: f32) {
        if dt_secs <= 0.0 {
            return;
        }
        for e in &mut self.entries {
            e.age += dt_secs;
        }
        self.entries.retain(|e| e.age < e.duration);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Evaluate animated screen offsets, scale pop, and fade alpha for all active items.
    pub fn evaluate(&self) -> Vec<EvaluatedFlytext> {
        self.entries
            .iter()
            .map(|e| {
                let t = (e.age / e.duration.max(0.01)).clamp(0.0, 1.0);
                let rise = -68.0 * t;
                let scale = if t < 0.14 {
                    0.75 + (t / 0.14) * 0.45
                } else if t < 0.28 {
                    1.20 - ((t - 0.14) / 0.14) * 0.20
                } else {
                    1.0
                };
                let alpha = if t > 0.65 {
                    1.0 - (t - 0.65) / 0.35
                } else {
                    1.0
                };
                let mut color = e.kind.color();
                color[3] *= alpha.clamp(0.0, 1.0);
                EvaluatedFlytext {
                    text: e.text.clone(),
                    world_pos: e.world_pos,
                    screen_offset_x: e.horizontal_offset,
                    screen_offset_y: rise,
                    font_size: e.kind.base_size() * scale,
                    base_font_size: e.kind.base_size(),
                    pop_scale: scale,
                    color,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flytext_rises_fades_and_expires() {
        let mut q = FlytextQueue::new();
        q.spawn("1245", FlytextKind::CriticalDamage, [0.0, 2.0, 0.0]);
        assert_eq!(q.len(), 1);
        q.tick(0.5);
        let items = q.evaluate();
        assert_eq!(items.len(), 1);
        assert!(items[0].screen_offset_y < 0.0);
        assert!((items[0].color[3] - 1.0).abs() < 1e-3);
        q.tick(0.9);
        let faded = q.evaluate();
        assert_eq!(faded.len(), 1);
        assert!(faded[0].color[3] < 0.5);
        q.tick(0.5);
        assert!(q.is_empty());
    }

    #[test]
    fn flytext_base_font_size_stays_constant_during_pop() {
        let mut q = FlytextQueue::new();
        q.spawn("500", FlytextKind::Damage, [0.0, 2.0, 0.0]);
        let mut scales = Vec::new();
        let mut base_sizes = Vec::new();
        for _ in 0..5 {
            q.tick(0.05);
            let items = q.evaluate();
            assert_eq!(items.len(), 1);
            scales.push(items[0].pop_scale);
            base_sizes.push(items[0].base_font_size);
        }
        assert!(base_sizes.windows(2).all(|w| w[0] == w[1]));
        assert!(scales.windows(2).any(|w| (w[0] - w[1]).abs() > 1e-4));
    }
}
