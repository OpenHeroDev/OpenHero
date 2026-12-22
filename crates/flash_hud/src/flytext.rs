//! Native floating combat and status text (`SF_GFx_TextRenderer` / `RSS_GUIFlyText`).
//!
//! Manages world-anchored floating numbers and combat callouts (damage,
//! critical hits, healing, deflect/absorb, status states, and experience gains)
//! with per-channel screen anchoring, smooth drift, scale pop, outline scaling,
//! alpha fade-out, and SWTOR preference category toggles.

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

/// Screen-space channel lane matching SWTOR's `RSS_GUIFlyText` layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlytextChannel {
    /// Outgoing damage and criticals rising above the target.
    OutgoingDamage,
    /// Incoming damage arcing down-left beside the player so it does not overlap heals.
    IncomingDamage,
    /// Incoming and outgoing healing rising slightly right.
    Healing,
    /// Mitigation and combat state callouts (`Parry`, `Stunned`, `Resolve Full`).
    Status,
    /// Experience and Legacy XP gains rising above the player.
    Experience,
}

impl FlytextKind {
    /// Screen-space channel lane for this category.
    pub fn channel(self) -> FlytextChannel {
        match self {
            Self::Damage | Self::CriticalDamage => FlytextChannel::OutgoingDamage,
            Self::IncomingDamage => FlytextChannel::IncomingDamage,
            Self::Heal => FlytextChannel::Healing,
            Self::Mitigated | Self::Status => FlytextChannel::Status,
            Self::Experience => FlytextChannel::Experience,
        }
    }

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

/// Per-category preference toggles and scaling for floating combat text.
#[derive(Debug, Clone, PartialEq)]
pub struct FlytextSettings {
    pub enabled: bool,
    pub scale: f32,
    pub show_damage: bool,
    pub show_incoming_damage: bool,
    pub show_healing: bool,
    pub show_mitigation: bool,
    pub show_status: bool,
    pub show_experience: bool,
}

impl Default for FlytextSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            scale: 1.0,
            show_damage: true,
            show_incoming_damage: true,
            show_healing: true,
            show_mitigation: true,
            show_status: true,
            show_experience: true,
        }
    }
}

impl FlytextSettings {
    /// Returns whether entries of `kind` should be emitted under the current toggles.
    pub fn allows(&self, kind: FlytextKind) -> bool {
        if !self.enabled {
            return false;
        }
        match kind {
            FlytextKind::Damage | FlytextKind::CriticalDamage => self.show_damage,
            FlytextKind::IncomingDamage => self.show_incoming_damage,
            FlytextKind::Heal => self.show_healing,
            FlytextKind::Mitigated => self.show_mitigation,
            FlytextKind::Status => self.show_status,
            FlytextKind::Experience => self.show_experience,
        }
    }

    /// Applies one SWTOR preference key/value pair (`FlyText_*`). Returns `true`
    /// if the key was recognized.
    pub fn apply_option(&mut self, key: &str, value: &str) -> bool {
        let on = value == "true" || value == "1";
        match key {
            "FlyText_Enabled" | "GUI_FlyTextEnabled" => self.enabled = on,
            "FlyText_Scale" | "GUI_FlyTextScale" => {
                if let Ok(v) = value.parse::<f32>() {
                    self.scale = v.clamp(0.5, 2.0);
                }
            }
            "FlyText_Damage" | "GUI_FlyTextDamage" => self.show_damage = on,
            "FlyText_IncomingDamage" | "GUI_FlyTextIncomingDamage" => {
                self.show_incoming_damage = on;
            }
            "FlyText_Healing" | "GUI_FlyTextHealing" => self.show_healing = on,
            "FlyText_Mitigation" | "GUI_FlyTextMitigation" => self.show_mitigation = on,
            "FlyText_Status" | "GUI_FlyTextStatus" => self.show_status = on,
            "FlyText_Experience" | "GUI_FlyTextExperience" => self.show_experience = on,
            _ => return false,
        }
        true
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
    pub channel: FlytextChannel,
    pub world_pos: [f32; 3],
    pub screen_offset_x: f32,
    pub screen_offset_y: f32,
    pub font_size: f32,
    pub base_font_size: f32,
    pub pop_scale: f32,
    pub outline_alpha: f32,
    pub color: [f32; 4],
}

use std::collections::VecDeque;

/// Maximum number of active flytext entries retained at once.
pub const MAX_FLYTEXT_ENTRIES: usize = 64;

/// Container and animator for active `SF_GFx_TextRenderer` flytext items.
#[derive(Debug, Default)]
pub struct FlytextQueue {
    next_id: u64,
    entries: VecDeque<FlytextEntry>,
    eval_buf: Vec<EvaluatedFlytext>,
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
        let lane_bias = match kind.channel() {
            FlytextChannel::IncomingDamage => -44.0,
            FlytextChannel::Healing => 44.0,
            FlytextChannel::OutgoingDamage
            | FlytextChannel::Status
            | FlytextChannel::Experience => 0.0,
        };
        if self.entries.len() >= MAX_FLYTEXT_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(FlytextEntry {
            id,
            text: text.into(),
            kind,
            world_pos,
            age: 0.0,
            duration: kind.duration(),
            horizontal_offset: spread + lane_bias,
        });
        id
    }

    /// Spawns one flytext entry only if `settings.allows(kind)` is true.
    pub fn spawn_filtered(
        &mut self,
        text: impl Into<String>,
        kind: FlytextKind,
        world_pos: [f32; 3],
        settings: &FlytextSettings,
    ) -> Option<u64> {
        if !settings.allows(kind) {
            return None;
        }
        Some(self.spawn(text, kind, world_pos))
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

    /// Evaluate animated screen offsets, scale pop, outline strength, and fade alpha
    /// for all active items into a persistent internal buffer.
    pub fn evaluate(&mut self) -> &[EvaluatedFlytext] {
        let len = self.entries.len();
        for (i, e) in self.entries.iter().enumerate() {
            let t = (e.age / e.duration.max(0.01)).clamp(0.0, 1.0);
            let channel = e.kind.channel();
            let (drift_x, drift_y) = match channel {
                FlytextChannel::IncomingDamage => (-18.0 * t, 28.0 * t - 24.0 * (1.0 - t)),
                FlytextChannel::Status => (0.0, -48.0 * t - 18.0),
                FlytextChannel::Experience => (0.0, -82.0 * t),
                FlytextChannel::OutgoingDamage | FlytextChannel::Healing => (0.0, -68.0 * t),
            };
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
            let clamped_alpha = alpha.clamp(0.0, 1.0);
            let mut color = e.kind.color();
            color[3] *= clamped_alpha;
            let screen_offset_x = e.horizontal_offset + drift_x;
            let screen_offset_y = drift_y;
            let base_font_size = e.kind.base_size();
            let font_size = base_font_size * scale;
            let outline_alpha = clamped_alpha * 0.90;

            if let Some(slot) = self.eval_buf.get_mut(i) {
                slot.text.clone_from(&e.text);
                slot.channel = channel;
                slot.world_pos = e.world_pos;
                slot.screen_offset_x = screen_offset_x;
                slot.screen_offset_y = screen_offset_y;
                slot.font_size = font_size;
                slot.base_font_size = base_font_size;
                slot.pop_scale = scale;
                slot.outline_alpha = outline_alpha;
                slot.color = color;
            } else {
                self.eval_buf.push(EvaluatedFlytext {
                    text: e.text.clone(),
                    channel,
                    world_pos: e.world_pos,
                    screen_offset_x,
                    screen_offset_y,
                    font_size,
                    base_font_size,
                    pop_scale: scale,
                    outline_alpha,
                    color,
                });
            }
        }
        self.eval_buf.truncate(len);
        &self.eval_buf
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

    #[test]
    fn flytext_settings_filter_categories_and_assign_channel_lanes() {
        let mut settings = FlytextSettings::default();
        assert!(settings.apply_option("FlyText_Healing", "false"));
        assert!(settings.apply_option("FlyText_Scale", "1.5"));
        assert!(!settings.apply_option("Unrelated_Key", "1"));
        assert!(!settings.allows(FlytextKind::Heal));
        assert!(settings.allows(FlytextKind::IncomingDamage));
        assert!((settings.scale - 1.5).abs() < 1e-4);

        let mut q = FlytextQueue::new();
        assert!(
            q.spawn_filtered("+200", FlytextKind::Heal, [0.0, 2.0, 0.0], &settings)
                .is_none()
        );
        assert!(
            q.spawn_filtered(
                "-90",
                FlytextKind::IncomingDamage,
                [0.0, 2.0, 0.0],
                &settings
            )
            .is_some()
        );
        assert!(
            q.spawn_filtered("120", FlytextKind::Damage, [0.0, 2.0, 0.0], &settings)
                .is_some()
        );
        let eval = q.evaluate();
        assert_eq!(eval.len(), 2);
        assert_eq!(eval[0].channel, FlytextChannel::IncomingDamage);
        assert!(eval[0].screen_offset_x < 0.0);
        assert_eq!(eval[1].channel, FlytextChannel::OutgoingDamage);
    }
}
