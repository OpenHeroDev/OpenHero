//! Giving a gift from the bag to the companion that is out.
//!
//! Using a gift starts its cast. The gift is spent and the influence added
//! only when the cast ends; moving, being hurt, fighting or losing the
//! companion breaks it off and keeps the gift.

use bevy::prelude::*;
use play::interact::{InteractChannel, ItemCast};
use swtor_world::catalog::InstallSource;
use swtor_world::companions::{AffectionRankThreshold, Companion, ContactEntry};
use swtor_world::gifts::{Gift, GiftRefusal, GiftTables};
use viewer::PLAYER;

use super::inventory_ui::{PlayerInventory, item_fields};
use crate::Game;
use crate::companions::ActiveCompanion;

/// The influence limit of a companion whose contact record gives none.
const DEFAULT_INFLUENCE_LIMIT: i64 = 250_000;

/// The gift being given, if any.
#[derive(Resource, Default)]
pub(crate) struct Giving(Option<Offer>);

struct Offer {
    item_id: u32,
    gift: Gift,
    tables: GiftTables,
    companion: Companion,
    limit: i64,
    brackets: Vec<AffectionRankThreshold>,
    /// The player's health when last looked at.
    hp: i64,
}

impl Offer {
    fn gain(&self, game: &Game) -> Result<i64, GiftRefusal> {
        let influence = game
            .world
            .companions()
            .get(self.companion.spec)
            .map_or(0, |c| c.influence);
        // Whether the character romanced the companion is not tracked yet.
        self.tables.gain(
            self.gift,
            &self.companion,
            false,
            influence,
            self.limit,
            &self.brackets,
        )
    }

    fn refusal_text(&self, why: GiftRefusal) -> String {
        let name = name_of(&self.companion);
        match why {
            GiftRefusal::AtLimit => format!("{name} is already at the influence limit."),
            GiftRefusal::NoGain => format!("{name} would gain no influence from this gift."),
        }
    }
}

fn name_of(companion: &Companion) -> &str {
    companion.display.as_deref().unwrap_or("Your companion")
}

/// Why the player can not give a gift now, for the start and the whole cast.
fn blocked(game: &Game, active: &ActiveCompanion) -> Option<&'static str> {
    let me = game.world.unit(PLAYER)?;
    let companion = active.unit_id.and_then(|id| game.world.unit(id));
    if !companion.is_some_and(sim::Unit::alive) {
        return Some("You need a companion with you to give a gift.");
    }
    if !me.alive() || me.in_combat || companion.is_some_and(|c| c.in_combat) {
        return Some("You cannot give a gift during a fight.");
    }
    (me.caster.activating.is_some() || game.interact_channel.is_some()).then_some("You are busy.")
}

/// Starts giving bag item `item_id` if it is a gift. `false` when it is not,
/// so that it is used as any other item.
#[allow(clippy::too_many_arguments)]
pub(super) fn start(
    giving: &mut Giving,
    game: &mut Game,
    inventory: &PlayerInventory,
    active: Option<&ActiveCompanion>,
    contacts: &[ContactEntry],
    walk: Option<&viewer::Walk>,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    item_id: u32,
) -> bool {
    use fmt_swtor::gom::known;
    let Some(item) = inventory.bag.iter().flatten().find(|i| i.id == item_id) else {
        return false;
    };
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return false;
    };
    let Some(record) = inventory
        .item_records
        .get(&item_id)
        .and_then(|fqn| item_fields(install, catalog, fqn))
        .map(|f| known::ItemRecord::from_fields(&f))
    else {
        return false;
    };
    let Some(gift) = Gift::from_item(&record) else {
        return false;
    };
    // A second click while one is being given.
    if game.item_cast.is_some() {
        return true;
    }
    let Some(active) = active else {
        return true;
    };
    if let Some(why) = blocked(game, active) {
        game.log.push(why.into());
        return true;
    }
    let (Some(companion), Some(walk), Some(me)) = (
        active.roster.as_ref().and_then(|r| {
            r.companions
                .iter()
                .find(|c| Some(c.spec) == active.spec_id)
                .cloned()
        }),
        walk,
        game.world.unit(PLAYER),
    ) else {
        return true;
    };
    let tables = match GiftTables::read(&InstallSource { catalog, install }) {
        Ok(tables) => tables,
        Err(e) => {
            warn!("companion gifts: {e}");
            return true;
        }
    };
    let offer = Offer {
        item_id,
        gift,
        tables,
        limit: contacts
            .iter()
            .find(|c| c.npc_spec == Some(companion.spec))
            .map(|c| c.max_influence)
            .filter(|limit| *limit > 0)
            .unwrap_or(DEFAULT_INFLUENCE_LIMIT),
        companion,
        brackets: active.rank_map.clone(),
        hp: me.hp,
    };
    if let Err(why) = offer.gain(game) {
        game.log.push(offer.refusal_text(why));
        return true;
    }
    let seconds = record
        .usage_ability
        .and_then(|id| catalog.fields_and_name_by_id(install, id).ok())
        .and_then(|(_, f)| known::Ability::from_fields(&f).casting_seconds)
        .unwrap_or(0.0);
    game.item_cast = Some(ItemCast {
        name: item.name.clone(),
        icon: item.icon.clone(),
        channel: InteractChannel::start(
            u64::from(item_id),
            game.world.now,
            (seconds.max(0.0) * 1_000.0) as u64,
            viewer::area_to_bevy(walk.motion.feet).to_array(),
        ),
    });
    giving.0 = Some(offer);
    true
}

/// Runs the cast, and gives the gift at its end.
pub(super) fn run(
    mut giving: ResMut<Giving>,
    mut game: ResMut<Game>,
    mut inventory: ResMut<PlayerInventory>,
    active: Res<ActiveCompanion>,
    walk: Option<Res<viewer::Walk>>,
) {
    let Some(offer) = giving.0.as_mut() else {
        return;
    };
    let game = &mut *game;
    let hp = game.world.unit(PLAYER).map_or(0, |u| u.hp);
    let hurt = hp < offer.hp;
    offer.hp = hp;
    let Some(cast) = game.item_cast.as_ref() else {
        giving.0 = None;
        return;
    };
    let channel = cast.channel;
    let moved =
        walk.is_none_or(|w| channel.broken_by_move(viewer::area_to_bevy(w.motion.feet).to_array()));
    let held = inventory
        .bag
        .iter()
        .flatten()
        .any(|i| i.id == offer.item_id);
    if hurt
        || moved
        || !held
        || active.spec_id != Some(offer.companion.spec)
        || blocked(game, &active).is_some()
    {
        game.item_cast = None;
        giving.0 = None;
        game.log.push("Gift cancelled.".into());
        return;
    }
    if !channel.finished(game.world.now) {
        return;
    }
    game.item_cast = None;
    let Some(offer) = giving.0.take() else {
        return;
    };
    match offer.gain(game) {
        Ok(gain) if inventory.consume_bag_item(offer.item_id) => {
            game.world
                .companions_mut()
                .add_influence(offer.companion.spec, gain);
            game.log.push(format!(
                "{} gains {gain} influence.",
                name_of(&offer.companion)
            ));
            crate::story::save_quests(game);
        }
        Ok(_) => {}
        Err(why) => game.log.push(offer.refusal_text(why)),
    }
}
