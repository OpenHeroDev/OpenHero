//! The appearance script runner: one live run of an `epp.` script.
//!
//! A script is a list of steps. Each step has conditions and commands. A
//! step runs once, when what it waits on happens:
//!
//! - A step that no trigger list names runs when the script starts, in step
//!   order.
//! - A step in the caster note list runs when the caster's animation reaches
//!   that note. A step in the target note list runs on the target's note.
//!   The note numbers are the animation files' event numbers; 0 is the start
//!   of a clip, 1 its end and 2 its blend-out.
//! - A step in a projectile list runs when the named projectile collides,
//!   comes near, or times out.
//! - When the script ends, every guaranteed step that has not run yet runs,
//!   and then the end steps run.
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

/// The weapon types (`cbtType`) by slot (`cbtSlot`) for one of OpenHero's
/// weapon names. Slot 5 is the primary melee slot, 3 the secondary melee
/// slot, 2 the primary ranged slot and 4 the secondary ranged slot. Type 3
/// is a lightsaber, 7 a double-bladed lightsaber, 2 a blaster pistol, 6 a
/// rifle and 8 an assault cannon.
pub fn weapon_slots(weapon: &str) -> Vec<(i64, i64)> {
    let w = weapon.to_ascii_lowercase();
    if w.contains("staff") || w.contains("double") || w.contains("2saber") {
        vec![(5, 7)]
    } else if w.contains("saber") && w.contains("dual") {
        vec![(5, 3), (3, 3)]
    } else if w.contains("saber") {
        vec![(5, 3)]
    } else if w.contains("pistol") && w.contains("dual") {
        vec![(2, 2), (4, 2)]
    } else if w.contains("pistol") {
        vec![(2, 2)]
    } else if w.contains("cannon") {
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

/// Why a step runs. Steps that run from the guaranteed pass do not play
/// actions, since the animation they would follow is over (inferred).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    Normal,
    Guaranteed,
}

/// One live run of a script.
#[derive(Debug, Clone)]
pub struct Run {
    executed: Vec<bool>,
    /// Set when the last step checked passed.
    last_passed: bool,
    /// The result code of the last step checked: 1 for pass, 7 for fail.
    last_code: u8,
    /// The combat results this appearance shows, in order.
    results: Vec<EffResult>,
    /// The result the script is on.
    cursor: usize,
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

fn named<'a>(list: &'a [(String, Vec<usize>)], name: &str) -> Vec<usize> {
    list.iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(name))
        .flat_map(|(_, s)| s.iter().copied())
        .collect()
}

/// Whether some trigger list names `step`.
pub fn is_triggered(script: &Script, step: usize) -> bool {
    let in_list = |l: &[(u32, Vec<usize>)]| l.iter().any(|(_, s)| s.contains(&step));
    let in_named = |l: &[(String, Vec<usize>)]| l.iter().any(|(_, s)| s.contains(&step));
    in_list(&script.triggers_oneshot)
        || in_list(&script.triggers_repeatable)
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
            last_passed: false,
            last_code: 1,
            results: Vec::new(),
            cursor: 0,
            vars: HashMap::new(),
            pending_notes: Vec::new(),
            started: false,
            ended: false,
        }
    }

    /// Adds the combat result of one hit this appearance shows.
    pub fn add_result(&mut self, result: EffResult) {
        self.results.push(result);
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
            {
                if let Some(v) = self.var(var_key) {
                    return v.trim().to_string();
                }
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
            if is_hue_key {
                if let Some(h) = implicit_hue(*var) {
                    return Some(h.to_string());
                }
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
        if let Some(h) = self.resolve_play_fx_hue(cmd, ctx) {
            if !out
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("fxHueOverride"))
            {
                out.push(("fxHueOverride".to_string(), h));
            }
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

    /// The result the script is on. Until a result arrives, the script sees
    /// an ordinary hit (inferred: the client gets its results with the
    /// ability's activation, and OpenHero's fight sends them with each hit).
    pub fn result(&self) -> EffResult {
        self.results
            .get(self.cursor)
            .or(self.results.last())
            .copied()
            .unwrap_or(EffResult::OK)
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn executed(&self, step: usize) -> bool {
        self.executed.get(step).copied().unwrap_or(false)
    }

    /// Starts the run: every step that no trigger names runs, in order.
    pub fn start(&mut self, script: &Script, ctx: &Context) -> Vec<Output> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        let steps: Vec<usize> = (1..=script.steps)
            .filter(|&s| !is_triggered(script, s))
            .collect();
        let mut out = self.run_steps(script, ctx, &steps, Pass::Normal);
        self.fire_pending(script, ctx, &mut out);
        out
    }

    /// The caster's animation reached `note`.
    pub fn caster_note(&mut self, script: &Script, ctx: &Context, note: u32) -> Vec<Output> {
        let mut steps = steps_for(&script.triggers_oneshot, &note);
        steps.extend(steps_for(&script.triggers_repeatable, &note));
        self.run_note_steps(script, ctx, steps)
    }

    /// The target's animation reached `note`.
    pub fn target_note(&mut self, script: &Script, ctx: &Context, note: u32) -> Vec<Output> {
        let steps = steps_for(&script.triggers_target_note, &note);
        self.run_note_steps(script, ctx, steps)
    }

    fn run_note_steps(&mut self, script: &Script, ctx: &Context, steps: Vec<usize>) -> Vec<Output> {
        if !self.started || self.ended || steps.is_empty() {
            return Vec::new();
        }
        let mut out = self.run_steps(script, ctx, &steps, Pass::Normal);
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
                let mut steps = steps_for(&script.triggers_oneshot, &note);
                steps.extend(steps_for(&script.triggers_repeatable, &note));
                let more = self.run_steps(script, ctx, &steps, Pass::Normal);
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
        self.run_note_steps(script, ctx, steps)
    }

    /// The projectile named `name` came near its target.
    pub fn projectile_near(&mut self, script: &Script, ctx: &Context, name: &str) -> Vec<Output> {
        let steps = named(&script.projectile_near_by_name, name);
        self.run_note_steps(script, ctx, steps)
    }

    /// The projectile named `name` timed out.
    pub fn projectile_timeout(
        &mut self,
        script: &Script,
        ctx: &Context,
        name: &str,
    ) -> Vec<Output> {
        let steps = named(&script.projectile_timeout_by_name, name);
        self.run_note_steps(script, ctx, steps)
    }

    /// Ends the run: the guaranteed steps that have not run yet run, and
    /// then the end steps run.
    pub fn end(&mut self, script: &Script, ctx: &Context) -> Vec<Output> {
        if self.ended {
            return Vec::new();
        }
        let guaranteed: Vec<usize> = script
            .guaranteed_steps
            .iter()
            .copied()
            .filter(|&s| !self.executed(s))
            .collect();
        let mut out = self.run_steps(script, ctx, &guaranteed, Pass::Guaranteed);
        self.pending_notes.clear();
        let end = script.on_appearance_end_steps.clone();
        out.extend(self.run_steps(script, ctx, &end, Pass::Guaranteed));
        self.pending_notes.clear();
        self.ended = true;
        out
    }

    /// The run's ability ticked again while the run was alive, as a channel
    /// does. Every step that waits on a note or a projectile may run once
    /// more, and the script moves on to the next result (inferred from the
    /// client's "replay looping appearance" effect trigger). Guaranteed and
    /// end steps are not replayed.
    pub fn replay(&mut self, script: &Script) {
        for s in 1..=script.steps {
            if is_triggered(script, s)
                && !script.guaranteed_steps.contains(&s)
                && !script.on_appearance_end_steps.contains(&s)
                && let Some(e) = self.executed.get_mut(s)
            {
                *e = false;
            }
        }
        if self.cursor + 1 < self.results.len() {
            self.cursor += 1;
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
            if step == 0 || step > script.steps || self.executed(step) {
                continue;
            }
            if !self.check(script, ctx, step) {
                continue;
            }
            self.executed[step] = true;
            self.execute(script, step, pass, &mut out);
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
                // Parameter 58 is an appearance number. Number 0 is this
                // appearance: the check fails when the same script already
                // played for the same use of the ability, as for the second
                // target of an area attack (inferred). Another number is
                // read as a step of this run (inferred).
                let n = c.int(58).unwrap_or(0);
                if n < 0 || n as usize > script.steps {
                    true
                } else if n == 0 {
                    !ctx.same_appearance_played && !self.executed(step)
                } else {
                    !self.executed(n as usize)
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

    fn execute(&mut self, script: &Script, step: usize, pass: Pass, out: &mut Vec<Output>) {
        for v in script.set_vars.iter().filter(|v| v.step == step) {
            self.vars.insert(v.var_name.clone(), v.value.clone());
        }
        for (i, r) in script.rolls.iter().enumerate() {
            if r.step != step || r.choices.is_empty() {
                continue;
            }
            // A weighted pick, seeded by the step and the result count so a
            // run is repeatable.
            let total: i64 = r.choices.iter().map(|(_, w)| (*w).max(1)).sum();
            let mut pick = (self.results.len() as i64 * 7919 + i as i64 * 104729 + step as i64)
                .rem_euclid(total.max(1));
            for (v, w) in &r.choices {
                pick -= (*w).max(1);
                if pick < 0 {
                    self.vars.insert(r.var_name.clone(), v.clone());
                    break;
                }
            }
        }
        for (i, a) in script.actions.iter().enumerate() {
            if a.step == step && pass == Pass::Normal {
                out.push(Output::Action(i));
            }
        }
        for (i, f) in script.effects.iter().enumerate() {
            if f.step == step {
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
        for &(s, op) in &script.result_ops {
            if s != step {
                continue;
            }
            match op {
                // Get and skip both move the script to the next result
                // (inferred from their names and the client's result list).
                epp::GET_NEXT_RESULT | epp::SKIP_NEXT_RESULT => {
                    if self.cursor + 1 < self.results.len() {
                        self.cursor += 1;
                    }
                }
                _ => {}
            }
        }
        // A step that sets a hit note fires that note at once. The caller
        // feeds it back through `caster_note`; record it here.
        for h in script.hit_notes.iter().filter(|h| h.step == step) {
            self.pending_notes.push(h.note);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::epp::{HitNote, PlayFx, StepCondition};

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
            on_projectile_hit: false,
            on_appearance_end: false,
            projectile_speed: None,
            projectile_arc: None,
            projectile_near_distance: None,
            projectile_trajectory: Default::default(),
            projectile_name: None,
            projectile_constant_time: None,
            projectile_start_offset: 0.0,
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
