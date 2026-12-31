//! Counts what each spawner in the area has sent into the world, so that its
//! own limits and timers decide who comes back and when.

use super::*;
use fmt_swtor::gom::spawner::{GroupValues, SpawnTimer, SpawnerRecord};
use std::collections::{HashMap, HashSet};
use swtor_world::catalog::{PrototypeSource, spawner_fields_from};

/// What a placed spawner's record and its encounter ask for, for one player.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PostRules {
    /// How many come in all before the spawner is spent.
    pub limit: Option<u32>,
    /// How long after one falls the next comes, while the limit allows it.
    pub refill_ms: Option<u64>,
    /// How long after a defeat a standing world foe comes back.
    pub respawn_ms: Option<u64>,
}

impl PostRules {
    /// `encounter_refill_ms` is the time the encounter's own record gives. A
    /// spawner's dispense timer comes before it. A time of 0 is not a respawn
    /// time, because the foe would never be gone. A dispense timer that never
    /// runs out gives no time at all, so the encounter's own time counts.
    pub fn new(values: GroupValues, encounter_refill_ms: Option<u64>) -> Self {
        let dispense = values
            .dispense
            .filter(|timer| !timer.is_never())
            .and_then(SpawnTimer::millis);
        let own = dispense.filter(|_| values.limit.is_none());
        let some_time = |ms: &u64| *ms > 0;
        Self {
            limit: values.limit,
            refill_ms: dispense,
            respawn_ms: own
                .filter(some_time)
                .or(encounter_refill_ms.filter(some_time)),
        }
    }
}

#[derive(Debug, Default)]
struct Post {
    rules: PostRules,
    /// How many bodies the spawner has in the world. A defeated foe stands up
    /// again in its own body, so this is also the most that can be alive.
    bodies: u32,
    /// How many of the limit are used up.
    sent: u32,
    /// Goes up each time a spent spawner of a standing world encounter starts
    /// over.
    cycle: u32,
    /// Set while the spawner has fewer bodies than it may keep alive.
    top_up: Option<TopUp>,
}

/// How a spawner whose first wave is smaller than its live maximum sends the
/// rest.
///
/// That the game goes on until the maximum is reached is inferred from the
/// record, which has one number for each wave and another for the most alive.
#[derive(Debug)]
struct TopUp {
    spawner: viewer::model::Spawner,
    /// How many bodies there are when it is done.
    most: u32,
    /// How many come at a time.
    wave: u32,
    every_ms: u64,
    next_at: u64,
}

/// What a foe's defeat means for its spawner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fall {
    /// The spawner sends the next one after this many milliseconds.
    Refill(u64),
    /// The foe follows its encounter's respawn rule, with the time its
    /// records give, if any.
    Encounter(Option<u64>),
}

/// Why a placed foe is kept out of the world for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// Its spawn delay runs until this time.
    Delay { until: u64 },
    /// Its encounter has as many alive as it allows. One may take a free
    /// place this long after the last defeat.
    Full {
        group: u32,
        cap: usize,
        refill_ms: u64,
    },
}

/// See the module's own text.
#[derive(Resource, Default)]
pub struct SpawnLedger {
    generation: Option<u32>,
    records: HashMap<(String, String), std::sync::Arc<SpawnerRecord>>,
    /// Where the room puts each foe, in metres, and the script of the scene
    /// that it stages there.
    places: HashMap<EntityId, ([f32; 3], Option<u64>)>,
    posts: HashMap<String, Post>,
    foes: HashMap<EntityId, (String, u32)>,
    /// The further ones of a spawner that keeps several alive, each with the
    /// post it belongs to.
    copies: HashMap<String, String>,
    /// Foes kept out for now, and whether each was visible before.
    held: HashMap<Entity, (Hold, bool)>,
    delay_served: HashSet<Entity>,
    refilling: HashSet<EntityId>,
    last_fall: HashMap<u32, u64>,
}

impl SpawnLedger {
    /// Forgets the last area's counts when the area changed.
    pub fn enter(&mut self, generation: Option<u32>) {
        if self.generation != generation {
            *self = Self {
                generation,
                records: std::mem::take(&mut self.records),
                ..Default::default()
            };
        }
    }

    /// The spawner's record, read once for each record and slot.
    pub fn record(
        &mut self,
        source: &dyn PrototypeSource,
        spawner: &viewer::model::Spawner,
    ) -> std::sync::Arc<SpawnerRecord> {
        let slot = spawner.encounter.as_ref().map(|e| e.slot.clone());
        self.records
            .entry((spawner.fqn.clone(), slot.unwrap_or_default()))
            .or_insert_with(|| {
                std::sync::Arc::new(
                    spawner_fields_from(source, spawner)
                        .map(|f| SpawnerRecord::from_fields(&f))
                        .unwrap_or_default(),
                )
            })
            .clone()
    }

    /// Notes where the room puts foe `who`, and the scene it stages there.
    pub fn place(&mut self, who: EntityId, at: [f32; 3], show: Option<u64>) {
        // Someone who was made anew takes the place over.
        self.places.retain(|_, (place, _)| *place != at);
        self.places.insert(who, (at, show));
    }

    /// The foe that the room puts at `at`.
    pub fn placed_at(&self, at: [f32; 3]) -> Option<EntityId> {
        self.places
            .iter()
            .find(|(_, (place, _))| *place == at)
            .map(|(who, _)| *who)
    }

    /// Every foe that stages a scene, with the id of its script.
    pub fn shows(&self) -> impl Iterator<Item = (EntityId, u64)> + '_ {
        self.places
            .iter()
            .filter_map(|(who, (_, show))| Some((*who, (*show)?)))
    }

    /// The area the counts are for.
    pub fn generation(&self) -> Option<u32> {
        self.generation
    }

    pub fn is_copy(&self, key: &str) -> bool {
        self.copies.contains_key(key)
    }

    pub fn add_copy(&mut self, copy: String, post: &str) {
        self.copies.insert(copy, post.to_string());
    }

    /// Notes foe `who`, which stands at the place `key` names. `first_wave`
    /// is how many of its spawner stand there at first. True for the first
    /// foe of a spawner.
    pub fn arm(&mut self, who: EntityId, key: &str, rules: PostRules, first_wave: u32) -> bool {
        let post = self
            .copies
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_string());
        let mut first = false;
        let cycle = self
            .posts
            .entry(post.clone())
            .or_insert_with(|| {
                first = true;
                Post {
                    rules,
                    bodies: first_wave,
                    sent: first_wave,
                    cycle: 0,
                    top_up: None,
                }
            })
            .cycle;
        self.foes.insert(who, (post, cycle));
        first
    }

    /// Has the spawner at the place `key` names send more on its dispense
    /// timer until it has as many alive as `values` allows. `spawner` is the
    /// placed one that its first foe came from.
    pub fn top_up(
        &mut self,
        key: &str,
        spawner: &viewer::model::Spawner,
        values: GroupValues,
        now: u64,
    ) {
        let Some(post) = self.posts.get_mut(key) else {
            return;
        };
        let (Some(max_live), Some(every_ms)) = (values.max_live, post.rules.refill_ms) else {
            return;
        };
        let most = values.limit.map_or(max_live, |limit| max_live.min(limit));
        if post.bodies < most {
            post.top_up = Some(TopUp {
                spawner: spawner.clone(),
                most,
                wave: values.first_wave(),
                every_ms,
                next_at: now + every_ms,
            });
        }
    }

    /// The further ones that spawners send now to reach their live maximum.
    /// `alive` gives whether a foe is alive, and `None` for one that is not in
    /// the world. A spawner sends nothing while all of its foes are out of the
    /// world, or defeated with none on the way back.
    pub fn due_top_ups(
        &mut self,
        now: u64,
        alive: impl Fn(EntityId) -> Option<bool>,
    ) -> Vec<viewer::model::Spawner> {
        let mut coming = Vec::new();
        for (key, post) in &mut self.posts {
            let Some(top_up) = &mut post.top_up else {
                continue;
            };
            if now < top_up.next_at {
                continue;
            }
            top_up.next_at = now + top_up.every_ms.max(1);
            let stands = self.foes.iter().any(|(who, (own, _))| {
                own == key && alive(*who).is_some_and(|up| up || self.refilling.contains(who))
            });
            if !stands {
                continue;
            }
            let left = post
                .rules
                .limit
                .map_or(u32::MAX, |limit| limit.saturating_sub(post.sent));
            let wave = top_up
                .wave
                .min(top_up.most.saturating_sub(post.bodies))
                .min(left);
            // The ring's first places belong to those already there.
            let taken = post.bodies.saturating_sub(1);
            for copy in top_up
                .spawner
                .ring(taken + wave)
                .into_iter()
                .skip(taken as usize)
            {
                let copy_key = viewer_area::area_stream::spawner_look_key(&copy);
                self.copies.insert(copy_key, key.clone());
                coming.push(copy);
            }
            post.bodies += wave;
            post.sent += wave;
            if post.bodies >= top_up.most {
                post.top_up = None;
            }
        }
        coming
    }

    /// Takes back the count of a further one that its encounter had no room
    /// for. Its spawner sends no more to reach its live maximum.
    pub fn refused(&mut self, key: &str) {
        if let Some(post) = self.copies.get(key)
            && let Some(post) = self.posts.get_mut(post)
        {
            post.bodies = post.bodies.saturating_sub(1);
            post.sent = post.sent.saturating_sub(1);
            post.top_up = None;
        }
    }

    /// Starts the counts of the spawners of `foes` over, once a script has put
    /// all of these foes back at their places. The bodies that stand there are
    /// the first wave again.
    pub fn reset(&mut self, foes: &[EntityId]) {
        let mut reset = HashSet::new();
        for who in foes {
            self.refilling.remove(who);
            if let Some((key, _)) = self.foes.get(who) {
                reset.insert(key.clone());
            }
        }
        for key in &reset {
            if let Some(post) = self.posts.get_mut(key) {
                post.sent = post.bodies;
            }
        }
        for (key, cycle) in self.foes.values_mut() {
            if reset.contains(&*key)
                && let Some(post) = self.posts.get(&*key)
            {
                *cycle = post.cycle;
            }
        }
    }

    /// Counts a defeat. `world_mob` says that the encounter's foes come back.
    pub fn fell(&mut self, who: EntityId, world_mob: bool) -> Fall {
        let Some((key, cycle)) = self.foes.get_mut(&who) else {
            return Fall::Encounter(None);
        };
        let Some(post) = self.posts.get_mut(&*key) else {
            return Fall::Encounter(None);
        };
        let own = Fall::Encounter(post.rules.respawn_ms);
        let Some(limit) = post.rules.limit else {
            return own;
        };
        if *cycle == post.cycle && post.sent < limit {
            if let Some(ms) = post.rules.refill_ms {
                post.sent += 1;
                self.refilling.insert(who);
                // The same body stands up again, so it has to fade first.
                return Fall::Refill(ms.max(CORPSE_FADE_MS));
            }
            // The refill time is not known. A standing world foe comes back
            // after its encounter's time, and any other stays gone.
            if world_mob {
                post.sent += 1;
            }
            return own;
        }
        if world_mob {
            // The spawner is spent. It starts over, as the encounter does.
            if *cycle == post.cycle {
                post.cycle += 1;
                post.sent = 0;
            }
            post.sent += 1;
            *cycle = post.cycle;
        }
        own
    }

    pub fn note_fall(&mut self, group: u32, now: u64) {
        self.last_fall.insert(group, now);
    }

    pub fn revived(&mut self, who: EntityId) {
        self.refilling.remove(&who);
    }

    /// The defeated foes whose spawner has another one on the way.
    pub fn refilling(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.refilling.iter().copied()
    }

    pub fn hold(&mut self, entity: Entity, hold: Hold, was_visible: bool) {
        self.held.insert(entity, (hold, was_visible));
    }

    pub fn is_held(&self, entity: Entity) -> bool {
        self.held.contains_key(&entity)
    }

    pub fn delay_served(&self, entity: Entity) -> bool {
        self.delay_served.contains(&entity)
    }

    /// Lets a held foe go when its time has come, and returns whether it was
    /// visible before. `living` counts an encounter group's living members.
    pub fn release(
        &mut self,
        entity: Entity,
        now: u64,
        living: impl Fn(u32) -> usize,
    ) -> Option<bool> {
        let (hold, was_visible) = *self.held.get(&entity)?;
        let ready = match hold {
            Hold::Delay { until } => now >= until,
            Hold::Full {
                group,
                cap,
                refill_ms,
            } => {
                let since = self.last_fall.get(&group).copied().unwrap_or(0);
                living(group) < cap && now >= since.saturating_add(refill_ms)
            }
        };
        if !ready {
            return None;
        }
        self.held.remove(&entity);
        if matches!(hold, Hold::Delay { .. }) {
            self.delay_served.insert(entity);
        }
        Some(was_visible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::spawner::{EncounterRefill, NEVER_SECS};

    const A: EntityId = EntityId(101);
    const B: EntityId = EntityId(102);

    fn rules(limit: Option<u32>, dispense: Option<SpawnTimer>) -> PostRules {
        let values = GroupValues {
            limit,
            dispense,
            ..Default::default()
        };
        PostRules::new(values, None)
    }

    #[test]
    fn a_total_limit_ends_the_refills() {
        let mut ledger = SpawnLedger::default();
        let rules = rules(Some(4), Some(SpawnTimer::Seconds(5)));
        assert!(ledger.arm(A, "post", rules, 2));
        ledger.add_copy("copy".into(), "post");
        assert!(!ledger.arm(B, "copy", rules, 2));

        assert_eq!(ledger.fell(A, false), Fall::Refill(5_000));
        assert_eq!(ledger.refilling().collect::<Vec<_>>(), [A]);
        ledger.revived(A);
        assert_eq!(ledger.refilling().count(), 0);
        assert_eq!(ledger.fell(B, false), Fall::Refill(5_000));
        ledger.revived(B);
        // All four have come.
        assert_eq!(ledger.fell(A, false), Fall::Encounter(None));
        assert_eq!(ledger.fell(B, false), Fall::Encounter(None));
    }

    #[test]
    fn a_spent_world_spawner_starts_over() {
        let mut ledger = SpawnLedger::default();
        let rules = rules(Some(2), Some(SpawnTimer::Seconds(5)));
        ledger.arm(A, "post", rules, 2);
        ledger.add_copy("copy".into(), "post");
        ledger.arm(B, "copy", rules, 2);
        // Both come back by their encounter's rule, and the pair is again all
        // there is.
        for _ in 0..3 {
            assert_eq!(ledger.fell(A, true), Fall::Encounter(None));
            assert_eq!(ledger.fell(B, true), Fall::Encounter(None));
        }
    }

    #[test]
    fn an_unknown_refill_time_keeps_the_old_behaviour() {
        let mut ledger = SpawnLedger::default();
        let named = Some(SpawnTimer::Named("CRF_DEFAULT"));
        // The length may be filled in later, so this states it is not known.
        let mut unknown = rules(Some(12), named);
        unknown.refill_ms = None;
        ledger.arm(A, "post", unknown, 3);
        assert_eq!(ledger.fell(A, false), Fall::Encounter(None));
        assert_eq!(ledger.refilling().count(), 0);
    }

    #[test]
    fn the_spawners_time_comes_before_the_encounters() {
        let values = |dispense| GroupValues {
            dispense,
            ..Default::default()
        };
        let five = Some(SpawnTimer::Seconds(5));
        let zero = Some(SpawnTimer::Seconds(0));
        let respawn = |dispense, enc| PostRules::new(values(dispense), enc).respawn_ms;
        assert_eq!(respawn(five, Some(9_000)), Some(5_000));
        assert_eq!(respawn(zero, Some(9_000)), Some(9_000));
        assert_eq!(respawn(zero, None), None);
        assert_eq!(respawn(None, None), None);
    }

    #[test]
    fn a_timer_that_never_runs_out_gives_no_time() {
        let never = Some(SpawnTimer::Seconds(NEVER_SECS));
        let values = GroupValues {
            dispense: never,
            ..Default::default()
        };
        // In a world encounter the encounter's own time counts.
        let own = PostRules::new(values, Some(9_000));
        assert_eq!((own.refill_ms, own.respawn_ms), (None, Some(9_000)));
        let mut ledger = SpawnLedger::default();
        ledger.arm(A, "post", own, 1);
        assert_eq!(ledger.fell(A, true), Fall::Encounter(Some(9_000)));

        // An encounter whose own time is also 999 gives none, so its foes come
        // back after the six minutes.
        let encounter = EncounterRefill {
            refill: never,
            ..Default::default()
        };
        let neither = PostRules::new(values, encounter.refill_ms());
        let mut ledger = SpawnLedger::default();
        ledger.arm(A, "post", neither, 1);
        let Fall::Encounter(authored) = ledger.fell(A, true) else {
            panic!("a spawner that never sends another one does not refill");
        };
        assert_eq!(
            respawn_delay_ms(true, true, authored),
            Some(WORLD_MOB_RESPAWN_MS)
        );

        // Outside a world encounter the foe stays gone, with a limit or
        // without one.
        for limit in [None, Some(4)] {
            let mut ledger = SpawnLedger::default();
            ledger.arm(A, "post", rules(limit, never), 1);
            let Fall::Encounter(authored) = ledger.fell(A, false) else {
                panic!("a spawner that never sends another one does not refill");
            };
            assert_eq!(respawn_delay_ms(true, false, authored), None);
            assert_eq!(ledger.refilling().count(), 0);
        }
    }

    #[test]
    fn a_reset_starts_the_counts_over() {
        let mut ledger = SpawnLedger::default();
        let rules = rules(Some(2), Some(SpawnTimer::Seconds(5)));
        ledger.arm(A, "post", rules, 1);
        assert_eq!(ledger.fell(A, false), Fall::Refill(5_000));
        // The encounter is reset while the second one is on its way.
        ledger.reset(&[A]);
        assert_eq!(ledger.refilling().count(), 0);
        assert_eq!(ledger.fell(A, false), Fall::Refill(5_000));
        ledger.revived(A);
        assert_eq!(ledger.fell(A, false), Fall::Encounter(None));
    }

    #[test]
    fn a_refused_one_does_not_count_as_sent() {
        let mut ledger = SpawnLedger::default();
        let rules = rules(Some(3), Some(SpawnTimer::Seconds(5)));
        ledger.arm(A, "post", rules, 2);
        ledger.add_copy("copy".into(), "post");
        ledger.refused("copy");
        for _ in 0..2 {
            assert_eq!(ledger.fell(A, false), Fall::Refill(5_000));
            ledger.revived(A);
        }
        assert_eq!(ledger.fell(A, false), Fall::Encounter(None));
    }

    fn placed() -> viewer::model::Spawner {
        viewer::model::Spawner {
            name: "wave".into(),
            path: "wave".into(),
            fqn: "spn.test.wave".into(),
            kind: viewer::model::SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [10.0, 0.0, 10.0],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        }
    }

    #[test]
    fn a_small_first_wave_grows_to_the_live_maximum() {
        let values = GroupValues {
            count: Some(2),
            max_live: Some(5),
            limit: Some(6),
            dispense: Some(SpawnTimer::Seconds(5)),
        };
        let mut ledger = SpawnLedger::default();
        ledger.arm(A, "post", PostRules::new(values, None), 2);
        ledger.top_up("post", &placed(), values, 1_000);
        let up = |_| Some(true);
        assert!(ledger.due_top_ups(5_999, up).is_empty());
        // Nobody comes while the first ones are out of the world.
        assert!(ledger.due_top_ups(6_000, |_| None).is_empty());
        assert!(ledger.due_top_ups(6_001, up).is_empty());
        let second = ledger.due_top_ups(11_000, up);
        assert_eq!(second.len(), 2);
        let third = ledger.due_top_ups(16_000, up);
        assert_eq!(third.len(), 1);
        assert!(ledger.due_top_ups(60_000, up).is_empty());
        // Each has a place of its own, beside the first wave's copy.
        let first = placed().ring(1);
        let mut places: Vec<_> = first
            .iter()
            .chain(&second)
            .chain(&third)
            .map(viewer_area::area_stream::spawner_look_key)
            .collect();
        assert!(places[1..].iter().all(|key| ledger.is_copy(key)));
        places.sort();
        places.dedup();
        assert_eq!(places.len(), 4);
        // Five of the six have come, so one more follows.
        assert_eq!(ledger.fell(A, false), Fall::Refill(5_000));
        ledger.revived(A);
        assert_eq!(ledger.fell(A, false), Fall::Encounter(None));
    }

    #[test]
    fn a_total_limit_also_ends_the_growth() {
        let values = GroupValues {
            count: Some(1),
            max_live: Some(3),
            limit: Some(3),
            dispense: Some(SpawnTimer::Seconds(5)),
        };
        let mut ledger = SpawnLedger::default();
        ledger.arm(A, "post", PostRules::new(values, None), 1);
        ledger.top_up("post", &placed(), values, 0);
        assert_eq!(ledger.fell(A, false), Fall::Refill(5_000));
        // The first one is on its way back, so the spawner is still at work.
        let down = |_| Some(false);
        assert_eq!(ledger.due_top_ups(5_000, down).len(), 1);
        assert!(ledger.due_top_ups(10_000, down).is_empty());
    }

    #[test]
    fn a_full_encounter_lets_the_next_one_in_after_its_refill() {
        let mut ledger = SpawnLedger::default();
        let next = Entity::from_raw_u32(1).unwrap();
        let full = Hold::Full {
            group: 7,
            cap: 2,
            refill_ms: 3_000,
        };
        ledger.hold(next, full, true);
        ledger.note_fall(7, 10_000);
        assert_eq!(ledger.release(next, 20_000, |_| 2), None);
        assert_eq!(ledger.release(next, 12_000, |_| 1), None);
        assert_eq!(ledger.release(next, 13_000, |_| 1), Some(true));
        assert!(!ledger.is_held(next));
    }

    #[test]
    fn a_spawn_delay_runs_once() {
        let mut ledger = SpawnLedger::default();
        let foe = Entity::from_raw_u32(1).unwrap();
        ledger.hold(foe, Hold::Delay { until: 5_000 }, false);
        assert_eq!(ledger.release(foe, 4_999, |_| 0), None);
        assert_eq!(ledger.release(foe, 5_000, |_| 0), Some(false));
        assert!(ledger.delay_served(foe));
    }

    #[test]
    fn another_area_starts_with_empty_counts() {
        let mut ledger = SpawnLedger::default();
        ledger.enter(Some(1));
        let rules = rules(Some(1), None);
        assert!(ledger.arm(A, "post", rules, 1));
        ledger.enter(Some(1));
        assert!(!ledger.arm(B, "post", rules, 1));
        ledger.enter(Some(2));
        assert!(ledger.arm(B, "post", rules, 1));
    }

    /// Follows placed spawners of five planets from the room files to the
    /// ledger: which enemy the chances pick, and who comes back.
    #[test]
    fn real_spawners_choose_their_enemy_and_keep_their_limit() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            eprintln!("skipped: no game install");
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        for (area, part, slot) in [
            (
                "4611686022825732973",
                "slaying_the_beast.ancient_beast",
                "a",
            ),
            (
                "4611686019047870293",
                "poi11_guild_warehouses_mob01_sf01",
                "",
            ),
            ("4611686018427650020", "poi13_camp_utbara_mob01_sf01", "d"),
            ("4611686019869492753", "callef_flesh_raiders", "a"),
            ("4611686019802841877", "poi14_rust_yards_mob01_sf01", "a"),
        ] {
            let placed: Vec<_> = swtor_world::spawners::area_spawners(&install, area)
                .unwrap()
                .into_iter()
                .filter(|s| {
                    s.encounter.as_ref().is_some_and(|e| {
                        e.fqn.ends_with(part)
                            && (slot.is_empty() || e.slot.eq_ignore_ascii_case(slot))
                    })
                })
                .collect();
            assert!(!placed.is_empty(), "{part} is placed in {area}");
            let mut ledger = SpawnLedger::default();
            let mut enemies = std::collections::BTreeMap::<String, usize>::new();
            for (at, spawner) in placed.iter().enumerate() {
                let npc = swtor_combat_data::encounter::posted_record(&source, spawner).unwrap();
                *enemies.entry(npc).or_default() += 1;
                let record = ledger.record(&source, spawner);
                let values = record.for_group(1);
                let rules = PostRules::new(values, None);
                if at == 0 {
                    println!("{part}: {} placed, {values:?}, {rules:?}", placed.len());
                    if part.ends_with("ancient_beast") {
                        assert!(values.dispense.unwrap().is_never());
                        assert_eq!((values.first_wave(), values.limit), (1, None));
                    }
                }
                // The first wave falls, and then everyone who replaces it.
                let (first, key) = (values.first_wave(), format!("{part} {at}"));
                let mut alive: Vec<EntityId> = (0..first).map(|n| EntityId(1_000 + n)).collect();
                for who in &alive {
                    ledger.arm(*who, &key, rules, first);
                }
                let mut fallen = 0;
                while let Some(who) = alive.pop() {
                    fallen += 1;
                    assert!(fallen <= 100, "{part} never stops");
                    if let Fall::Refill(_) = ledger.fell(who, false) {
                        ledger.revived(who);
                        alive.push(who);
                    }
                }
                if let (Some(limit), Some(_)) = (values.limit, rules.refill_ms) {
                    assert_eq!(fallen, limit, "{part}");
                } else {
                    assert_eq!(fallen, first, "{part}");
                }
            }
            println!("  {enemies:?}");
        }
    }
}
