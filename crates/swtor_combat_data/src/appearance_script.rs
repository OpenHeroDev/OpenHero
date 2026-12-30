//! The appearance script runner: one live run of an `epp.` script.
//!
//! A script is a list of steps. Each step has conditions and commands. A
//! step runs when what it waits on happens:
//!
//! - A step without a trigger runs when the script starts, in step order.
//! - A step in the caster note list runs when the caster's animation reaches
//!   that note. A step in the target note list runs on the target's note.
//!   The note numbers are the animation files' event numbers; 0 is the start
//!   of a clip, 1 its end and 2 its blend-out. A note step runs once per
//!   run. A step in the repeatable list runs on every note instead.
//! - A step in a projectile list runs every time the named projectile
//!   collides, comes near, or times out.
//! - When the script ends, every guaranteed step that no note has run yet
//!   runs, and then the end steps run. A projectile event does not count as
//!   that run.
//!
//! A run holds the combat results of its use as a queue. `GetNextResult`
//! takes the next result and makes it the current one. After the last one it
//! answers [`EffResult::TERMINATE`] and the current result stays. That answer
//! stops nothing but the pass over the steps without a trigger.
//! `ReplayAppearance` runs that pass again. An enemy's flurry replays itself
//! when its shoot animation ends, so it shoots once for each result and then
//! stops.
//!
//! Before a step runs, its conditions are checked in order, and the first
//! one that fails stops the step. An `Else` condition passes only when the
//! step before it failed and no step since then passed, which makes a chain
//! of `Else` steps an if and else-if chain.
//!
//! The rules come from the client's own scripts and the game data; see
//! `docs/FX-SCRIPT-RUNNER-PLAN.md`. The rules that are inferred are listed
//! there, in section 5, and marked here where they apply.

use std::collections::HashMap;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fmt_swtor::gom::epp::{self, Script, StepCondition};

use crate::fx::ResolvedFx;

/// When a script starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// When the ability is used: the ability names the script itself.
    Use,
    /// When the ability's effect lands on its target: an effect names the
    /// script.
    Hit,
    /// When the effect that names the script is removed: the end of a
    /// channel or of a buff.
    End,
}

/// Where in the ability's effects a script is played, so the runner can
/// check at play time whether the effects' conditions let it play.
#[derive(Debug, Clone)]
pub struct Gate {
    pub program: Arc<crate::effect_program::EffectProgram>,
    pub site: crate::effect_program::Site,
    /// The results the hit needs (`effResult` numbers); empty for any.
    pub results: Vec<i64>,
}

impl Gate {
    /// Whether the plays of a run of the program include this one.
    pub fn open(&self, plays: &[crate::effect_program::Play], result: Option<i64>) -> bool {
        plays
            .iter()
            .any(|p| p.site == self.site && p.results == self.results)
            && (self.results.is_empty()
                || result.is_none_or(|r| self.results.iter().any(|w| EffResult(r).matches(*w))))
    }
}

/// One clip a script's caster animation can play, with the action table's
/// flags for it.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipChoice {
    pub clip: String,
    /// It plays on the whole body, not only the upper body.
    pub full_body: bool,
    /// The body cannot move while it plays.
    pub locked: bool,
    /// It loops until something replaces it (the table's ambient flag).
    pub looped: bool,
    pub blend_in: Option<f32>,
    pub blend_out: Option<f32>,
}

/// A script with everything it plays resolved once, at load.
#[derive(Debug, Clone)]
pub struct ScriptPlan {
    /// The script's record name.
    pub name: String,
    pub start: Start,
    pub script: Script,
    /// The resolved effect of each entry of [`Script::effects`], or `None`
    /// when the entry plays no visual effect (a sound-only entry).
    pub effects: Vec<Option<Arc<ResolvedFx>>>,
    /// An effect that carries the voice cue of each entry of
    /// [`Script::voice_cues`] to the sound players.
    pub voices: Vec<Option<Arc<ResolvedFx>>>,
    /// The same for each entry of [`Script::weapon_events`].
    pub weapons: Vec<Option<Arc<ResolvedFx>>>,
    /// The weapon types the caster holds, by slot (see [`Context`]).
    pub caster_weapons: Vec<(i64, i64)>,
    /// For a script an effect plays, where it plays. `None` for a script the
    /// ability plays itself, which always plays.
    pub gate: Option<Gate>,
    /// The clips each entry of [`Script::actions`] can play on the caster,
    /// in order of preference. Empty for an action on the target and for an
    /// overlay reaction, which the body does not take from the script.
    pub action_clips: Vec<Vec<ClipChoice>>,
}

impl ScriptPlan {
    /// Whether the script launches a projectile.
    pub fn launches_projectile(&self) -> bool {
        self.script.launches_projectile()
    }
}

/// The weapon types (`cbtType`) by slot (`cbtSlot`) for one of OpenHero's
/// weapon names. Slot 5 is the primary melee slot, 3 the secondary melee
/// slot, 2 the primary ranged slot and 4 the secondary ranged slot. Type 3
/// is a lightsaber, 7 a double-bladed lightsaber, 2 a blaster pistol, 6 a
/// rifle and 8 an assault cannon.
pub fn weapon_slots(weapon: &str) -> Vec<(i64, i64)> {
    let w = weapon.to_ascii_lowercase();
    if w.contains("staff") || w.contains("double") || w.contains("2saber") || w == "polearm" {
        vec![(5, 7)]
    } else if w.contains("saber") && w.contains("dual") {
        vec![(5, 3), (3, 3)]
    } else if w.contains("saber") {
        vec![(5, 3)]
    } else if w.contains("pistol") && w.contains("dual") {
        vec![(2, 2), (4, 2)]
    } else if w.contains("pistol") {
        vec![(2, 2)]
    } else if w.contains("cannon") || w == "bfg" {
        vec![(2, 8)]
    } else if w.contains("rifle") {
        vec![(2, 6)]
    } else {
        Vec::new()
    }
}

/// A combat result, by the client's own numbers (`effResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffResult(pub i64);

impl EffResult {
    pub const OK: EffResult = EffResult(1);
    pub const RESISTED: EffResult = EffResult(3);
    pub const IMMUNE: EffResult = EffResult(10);
    pub const MISS: EffResult = EffResult(30);
    pub const PARRY: EffResult = EffResult(31);
    pub const CRIT: EffResult = EffResult(32);
    pub const DEFLECT: EffResult = EffResult(53);
    pub const DODGE: EffResult = EffResult(62);
    pub const GLANCE: EffResult = EffResult(63);
    /// The answer of `GetNextResult` when no result is left.
    pub const TERMINATE: EffResult = EffResult(66);
    pub const GLANCED_CRIT: EffResult = EffResult(111);

    /// Whether this result matches `want`. A glancing critical hit matches
    /// both a critical hit and a glancing hit, in either direction.
    pub fn matches(self, want: i64) -> bool {
        let (x, v) = (self.0, want);
        x == v || (x == 111 && (v == 32 || v == 63)) || (v == 111 && (x == 32 || x == 63))
    }
}

/// What a running script knows about the world when it checks a condition.
/// Each field is filled in by the caller; a field the caller cannot know
/// keeps its default, and the condition list in the plan says which
/// default each condition then sees.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub target_exists: bool,
    pub target_is_caster: bool,
    pub caster_in_combat: bool,
    pub caster_in_cover: bool,
    pub caster_stealthed: bool,
    pub caster_mounted: bool,
    /// The hit killed the target.
    pub death_blow: bool,
    /// The weapon type (`cbtType`) in each weapon slot of the caster, by the
    /// slot's number (`cbtSlot`: 2 primary ranged, 3 secondary melee,
    /// 4 secondary ranged, 5 primary melee).
    pub caster_weapons: Vec<(i64, i64)>,
    /// The same for the target.
    pub target_weapons: Vec<(i64, i64)>,
    /// A number from 0 to 1, drawn fresh for each random chance check.
    pub random: f32,
    /// Another run of the same script already played for the same use of
    /// the ability (another target of the same area attack).
    pub same_appearance_played: bool,
    /// Effect hue override passed from the ability, mount, or debug settings (`fxHueOverride`).
    pub fx_hue_override: Option<String>,
    /// Caster's equipped primary melee weapon crystal hue name (slot 5).
    pub caster_primary_melee_hue: Option<String>,
    /// Caster's equipped secondary melee weapon crystal hue name (slot 3).
    pub caster_secondary_melee_hue: Option<String>,
    /// Caster's equipped primary ranged weapon crystal hue name (slot 2).
    pub caster_primary_ranged_hue: Option<String>,
    /// Caster's equipped secondary ranged weapon crystal hue name (slot 4).
    pub caster_secondary_ranged_hue: Option<String>,
}

/// What a step asks the caller to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// Start the effect at this index of [`Script::effects`].
    Effect(usize),
    /// Remove at once every effect started under this handle.
    Stop(String),
    /// Play the action at this index of [`Script::actions`].
    Action(usize),
    /// Start the camera shake at this index of [`Script::camera_shakes`].
    Shake(usize),
    /// Play the weapon command at this index of [`Script::weapon_events`].
    Weapon(usize),
    /// Play the voice cue at this index of [`Script::voice_cues`].
    Voice(usize),
}

/// What was current when a step started an effect. A launched projectile
/// remembers it, because the run may have moved on when the projectile lands.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectStart {
    /// The effect's index in [`Script::effects`].
    pub effect: usize,
    /// Which result was current, counted from 0 in the order of
    /// [`Run::add_result`]. A projectile past the last result repeats the
    /// last number.
    pub blow: usize,
    /// The result that was current.
    pub result: EffResult,
    /// The caster bone, as [`Run::caster_bone`] gave it.
    pub caster_bone: Option<String>,
    /// The target bone, as [`Run::target_bone`] gave it.
    pub target_bone: Option<String>,
}

/// Why a step runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// The steps without a trigger, at the start and at each replay. The
    /// answer [`EffResult::TERMINATE`] stops the pass, and no other does.
    Start,
    /// An animation note. Only a repeatable step runs more than once.
    Note,
    /// A projectile's event. Its steps have no once-only check, and they do
    /// not count as run for the other passes.
    Projectile,
    /// The guaranteed steps that no note has run, at the end.
    Guaranteed,
    /// The end steps.
    End,
}

impl Pass {
    /// Whether the run is over. Its last steps play no actions and replay
    /// nothing, since the animation they would follow is over (inferred).
    fn ending(self) -> bool {
        matches!(self, Pass::Guaranteed | Pass::End)
    }
}

/// How many times one event may replay the appearance. OpenHero's own bound
/// against a script that replays itself without waiting for a note.
const REPLAY_LIMIT: u8 = 16;

/// The number of runs made so far, which seeds each run's random rolls.
static RUNS_MADE: AtomicU64 = AtomicU64::new(0);

/// One live run of a script.
#[derive(Debug, Clone)]
pub struct Run {
    /// The steps that ran at least once, for any reason.
    executed: Vec<bool>,
    /// The steps a note or the guaranteed pass ran. The once-only check
    /// reads this list.
    once: Vec<bool>,
    /// The steps that ran since the last event came in.
    this_event: Vec<bool>,
    /// Set when the last step checked passed.
    last_passed: bool,
    /// The result code of the last step checked: 1 for pass, 7 for fail.
    last_code: u8,
    /// The combat results this appearance shows, in order.
    results: Vec<EffResult>,
    /// The index of the current result.
    current: usize,
    /// How many results the script has taken or skipped.
    taken: usize,
    /// Set while the last pass over the start steps found no result left.
    terminated: bool,
    /// How many replays this event may still make.
    replays_left: u8,
    /// The state of the run's own random rolls.
    rng: u64,
    /// The effects started since the last event came in.
    starts: Vec<EffectStart>,
    vars: HashMap<String, String>,
    /// Hit notes set by steps that ran, still to be fired.
    pending_notes: Vec<u32>,
    started: bool,
    ended: bool,
}

/// The steps a trigger list names for `key`.
fn steps_for<K: PartialEq>(list: &[(K, Vec<usize>)], key: &K) -> Vec<usize> {
    list.iter()
        .filter(|(k, _)| k == key)
        .flat_map(|(_, s)| s.iter().copied())
        .collect()
}

/// The steps a projectile list names for `name`. A name the list does not
/// hold gets the steps under the empty name, as in the client.
fn named(list: &[(String, Vec<usize>)], name: &str) -> Vec<usize> {
    let of = |name: &str| -> Vec<usize> {
        list.iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .flat_map(|(_, s)| s.iter().copied())
            .collect()
    };
    let steps = of(name);
    if steps.is_empty() { of("") } else { steps }
}

/// Whether `step` waits for a trigger. The step's own flag says so, and a
/// step that some trigger list names counts too.
pub fn is_triggered(script: &Script, step: usize) -> bool {
    let in_list = |l: &[(u32, Vec<usize>)]| l.iter().any(|(_, s)| s.contains(&step));
    let in_named = |l: &[(String, Vec<usize>)]| l.iter().any(|(_, s)| s.contains(&step));
    script.step_has_trigger.contains(&(step, true))
        || in_list(&script.triggers_oneshot)
        || in_list(&script.triggers_target_note)
        || in_named(&script.projectile_collide_by_name)
        || in_named(&script.projectile_near_by_name)
        || in_named(&script.projectile_timeout_by_name)
        || script.on_appearance_end_steps.contains(&step)
        || script.guaranteed_steps.contains(&step)
}

impl Run {
    /// A run of `script` that has not started.
    pub fn new(script: &Script) -> Run {
        Run {
            executed: vec![false; script.steps + 1],
            once: vec![false; script.steps + 1],
            this_event: vec![false; script.steps + 1],
            last_passed: false,
            last_code: 1,
            results: Vec::new(),
            current: 0,
            taken: 0,
            terminated: false,
            replays_left: 0,
            rng: RUNS_MADE.fetch_add(1, Ordering::Relaxed),
            starts: Vec::new(),
            vars: HashMap::new(),
            pending_notes: Vec::new(),
            started: false,
            ended: false,
        }
    }

    /// Adds the combat result of one hit this appearance shows, behind the
    /// results the run already holds.
    pub fn add_result(&mut self, result: EffResult) {
        self.results.push(result);
    }

    /// Adds the results of all blows of one use, in order.
    pub fn add_results(&mut self, results: impl IntoIterator<Item = EffResult>) {
        self.results.extend(results);
    }

    /// The number of the current result, counted from 0.
    pub fn blow(&self) -> usize {
        self.current.min(self.results.len().saturating_sub(1))
    }

    /// How many results `GetNextResult` can still take. A script without
    /// that command never takes one.
    pub fn results_left(&self) -> usize {
        self.queue_length().saturating_sub(self.taken)
    }

    /// Whether the last start or replay found no result left. The script
    /// then plays no further blow by itself.
    pub fn terminated(&self) -> bool {
        self.terminated
    }

    /// Takes the record of an effect that the last event started. Call it
    /// once for each [`Output::Effect`], before the run gets another event.
    pub fn take_start(&mut self, effect: usize) -> Option<EffectStart> {
        let at = self.starts.iter().position(|s| s.effect == effect)?;
        Some(self.starts.remove(at))
    }

    /// The caster bone of an effect or projectile command, found as
    /// [`Run::target_bone`] finds the target bone.
    ///
    /// Both guns call the tip of their barrel `fx_muzzle`, and the command's
    /// role says which gun it means. A body keeps the points of its off-hand
    /// weapon under names that end in `_offhand`. That name comes first in the
    /// list, and the plain one follows for a body with one weapon only.
    pub fn caster_bone(&self, cmd: &epp::PlayFx) -> Option<String> {
        let bone = self.bone(cmd.caster_bone_var.as_deref(), cmd.caster_bone.as_deref())?;
        let off_hand = matches!(
            cmd.fx_caster_role,
            Some(epp::ActorRole::CasterSecondaryRanged | epp::ActorRole::CasterSecondaryMelee)
        );
        let on_weapon = |b: &str| b.to_ascii_lowercase().starts_with("fx_");
        if !off_hand || !on_weapon(&bone) {
            return Some(bone);
        }
        let own = crate::fx::bone_list(&bone)
            .into_iter()
            .map(|b| format!("{b}_offhand"))
            .collect::<Vec<_>>()
            .join(",");
        Some(format!("{own},{bone}"))
    }

    /// The target bone of an effect or projectile command. A command that
    /// names a variable uses the variable's current value, and any other
    /// command uses its own bone name. The client drops a command whose
    /// variable is not set. OpenHero falls back to the command's own bone
    /// name, so the shot is still seen.
    pub fn target_bone(&self, cmd: &epp::PlayFx) -> Option<String> {
        self.bone(cmd.target_bone_var.as_deref(), cmd.target_bone.as_deref())
    }

    fn bone(&self, var: Option<&str>, own: Option<&str>) -> Option<String> {
        var.and_then(|v| self.var(v))
            .or(own)
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(str::to_string)
    }

    /// How many results the queue holds. A run whose results have not
    /// arrived yet counts as one ordinary hit (inferred).
    fn queue_length(&self) -> usize {
        self.results.len().max(1)
    }

    /// `GetNextResult`: the next result becomes the current one. When none
    /// is left, the answer is [`EffResult::TERMINATE`] and the current result
    /// stays.
    fn next_result(&mut self) -> EffResult {
        if self.taken >= self.queue_length() {
            return EffResult::TERMINATE;
        }
        self.current = self.taken;
        self.taken += 1;
        self.result()
    }

    /// `SkipNextResult`: the next result is passed over and the current one
    /// stays.
    fn skip_result(&mut self) {
        self.taken = (self.taken + 1).min(self.queue_length());
    }

    /// A fresh random number for a roll. Every run starts from its own
    /// number, so two uses roll differently.
    fn random(&mut self) -> u64 {
        // The SplitMix64 generator.
        self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Reads a script variable set by `SetVar` or `Roll` (case-insensitive).
    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Resolves the effect hue name for a `PlayFX` or `PlayProjectile` command.
    ///
    /// Checks static `PlayFx.params` (`fxHueOverride`, `dynFxHueOverride`,
    /// `fxHueColor`, `HueColor`, `WEAPONCOLOR`), expands script `SetVar` / `Roll`
    /// variable values, resolves `PlayFx.implicit_bindings` weapon crystal data
    /// (`PrimaryMeleeData`, `SecondaryMeleeData`, `PrimaryRangedData`,
    /// `SecondaryRangedData`), and falls back to `Context.fx_hue_override` or an
    /// explicit weapon-slot `fx_caster_role`.
    pub fn resolve_play_fx_hue(&self, cmd: &epp::PlayFx, ctx: &Context) -> Option<String> {
        let expand_var = |raw: &str| -> String {
            let trimmed = raw.trim();
            if let Some(var_key) = trimmed
                .strip_prefix('$')
                .or_else(|| trimmed.strip_prefix('@'))
                && let Some(v) = self.var(var_key)
            {
                return v.trim().to_string();
            }
            if let Some(v) = self.var(trimmed) {
                return v.trim().to_string();
            }
            trimmed.to_string()
        };

        for key in [
            "fxHueOverride",
            "dynFxHueOverride",
            "fxHueColor",
            "HueColor",
            "WEAPONCOLOR",
        ] {
            if let Some((_, raw)) = cmd.params.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
                let val = expand_var(raw);
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }

        let implicit_hue = |var: epp::ImplicitVar| -> Option<&str> {
            match var {
                epp::ImplicitVar::PrimaryMeleeData => ctx.caster_primary_melee_hue.as_deref(),
                epp::ImplicitVar::SecondaryMeleeData => ctx.caster_secondary_melee_hue.as_deref(),
                epp::ImplicitVar::PrimaryRangedData => ctx.caster_primary_ranged_hue.as_deref(),
                epp::ImplicitVar::SecondaryRangedData => ctx.caster_secondary_ranged_hue.as_deref(),
                _ => None,
            }
            .map(str::trim)
            .filter(|s| !s.is_empty())
        };

        for (name, var) in &cmd.implicit_bindings {
            let is_hue_key = name.eq_ignore_ascii_case("WEAPONCOLOR")
                || name.eq_ignore_ascii_case("fxHueOverride")
                || name.eq_ignore_ascii_case("dynFxHueOverride")
                || name.eq_ignore_ascii_case("fxHueColor")
                || name.eq_ignore_ascii_case("HueColor")
                || matches!(
                    var,
                    epp::ImplicitVar::PrimaryMeleeData
                        | epp::ImplicitVar::SecondaryMeleeData
                        | epp::ImplicitVar::PrimaryRangedData
                        | epp::ImplicitVar::SecondaryRangedData
                );
            if is_hue_key && let Some(h) = implicit_hue(*var) {
                return Some(h.to_string());
            }
        }

        if let Some(h) = ctx
            .fx_hue_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(h.to_string());
        }

        match cmd.fx_caster_role {
            Some(epp::ActorRole::CasterPrimaryMelee) => ctx.caster_primary_melee_hue.clone(),
            Some(epp::ActorRole::CasterSecondaryMelee) => ctx.caster_secondary_melee_hue.clone(),
            Some(epp::ActorRole::CasterPrimaryRanged) => ctx.caster_primary_ranged_hue.clone(),
            Some(epp::ActorRole::CasterSecondaryRanged) => ctx.caster_secondary_ranged_hue.clone(),
            _ => None,
        }
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    }

    /// Resolves `PlayFx.params` and weapon crystal `implicit_bindings` into concrete
    /// dynamic-data `(key, value)` pairs for `ResolvedFx::apply_params`.
    pub fn resolve_play_fx_params(
        &self,
        cmd: &epp::PlayFx,
        ctx: &Context,
    ) -> Vec<(String, String)> {
        let mut out = Vec::with_capacity(cmd.params.len() + cmd.implicit_bindings.len() + 1);
        for (k, v) in &cmd.params {
            let trimmed = v.trim();
            let resolved = if let Some(var_key) = trimmed
                .strip_prefix('$')
                .or_else(|| trimmed.strip_prefix('@'))
            {
                self.var(var_key)
                    .map(str::to_string)
                    .unwrap_or_else(|| v.clone())
            } else {
                v.clone()
            };
            out.push((k.clone(), resolved));
        }
        for (name, var) in &cmd.implicit_bindings {
            let color = match var {
                epp::ImplicitVar::PrimaryMeleeData => ctx.caster_primary_melee_hue.as_deref(),
                epp::ImplicitVar::SecondaryMeleeData => ctx.caster_secondary_melee_hue.as_deref(),
                epp::ImplicitVar::PrimaryRangedData => ctx.caster_primary_ranged_hue.as_deref(),
                epp::ImplicitVar::SecondaryRangedData => ctx.caster_secondary_ranged_hue.as_deref(),
                _ => None,
            };
            if let Some(c) = color.map(str::trim).filter(|s| !s.is_empty()) {
                out.push((name.clone(), c.to_ascii_uppercase()));
            }
        }
        if let Some(h) = self.resolve_play_fx_hue(cmd, ctx)
            && !out
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("fxHueOverride"))
        {
            out.push(("fxHueOverride".to_string(), h));
        }
        out
    }

    /// Looks up the `fxhuecolors.tbl` hue curve for a `PlayFX` / `PlayProjectile` command.
    pub fn play_fx_hue_curve<'a>(
        &self,
        cmd: &epp::PlayFx,
        ctx: &Context,
        table: &'a crate::fx_hue::FxHueTable,
    ) -> Option<&'a fmt_swtor::fxspec::Curve<[f32; 4]>> {
        let name = self.resolve_play_fx_hue(cmd, ctx)?;
        table.get(&name)
    }

    /// The current result. Before the script takes one, it is the first
    /// result. Until a result arrives, the script sees
    /// an ordinary hit (inferred: the client gets its results with the
    /// ability's activation, and OpenHero's fight sends them with each hit).
    pub fn result(&self) -> EffResult {
        self.results
            .get(self.current)
            .or(self.results.last())
            .copied()
            .unwrap_or(EffResult::OK)
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Whether `step` ran at least once in this run, for any reason.
    pub fn executed(&self, step: usize) -> bool {
        self.executed.get(step).copied().unwrap_or(false)
    }

    /// Clears what belongs to one event, before the next one is handled.
    fn begin_event(&mut self) {
        self.this_event.fill(false);
        self.starts.clear();
        self.replays_left = REPLAY_LIMIT;
    }

    /// Starts the run: every step without a trigger runs, in order.
    pub fn start(&mut self, script: &Script, ctx: &Context) -> Vec<Output> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        self.begin_event();
        let mut out = self.start_pass(script, ctx);
        self.fire_pending(script, ctx, &mut out);
        out
    }

    /// Runs the steps without a trigger, in order, until one of them finds
    /// no result left. A replay changes nothing else: variables, results and
    /// the steps already run stay as they are.
    fn start_pass(&mut self, script: &Script, ctx: &Context) -> Vec<Output> {
        let steps: Vec<usize> = (1..=script.steps)
            .filter(|&s| !is_triggered(script, s))
            .collect();
        self.terminated = false;
        self.run_steps(script, ctx, &steps, Pass::Start)
    }

    /// Whether `ReplayAppearance` may run the start steps again. The client
    /// always does. Some scripts never take a result, and they loop there
    /// until the server ends their appearance. OpenHero has no such end, so
    /// it plays them once.
    fn may_replay(&self, script: &Script) -> bool {
        let takes = |s: usize| script.result_ops.contains(&(s, epp::GET_NEXT_RESULT));
        self.replays_left > 0
            && ((1..=script.steps).any(|s| takes(s) && !is_triggered(script, s))
                || (self.results_left() > 0 && (1..=script.steps).any(takes)))
    }

    /// The caster's animation reached `note`.
    pub fn caster_note(&mut self, script: &Script, ctx: &Context, note: u32) -> Vec<Output> {
        let steps = steps_for(&script.triggers_oneshot, &note);
        self.run_event(script, ctx, steps, Pass::Note)
    }

    /// The target's animation reached `note`.
    pub fn target_note(&mut self, script: &Script, ctx: &Context, note: u32) -> Vec<Output> {
        let steps = steps_for(&script.triggers_target_note, &note);
        self.run_event(script, ctx, steps, Pass::Note)
    }

    fn run_event(
        &mut self,
        script: &Script,
        ctx: &Context,
        steps: Vec<usize>,
        pass: Pass,
    ) -> Vec<Output> {
        if !self.started || self.ended || steps.is_empty() {
            return Vec::new();
        }
        self.begin_event();
        let mut out = self.run_steps(script, ctx, &steps, pass);
        self.fire_pending(script, ctx, &mut out);
        out
    }

    /// Fires the hit notes that steps set, which may run more steps.
    fn fire_pending(&mut self, script: &Script, ctx: &Context, out: &mut Vec<Output>) {
        let mut guard = 0;
        while !self.pending_notes.is_empty() && guard < 16 {
            guard += 1;
            let notes = std::mem::take(&mut self.pending_notes);
            for note in notes {
                // Each note is an event of its own.
                self.this_event.fill(false);
                let steps = steps_for(&script.triggers_oneshot, &note);
                let more = self.run_steps(script, ctx, &steps, Pass::Note);
                out.extend(more);
            }
        }
        self.pending_notes.clear();
    }

    /// The projectile named `name` collided with its target.
    pub fn projectile_collide(
        &mut self,
        script: &Script,
        ctx: &Context,
        name: &str,
    ) -> Vec<Output> {
        let steps = named(&script.projectile_collide_by_name, name);
        self.run_event(script, ctx, steps, Pass::Projectile)
    }

    /// The projectile named `name` came near its target.
    pub fn projectile_near(&mut self, script: &Script, ctx: &Context, name: &str) -> Vec<Output> {
        let steps = named(&script.projectile_near_by_name, name);
        self.run_event(script, ctx, steps, Pass::Projectile)
    }

    /// The projectile named `name` timed out.
    pub fn projectile_timeout(
        &mut self,
        script: &Script,
        ctx: &Context,
        name: &str,
    ) -> Vec<Output> {
        let steps = named(&script.projectile_timeout_by_name, name);
        self.run_event(script, ctx, steps, Pass::Projectile)
    }

    /// Ends the run: the guaranteed steps that no note has run yet run, and
    /// then the end steps run.
    pub fn end(&mut self, script: &Script, ctx: &Context) -> Vec<Output> {
        if self.ended {
            return Vec::new();
        }
        self.begin_event();
        let mut out = self.run_steps(script, ctx, &script.guaranteed_steps, Pass::Guaranteed);
        self.pending_notes.clear();
        out.extend(self.run_steps(script, ctx, &script.on_appearance_end_steps, Pass::End));
        self.pending_notes.clear();
        self.ended = true;
        out
    }

    /// The run's ability ticked again while the run was alive, as a channel
    /// does. It runs no step by itself. It has two effects:
    ///
    /// - A note step that runs once per run may run once more (inferred). A
    ///   step that launches a projectile, a guaranteed step and an end step
    ///   stay as they are. A repeatable step needs no replay, so a tick never
    ///   adds a bolt.
    /// - A script without result commands moves on to the next result. A
    ///   script that takes its results itself keeps its place.
    pub fn replay(&mut self, script: &Script) {
        for s in 1..=script.steps {
            if !script.guaranteed_steps.contains(&s)
                && !script.on_appearance_end_steps.contains(&s)
                && !script
                    .effects
                    .iter()
                    .any(|e| e.step == s && e.is_projectile())
                && let Some(ran) = self.once.get_mut(s)
            {
                *ran = false;
            }
        }
        if script.result_ops.is_empty() && self.current + 1 < self.results.len() {
            self.current += 1;
        }
    }

    fn run_steps(
        &mut self,
        script: &Script,
        ctx: &Context,
        steps: &[usize],
        pass: Pass,
    ) -> Vec<Output> {
        let mut out = Vec::new();
        for &step in steps {
            if step == 0 || step >= self.executed.len() {
                continue;
            }
            let done = match pass {
                Pass::Note => self.once[step] && !script.is_repeatable(step),
                Pass::Guaranteed => self.once[step],
                Pass::Start | Pass::Projectile | Pass::End => false,
            };
            if done || !self.check(script, ctx, step) {
                continue;
            }
            let answer = self.execute(script, ctx, step, pass, &mut out);
            if pass == Pass::Start && answer == EffResult::TERMINATE {
                self.terminated = true;
                break;
            }
            self.executed[step] = true;
            self.this_event[step] = true;
            if matches!(pass, Pass::Note | Pass::Guaranteed) {
                self.once[step] = true;
            }
        }
        out
    }

    /// Checks a step's conditions and records the result, as the client's
    /// condition loop does.
    fn check(&mut self, script: &Script, ctx: &Context, step: usize) -> bool {
        let conds = script.conditions_of(step);
        let mut code = 1u8;
        let mut has_else = false;
        for c in conds {
            if c.kind == 29 {
                has_else = true;
            }
            if !self.condition(script, ctx, step, c) {
                code = 7;
                break;
            }
        }
        if code == 1 {
            self.last_passed = true;
        } else if !has_else {
            self.last_passed = false;
        }
        self.last_code = code;
        code == 1
    }

    fn condition(&self, script: &Script, ctx: &Context, step: usize, c: &StepCondition) -> bool {
        let actor_weapons = |c: &StepCondition| {
            // Actor 4 is the target; anything else is the caster.
            if c.int(4) == Some(4) {
                &ctx.target_weapons
            } else {
                &ctx.caster_weapons
            }
        };
        let weapon = |c: &StepCondition| -> bool {
            let slot = c.int(60).unwrap_or(5);
            let Some(&(_, kind)) = actor_weapons(c).iter().find(|(s, _)| *s == slot) else {
                // An empty slot fails.
                return false;
            };
            let list = c.int_list(62);
            // Type 1 in the list means any weapon.
            list.is_empty() || list.iter().any(|&t| t == 1 || t == kind)
        };
        let var = |c: &StepCondition| -> bool {
            let Some(name) = c.var_name.as_deref() else {
                return false;
            };
            let have = self
                .vars
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str());
            match have {
                Some(v) => {
                    c.values.is_empty() || c.values.iter().any(|x| x.eq_ignore_ascii_case(v))
                }
                None => false,
            }
        };
        let result = |c: &StepCondition| -> bool {
            let r = self.result();
            c.int_list(59).iter().any(|&v| r.matches(v))
        };
        match c.kind {
            // Alerted: OpenHero has no alert state apart from combat (inferred).
            2 => ctx.caster_in_combat,
            3 => !ctx.caster_in_combat,
            // Auto-attacking: OpenHero has no auto attack.
            4 => false,
            5 => true,
            // Body types: every OpenHero body counts as humanoid (2) (inferred).
            6 | 21 => c.int_list(63).contains(&2),
            7 | 22 => !c.int_list(63).contains(&2),
            8 => ctx.death_blow,
            9 => !ctx.death_blow,
            10 => {
                // Parameter 58 is a step number, and 0 is the step itself.
                // The check fails when that step already ran for the same
                // event. The client handles one event for every target in
                // turn, so a step that asks about itself runs for the first
                // target only. OpenHero has one run per target, and
                // `same_appearance_played` stands for the earlier targets
                // (inferred).
                let n = c.int(58).unwrap_or(0);
                if n < 0 || n as usize > script.steps {
                    true
                } else if n == 0 {
                    !ctx.same_appearance_played && !self.this_event[step]
                } else {
                    !self.this_event[n as usize]
                }
            }
            // More enemies: OpenHero does not count them here.
            11 => false,
            12 => true,
            13 => ctx.caster_in_combat,
            14 => !ctx.caster_in_combat,
            15 => ctx.caster_in_cover,
            16 => !ctx.caster_in_cover,
            17 => result(c),
            18 => !result(c),
            19 => ctx.caster_stealthed,
            20 => !ctx.caster_stealthed,
            23 => ctx.target_is_caster,
            24 => !ctx.target_is_caster,
            25 => weapon(c),
            26 => !weapon(c),
            27 => var(c),
            28 => !var(c),
            29 => !self.last_passed && self.last_code != 1,
            30 => c.float(80).or_else(|| c.float(90)).unwrap_or(100.0) >= ctx.random * 100.0,
            // Alignment and class: OpenHero does not track them here.
            31 | 35 => false,
            32 => true,
            33 => ctx.target_exists,
            34 => !ctx.target_exists,
            // The target is never the local player's ship outside space combat.
            36 => true,
            37 => false,
            // Body sizes: unknown in OpenHero, so the "if" fails and the
            // "if not" passes (inferred).
            38 | 40 => false,
            39 | 41 => true,
            42 => ctx.caster_mounted,
            43 => !ctx.caster_mounted,
            _ => true,
        }
    }

    /// Runs a step's commands. The answer is the last one that was not OK,
    /// or OK. A command that does not answer OK does not stop the commands
    /// after it.
    fn execute(
        &mut self,
        script: &Script,
        ctx: &Context,
        step: usize,
        pass: Pass,
        out: &mut Vec<Output>,
    ) -> EffResult {
        for v in script.set_vars.iter().filter(|v| v.step == step) {
            self.vars.insert(v.var_name.clone(), v.value.clone());
        }
        for r in script.rolls.iter().filter(|r| r.step == step) {
            // A weighted pick, rolled again each time the step runs.
            let total: i64 = r.choices.iter().map(|(_, w)| (*w).max(1)).sum();
            let mut pick = (self.random() % total.max(1) as u64) as i64;
            for (v, w) in &r.choices {
                pick -= (*w).max(1);
                if pick < 0 {
                    self.vars.insert(r.var_name.clone(), v.clone());
                    break;
                }
            }
        }
        for (i, a) in script.actions.iter().enumerate() {
            if a.step == step && !pass.ending() {
                out.push(Output::Action(i));
            }
        }
        for (i, f) in script.effects.iter().enumerate() {
            if f.step == step {
                self.starts.push(EffectStart {
                    effect: i,
                    blow: self.blow(),
                    result: self.result(),
                    caster_bone: self.caster_bone(f),
                    target_bone: self.target_bone(f),
                });
                out.push(Output::Effect(i));
            }
        }
        for s in script.stop_effects.iter().filter(|s| s.step == step) {
            out.push(Output::Stop(s.handle.clone()));
        }
        for (i, s) in script.camera_shakes.iter().enumerate() {
            if s.step == step {
                out.push(Output::Shake(i));
            }
        }
        for (i, w) in script.weapon_events.iter().enumerate() {
            if w.step == step {
                out.push(Output::Weapon(i));
            }
        }
        for (i, v) in script.voice_cues.iter().enumerate() {
            if v.step == step {
                out.push(Output::Voice(i));
            }
        }
        let mut answer = EffResult::OK;
        for &(_, op) in script.result_ops.iter().filter(|(s, _)| *s == step) {
            match op {
                epp::GET_NEXT_RESULT => {
                    if self.next_result() == EffResult::TERMINATE {
                        answer = EffResult::TERMINATE;
                    }
                }
                epp::SKIP_NEXT_RESULT => self.skip_result(),
                epp::REPLAY_APPEARANCE if !pass.ending() && self.may_replay(script) => {
                    self.replays_left -= 1;
                    let more = self.start_pass(script, ctx);
                    out.extend(more);
                }
                _ => {}
            }
        }
        // A step that sets a hit note fires that note at once. The caller
        // feeds it back through `caster_note`; record it here.
        for h in script.hit_notes.iter().filter(|h| h.step == step) {
            self.pending_notes.push(h.note);
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::epp::{HitNote, PlayAction, PlayFx, RollCmd, StepCondition, Who};

    fn fx(step: usize) -> PlayFx {
        PlayFx {
            fx: format!("fx{step}"),
            params: Vec::new(),
            implicit_bindings: Vec::new(),
            handle: None,
            is_looping: false,
            fx_priority: 2,
            fx_channel: 1,
            step,
            trigger: None,
            fx_caster: None,
            fx_target: None,
            fx_caster_role: None,
            fx_target_role: None,
            caster_bone: None,
            target_bone: None,
            caster_bone_var: None,
            target_bone_var: None,
            on_projectile_hit: false,
            on_appearance_end: false,
            projectile_speed: None,
            projectile_arc: None,
            projectile_near_distance: None,
            projectile_trajectory: Default::default(),
            projectile_name: None,
            projectile_constant_time: None,
            projectile_start_offset: 0.0,
            projectile_server_time: false,
        }
    }

    fn cond(kind: i64) -> StepCondition {
        StepCondition {
            kind,
            var_name: None,
            values: Vec::new(),
            int_values: Vec::new(),
            float_values: Vec::new(),
            ints: Vec::new(),
            int_lists: Vec::new(),
            bools: Vec::new(),
        }
    }

    fn result_cond(kind: i64, results: &[i64]) -> StepCondition {
        let mut c = cond(kind);
        c.int_lists.push((59, results.to_vec()));
        c
    }

    fn effects(out: &[Output]) -> Vec<usize> {
        out.iter()
            .filter_map(|o| match o {
                Output::Effect(i) => Some(*i),
                _ => None,
            })
            .collect()
    }

    fn bolt(step: usize, name: &str) -> PlayFx {
        PlayFx {
            projectile_speed: Some(4.0),
            projectile_name: Some(name.into()),
            ..fx(step)
        }
    }

    fn action(step: usize, name: &str) -> PlayAction {
        PlayAction {
            action: name.into(),
            overlay: false,
            who: Who::Caster,
            step,
            trigger: None,
            float_87: None,
            clip_end: None,
            clip_speed: None,
        }
    }

    fn bone_roll(step: usize) -> RollCmd {
        RollCmd {
            var_name: "varTargetBone".into(),
            choices: vec![
                ("vfx_hip_left".into(), 1),
                ("vfx_hip_right".into(), 1),
                ("vfx_head".into(), 2),
                ("vfx_chest".into(), 6),
            ],
            step,
            trigger: None,
        }
    }

    /// A burst in the shape of Hammer Shot and Flurry of Bolts. Each fire
    /// event 7 rolls a bone and takes a result in step 2. Step 3 then fires
    /// the miss bolt, step 4 the parry bolt or step 5 the attack bolt. Step 6
    /// waits on the same event but is not repeatable. Step 7 is the attack
    /// bolt's impact.
    fn burst() -> Script {
        let aimed = PlayFx {
            target_bone_var: Some("varTargetBone".into()),
            ..bolt(5, "attackBolt")
        };
        Script {
            steps: 7,
            effects: vec![
                bolt(3, "missBolt"),
                PlayFx {
                    target_bone: Some("fx_clash".into()),
                    ..bolt(4, "parryBolt")
                },
                aimed,
                fx(6),
                fx(7),
            ],
            actions: vec![action(1, "Shoot")],
            rolls: vec![bone_roll(2)],
            result_ops: vec![(2, epp::GET_NEXT_RESULT)],
            step_conditions: vec![
                (3, vec![result_cond(17, &[30, 62, 33, 61])]),
                (4, vec![result_cond(17, &[53])]),
                (5, vec![result_cond(18, &[30, 62, 33, 61, 53])]),
                (7, vec![result_cond(17, &[1, 32]), cond(10)]),
            ],
            triggers_oneshot: vec![(7, vec![2, 3, 4, 5, 6])],
            repeatable_steps: vec![2, 3, 4, 5],
            projectile_collide_by_name: vec![("attackBolt".into(), vec![7])],
            ..Default::default()
        }
    }

    /// The enemies' ranged basic attack, `epp.flurry.npc.ranged`, with the
    /// steps that decide how often it shoots, as the game data writes them.
    /// Steps 1 to 7 have no trigger. Step 1 takes a result, and step 6 or 7
    /// starts the shoot animation. Steps 9 to 14 fire. Step 22 replays the
    /// appearance when that animation blends out.
    fn npc_flurry() -> Script {
        let droid = |kind: i64| {
            let mut c = cond(kind);
            c.int_lists.push((63, vec![11]));
            c
        };
        let off_hand = || {
            let mut c = cond(25);
            c.ints = vec![(4, 3), (60, 4)];
            c.int_lists = vec![(62, vec![2])];
            c
        };
        let aimed = |step: usize| PlayFx {
            target_bone_var: Some("varTargetBone".into()),
            ..bolt(step, "attackBolt")
        };
        let parried = |step: usize| PlayFx {
            target_bone: Some("fx_clash".into()),
            ..bolt(step, "parryBolt")
        };
        Script {
            steps: 22,
            actions: vec![action(6, "RangeShoot"), action(7, "Attack4")],
            effects: vec![
                aimed(9),
                aimed(10),
                aimed(11),
                parried(12),
                parried(13),
                parried(14),
                bolt(16, "reflectBolt"),
                fx(17),
                fx(19),
                fx(21),
            ],
            rolls: vec![bone_roll(1)],
            replays_appearance: true,
            result_ops: vec![(1, epp::GET_NEXT_RESULT), (22, epp::REPLAY_APPEARANCE)],
            result_queue_ops: 1,
            step_conditions: vec![
                (6, vec![droid(7)]),
                (7, vec![droid(6)]),
                (9, vec![result_cond(18, &[53]), droid(7)]),
                (10, vec![result_cond(18, &[53]), droid(6)]),
                (11, vec![result_cond(18, &[53]), off_hand()]),
                (12, vec![result_cond(17, &[53]), droid(7)]),
                (13, vec![result_cond(17, &[53]), droid(6)]),
                (14, vec![result_cond(17, &[53]), off_hand()]),
                (17, vec![result_cond(17, &[1, 63]), cond(9)]),
                (19, vec![result_cond(17, &[32]), cond(9)]),
                (21, vec![result_cond(17, &[30, 61, 62])]),
            ],
            step_has_trigger: (1..=22).map(|s| (s, s >= 8)).collect(),
            triggers_oneshot: vec![
                (0, vec![8]),
                (2, vec![22]),
                (7, vec![9, 10, 12, 13]),
                (50, vec![11, 14]),
            ],
            repeatable_steps: vec![9, 10, 11, 12, 13, 14, 22],
            guaranteed_steps: vec![8, 22],
            projectile_collide_by_name: vec![
                ("attackBolt".into(), vec![17, 18, 19, 20, 21]),
                ("parryBolt".into(), vec![16]),
            ],
            projectile_near_by_name: vec![("parryBolt".into(), vec![15])],
            ..Default::default()
        }
    }

    fn acts(out: &[Output]) -> bool {
        out.iter().any(|o| matches!(o, Output::Action(_)))
    }

    /// Force Lightning's channel script, as the game data writes it: step 1
    /// sets hit note 12, step 2 waits on note 12, step 3 on note 1 and step 4
    /// on note 48; steps 2 and 3 are guaranteed.
    fn lightning() -> Script {
        Script {
            steps: 4,
            effects: vec![fx(1), fx(2), fx(4)],
            hit_notes: vec![HitNote {
                note: 12,
                step: 1,
                trigger: None,
            }],
            triggers_oneshot: vec![(1, vec![3]), (12, vec![2]), (48, vec![4])],
            guaranteed_steps: vec![2, 3],
            ..Default::default()
        }
    }

    #[test]
    fn a_hit_note_runs_its_step_at_once() {
        let s = lightning();
        let mut run = Run::new(&s);
        let out = run.start(&s, &Context::default());
        // Step 1 and, through its hit note, step 2.
        assert_eq!(effects(&out), vec![0, 1]);
        assert!(run.executed(2));
        assert!(!run.executed(3));
        // Note 48 never comes in this clip; note 1 does.
        assert!(effects(&run.caster_note(&s, &Context::default(), 1)).is_empty());
        assert!(run.executed(3));
        // A step runs once.
        assert!(run.caster_note(&s, &Context::default(), 1).is_empty());
        // The end runs nothing more: the guaranteed steps already ran, and
        // step 4 is not guaranteed.
        assert!(effects(&run.end(&s, &Context::default())).is_empty());
        assert!(!run.executed(4));
    }

    #[test]
    fn guaranteed_steps_run_at_the_end_without_their_actions() {
        let mut s = lightning();
        s.hit_notes.clear();
        s.actions.push(fmt_swtor::gom::epp::PlayAction {
            action: "loop".into(),
            overlay: false,
            who: fmt_swtor::gom::epp::Who::Caster,
            step: 3,
            trigger: None,
            float_87: None,
            clip_end: None,
            clip_speed: None,
        });
        let mut run = Run::new(&s);
        run.start(&s, &Context::default());
        let out = run.end(&s, &Context::default());
        assert_eq!(effects(&out), vec![1]);
        assert!(!out.iter().any(|o| matches!(o, Output::Action(_))));
        assert!(run.ended());
    }

    #[test]
    fn else_steps_make_an_if_chain() {
        // Step 1 plays on a critical hit, step 2 on a hit, step 3 otherwise.
        let s = Script {
            steps: 3,
            effects: vec![fx(1), fx(2), fx(3)],
            step_conditions: vec![
                (1, vec![result_cond(17, &[32])]),
                (2, vec![cond(29), result_cond(17, &[1])]),
                (3, vec![cond(29)]),
            ],
            ..Default::default()
        };
        let pick = |r: EffResult| {
            let mut run = Run::new(&s);
            run.add_result(r);
            effects(&run.start(&s, &Context::default()))
        };
        assert_eq!(pick(EffResult::CRIT), vec![0]);
        assert_eq!(pick(EffResult::OK), vec![1]);
        assert_eq!(pick(EffResult::PARRY), vec![2]);
        // A glancing critical hit counts as a critical hit.
        assert_eq!(pick(EffResult::GLANCED_CRIT), vec![0]);
    }

    #[test]
    fn a_weapon_check_reads_the_slot() {
        // Ravage plays its dual-wield effect when the off hand holds any
        // drawn weapon, and its other effect otherwise.
        let mut dual = cond(25);
        dual.ints = vec![(4, 3), (60, 3)];
        dual.int_lists = vec![(62, vec![1])];
        dual.bools = vec![(61, true)];
        let s = Script {
            steps: 2,
            effects: vec![fx(1), fx(2)],
            step_conditions: vec![(1, vec![dual]), (2, vec![cond(29)])],
            ..Default::default()
        };
        let mut ctx = Context {
            caster_weapons: vec![(5, 3)],
            ..Default::default()
        };
        assert_eq!(effects(&Run::new(&s).start(&s, &ctx)), vec![1]);
        ctx.caster_weapons.push((3, 3));
        assert_eq!(effects(&Run::new(&s).start(&s, &ctx)), vec![0]);
    }

    #[test]
    fn projectile_steps_wait_for_their_projectile() {
        let s = Script {
            steps: 2,
            effects: vec![fx(1), fx(2)],
            projectile_collide_by_name: vec![("bolt".into(), vec![2])],
            ..Default::default()
        };
        let mut run = Run::new(&s);
        assert_eq!(effects(&run.start(&s, &Context::default())), vec![0]);
        assert!(
            run.projectile_collide(&s, &Context::default(), "other")
                .is_empty()
        );
        assert_eq!(
            effects(&run.projectile_collide(&s, &Context::default(), "BOLT")),
            vec![1]
        );
    }

    #[test]
    fn a_replay_runs_the_triggered_steps_again_on_the_next_result() {
        let s = Script {
            steps: 2,
            effects: vec![fx(1), fx(2)],
            triggers_oneshot: vec![(7, vec![2])],
            step_conditions: vec![(2, vec![result_cond(17, &[1, 32])])],
            ..Default::default()
        };
        let mut run = Run::new(&s);
        run.add_result(EffResult::OK);
        run.start(&s, &Context::default());
        assert_eq!(
            effects(&run.caster_note(&s, &Context::default(), 7)),
            vec![1]
        );
        run.add_result(EffResult::MISS);
        run.replay(&s);
        // The miss fails the step's result check.
        assert!(run.caster_note(&s, &Context::default(), 7).is_empty());
        // The untriggered step does not run again.
        assert!(run.executed(1));
    }

    #[test]
    fn seven_fire_events_launch_seven_bolts_in_one_run() {
        let s = burst();
        assert!(s.launches_projectile());
        let ctx = Context::default();
        let mut run = Run::new(&s);
        run.add_results([EffResult::OK; 7]);
        assert!(acts(&run.start(&s, &ctx)));
        for shot in 0..7 {
            let out = effects(&run.caster_note(&s, &ctx, 7));
            // Step 6 is not repeatable, so its effect plays once.
            let expected = if shot == 0 { vec![2, 3] } else { vec![2] };
            assert_eq!(out, expected);
            assert_eq!(run.take_start(2).map(|l| l.blow), Some(shot));
        }
        assert_eq!(run.results_left(), 0);
    }

    #[test]
    fn each_shot_takes_the_next_result_and_extra_shots_repeat_the_last() {
        let s = burst();
        let ctx = Context::default();
        let mut run = Run::new(&s);
        run.add_results([EffResult::OK, EffResult::MISS, EffResult::DEFLECT]);
        // Before the first shot, the first result is the current one.
        assert_eq!((run.result(), run.results_left()), (EffResult::OK, 3));
        run.start(&s, &ctx);
        let mut fired = Vec::new();
        for _ in 0..5 {
            run.caster_note(&s, &ctx, 7);
            let shot = [0, 1, 2].into_iter().find_map(|i| run.take_start(i));
            fired.push(shot.map(|l| (l.effect, l.blow, l.result)));
        }
        assert_eq!(
            fired,
            vec![
                Some((2, 0, EffResult::OK)),
                Some((0, 1, EffResult::MISS)),
                Some((1, 2, EffResult::DEFLECT)),
                Some((1, 2, EffResult::DEFLECT)),
                Some((1, 2, EffResult::DEFLECT)),
            ]
        );
    }

    #[test]
    fn a_skipped_result_leaves_the_current_one() {
        let mut s = burst();
        s.result_ops = vec![(1, epp::SKIP_NEXT_RESULT), (2, epp::GET_NEXT_RESULT)];
        let ctx = Context::default();
        let mut run = Run::new(&s);
        run.add_results([EffResult::OK, EffResult::MISS]);
        run.start(&s, &ctx);
        assert_eq!((run.result(), run.results_left()), (EffResult::OK, 1));
        assert_eq!(effects(&run.caster_note(&s, &ctx, 7)), vec![0, 3]);
        assert_eq!((run.result(), run.blow()), (EffResult::MISS, 1));
    }

    #[test]
    fn every_bolt_runs_its_collide_steps() {
        // The collide step is not in the repeatable list.
        let s = burst();
        let ctx = Context::default();
        let mut run = Run::new(&s);
        run.add_results([EffResult::OK; 3]);
        run.start(&s, &ctx);
        for _ in 0..3 {
            run.caster_note(&s, &ctx, 7);
        }
        for _ in 0..3 {
            let out = run.projectile_collide(&s, &ctx, "attackBolt");
            assert_eq!(effects(&out), vec![4]);
        }
    }

    #[test]
    fn a_projectile_event_does_not_count_for_the_guaranteed_steps() {
        let mut s = burst();
        s.guaranteed_steps = vec![6, 7];
        let ctx = Context::default();
        let mut run = Run::new(&s);
        run.add_result(EffResult::OK);
        run.start(&s, &ctx);
        run.caster_note(&s, &ctx, 7);
        run.projectile_collide(&s, &ctx, "attackBolt");
        // The note ran step 6. Only the collision ran step 7.
        assert_eq!(effects(&run.end(&s, &ctx)), vec![4]);
    }

    #[test]
    fn an_unnamed_projectile_entry_serves_the_names_without_an_entry() {
        let mut s = burst();
        s.projectile_collide_by_name = vec![("parryBolt".into(), vec![6]), ("".into(), vec![7])];
        let ctx = Context::default();
        let mut run = Run::new(&s);
        run.start(&s, &ctx);
        let mut hit = |name: &str| effects(&run.projectile_collide(&s, &ctx, name));
        assert_eq!(hit(""), vec![4]);
        assert_eq!(hit("attackBolt"), vec![4]);
        assert_eq!(hit("parryBolt"), vec![3]);
    }

    #[test]
    fn a_channel_tick_adds_no_bolts() {
        let mut s = burst();
        // A second bolt that is not repeatable fires once, ticks or not.
        s.effects.push(bolt(6, "opener"));
        let ctx = Context::default();
        let mut run = Run::new(&s);
        run.add_result(EffResult::OK);
        run.start(&s, &ctx);
        assert_eq!(effects(&run.caster_note(&s, &ctx, 7)), vec![2, 3, 5]);
        for _ in 0..3 {
            run.add_result(EffResult::OK);
            run.replay(&s);
        }
        // The ticks left the results for the shots to take.
        assert_eq!(run.results_left(), 3);
        assert_eq!(effects(&run.caster_note(&s, &ctx, 7)), vec![2]);
    }

    #[test]
    fn the_enemy_flurry_shoots_once_for_each_blow_and_stops() {
        let s = npc_flurry();
        let ctx = Context {
            caster_weapons: vec![(2, 6)],
            ..Default::default()
        };
        for blows in 1..=3 {
            let mut run = Run::new(&s);
            run.add_results(vec![EffResult::OK; blows]);
            let mut out = run.start(&s, &ctx);
            let mut shots = Vec::new();
            // The bound only keeps a broken script from looping here.
            while acts(&out) && shots.len() < 10 {
                run.caster_note(&s, &ctx, 0);
                assert_eq!(effects(&run.caster_note(&s, &ctx, 7)), vec![0]);
                let shot = run.take_start(0).unwrap();
                assert!(shot.target_bone.is_some());
                shots.push(shot.blow);
                // The rifle has no off hand, so event 50 fires nothing.
                assert!(run.caster_note(&s, &ctx, 50).is_empty());
                assert_eq!(
                    effects(&run.projectile_collide(&s, &ctx, "attackBolt")),
                    vec![7]
                );
                assert!(!run.terminated());
                out = run.caster_note(&s, &ctx, 2);
            }
            assert_eq!(shots, (0..blows).collect::<Vec<_>>());
            assert!(run.terminated());
            assert!(run.caster_note(&s, &ctx, 2).is_empty());
            assert!(run.end(&s, &ctx).is_empty());
        }
    }

    #[test]
    fn the_enemy_flurry_fires_the_bolt_of_each_result() {
        let s = npc_flurry();
        let ctx = Context::default();
        let mut run = Run::new(&s);
        run.add_results([EffResult::DEFLECT, EffResult::OK]);
        run.start(&s, &ctx);
        assert_eq!(effects(&run.caster_note(&s, &ctx, 7)), vec![3]);
        let parried = run.take_start(3).unwrap();
        assert_eq!(parried.target_bone.as_deref(), Some("fx_clash"));
        run.caster_note(&s, &ctx, 2);
        assert_eq!(effects(&run.caster_note(&s, &ctx, 7)), vec![0]);
    }

    #[test]
    fn a_replay_that_never_takes_a_result_does_not_loop() {
        let s = Script {
            steps: 2,
            actions: vec![action(1, "Idle")],
            result_ops: vec![(2, epp::REPLAY_APPEARANCE)],
            triggers_oneshot: vec![(2, vec![2])],
            repeatable_steps: vec![2],
            ..Default::default()
        };
        let ctx = Context::default();
        let mut run = Run::new(&s);
        assert!(acts(&run.start(&s, &ctx)));
        assert!(run.caster_note(&s, &ctx, 2).is_empty());
    }

    #[test]
    fn a_rolled_bone_changes_between_shots_and_between_uses() {
        let s = burst();
        let ctx = Context::default();
        let bone_of_shot = |run: &mut Run| {
            run.caster_note(&s, &ctx, 7);
            run.take_start(2).and_then(|l| l.target_bone).unwrap()
        };
        let mut run = Run::new(&s);
        run.start(&s, &ctx);
        let burst: Vec<String> = (0..500).map(|_| bone_of_shot(&mut run)).collect();
        let first_shots: Vec<String> = (0..500)
            .map(|_| {
                let mut run = Run::new(&s);
                run.start(&s, &ctx);
                bone_of_shot(&mut run)
            })
            .collect();
        for bones in [burst, first_shots] {
            let count = |b: &str| bones.iter().filter(|x| *x == b).count();
            for (bone, _) in &s.rolls[0].choices {
                assert!(count(bone) > 0, "{bone} is never hit");
            }
            // The chest has six of the ten chances and the left hip has one.
            assert!(count("vfx_chest") > 2 * count("vfx_hip_left"));
        }
    }

    #[test]
    fn the_off_hand_gun_fires_from_its_own_muzzle() {
        let mut cmd = bolt(5, "attackBolt");
        cmd.caster_bone = Some("fx_muzzle".into());
        let run = Run::new(&burst());
        cmd.fx_caster_role = Some(epp::ActorRole::CasterPrimaryRanged);
        assert_eq!(run.caster_bone(&cmd).as_deref(), Some("fx_muzzle"));
        cmd.fx_caster_role = Some(epp::ActorRole::CasterSecondaryRanged);
        let both = Some("fx_muzzle_offhand,fx_muzzle");
        assert_eq!(run.caster_bone(&cmd).as_deref(), both);
        cmd.caster_bone = Some("leftweapon".into());
        assert_eq!(run.caster_bone(&cmd).as_deref(), Some("leftweapon"));
    }

    /// Flurry of Bolts fires its left gun at the note of the left hand (50).
    /// Both the bolt and the muzzle flash play on that gun. Only the bolt names
    /// a bone.
    #[test]
    fn flurry_of_bolts_fires_both_guns() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let fields = catalog
            .fields_by_name(&install, "epp.flurry.ranged.fob_2018")
            .expect("the script");
        let script = epp::read(&fields.fields);
        let guns = |note: u32| {
            let mut run = Run::new(&script);
            run.add_result(EffResult(1));
            run.start(&script, &Context::default());
            run.caster_note(&script, &Context::default(), note)
                .into_iter()
                .filter_map(|o| match o {
                    Output::Effect(i) if script.effects[i].fx.contains("blasterfire") => {
                        let cmd = &script.effects[i];
                        Some((cmd.fx_caster_role, run.caster_bone(cmd)))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let (right, left) = (
            Some(epp::ActorRole::CasterPrimaryRanged),
            Some(epp::ActorRole::CasterSecondaryRanged),
        );
        let muzzle = |names: &str| Some(names.to_string());
        assert_eq!(guns(49), [(right, muzzle("fx_muzzle")), (right, None)]);
        assert_eq!(
            guns(50),
            [(left, muzzle("fx_muzzle_offhand,fx_muzzle")), (left, None)]
        );
    }

    #[test]
    fn a_bone_variable_wins_over_the_commands_own_bone() {
        let mut s = burst();
        s.set_vars.push(epp::SetVarCmd {
            var_name: "varTargetBone".into(),
            value: "Head".into(),
            step: 1,
        });
        let mut cmd = bolt(5, "attackBolt");
        cmd.target_bone = Some("vfx_aim01".into());
        cmd.caster_bone = Some(" ".into());
        let mut run = Run::new(&s);
        assert_eq!(run.target_bone(&cmd).as_deref(), Some("vfx_aim01"));
        assert_eq!(run.caster_bone(&cmd), None);
        cmd.target_bone_var = Some("vartargetbone".into());
        // The variable is not set yet.
        assert_eq!(run.target_bone(&cmd).as_deref(), Some("vfx_aim01"));
        run.start(&s, &Context::default());
        assert_eq!(run.target_bone(&cmd).as_deref(), Some("Head"));
    }

    #[test]
    fn resolves_play_fx_and_projectile_hue_sources() {
        let mut fx_override = fx(1);
        fx_override
            .params
            .push(("fxHueOverride".into(), "$picked_hue".into()));

        let mut fx_ranged = fx(2);
        fx_ranged.projectile_speed = Some(4.0);
        fx_ranged
            .implicit_bindings
            .push(("WEAPONCOLOR".into(), epp::ImplicitVar::PrimaryRangedData));

        let mut fx_ctx_fallback = fx(3);
        fx_ctx_fallback.fx_caster_role = Some(epp::ActorRole::CasterSecondaryMelee);

        let s = Script {
            steps: 3,
            set_vars: vec![epp::SetVarCmd {
                var_name: "picked_hue".into(),
                value: "AMETHYST".into(),
                step: 1,
            }],
            effects: vec![
                fx_override.clone(),
                fx_ranged.clone(),
                fx_ctx_fallback.clone(),
            ],
            ..Default::default()
        };
        let mut run = Run::new(&s);
        let ctx = Context {
            caster_primary_ranged_hue: Some("red".into()),
            caster_secondary_melee_hue: Some("green".into()),
            fx_hue_override: Some("blue".into()),
            ..Default::default()
        };
        run.start(&s, &ctx);

        assert_eq!(
            run.resolve_play_fx_hue(&fx_override, &ctx).as_deref(),
            Some("AMETHYST")
        );
        assert_eq!(
            run.resolve_play_fx_hue(&fx_ranged, &ctx).as_deref(),
            Some("red")
        );
        let ranged_params = run.resolve_play_fx_params(&fx_ranged, &ctx);
        assert!(
            ranged_params
                .iter()
                .any(|(k, v)| k == "WEAPONCOLOR" && v == "RED")
        );

        // Context.fx_hue_override takes precedence over generic slot fallback.
        assert_eq!(
            run.resolve_play_fx_hue(&fx_ctx_fallback, &ctx).as_deref(),
            Some("blue")
        );
        let mut ctx_no_override = ctx.clone();
        ctx_no_override.fx_hue_override = None;
        assert_eq!(
            run.resolve_play_fx_hue(&fx_ctx_fallback, &ctx_no_override)
                .as_deref(),
            Some("green")
        );
    }
}
