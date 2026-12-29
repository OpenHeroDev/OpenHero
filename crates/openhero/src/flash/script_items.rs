//! Items a mission script gives the player or takes from the bag.
//!
//! The script runner names the record and the count
//! (`viewer_area::hydra_runner::script_items`), and this puts them in the bag
//! the way loot goes in. What does not fit waits in a letter. A mission's
//! reward can stay unclaimed while the bag is full, but a script that has run
//! does not come back, so its items need a place of their own.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use swtor_world::mail::{self, LetterTexts, MailAttachment};
use viewer_area::hydra_runner::script_items::{BagChange, requeue_bag_changes, take_bag_changes};

use super::commands::{CommandContext, warn_player};
use super::{Overlay, inventory_ui};

/// How long to wait after a letter could not be saved.
const TRY_AGAIN: Duration = Duration::from_secs(5);
static WAIT_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// What a give left over.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Given {
    All,
    /// This many found no room.
    Left(u32),
    Unreadable,
}

/// Gives `count` through `put`, which returns how many found room, or `None`
/// when the item cannot be read.
fn give(count: u32, put: impl FnOnce(u32) -> Option<u32>) -> Given {
    match put(count) {
        None => Given::Unreadable,
        Some(n) if n >= count => Given::All,
        Some(n) => Given::Left(count - n),
    }
}

/// Whether scripts mean credits by the item `record`.
fn is_credits(record: &str) -> bool {
    record.eq_ignore_ascii_case(swtor_world::currencies::CREDITS_RECORD)
}

/// Takes up to `count` credits. Returns how many there were to take. Credits
/// given before are still queued, so they are added first.
fn take_credits(taxis: Option<&mut crate::taxi::Taxis>, count: u32) -> u32 {
    let Some(taxis) = taxis else { return 0 };
    crate::taxi::drain_pending_credits(taxis);
    let taken = taxis.credits().clamp(0, i64::from(count));
    if taken > 0 {
        taxis.set_credits(taxis.credits() - taken);
    }
    taken as u32
}

/// Carries out what the scripts asked for, once the bag is the playing
/// character's.
pub(super) fn apply(
    o: &Overlay,
    inventory: &mut inventory_ui::PlayerInventory,
    ctx: &mut CommandContext,
) {
    // Nothing goes to the bag or the mailbox during a scene.
    if super::saves_held() || inventory.seeded_key() != Some(inventory_ui::seed_key().as_str()) {
        return;
    }
    let waiting = WAIT_UNTIL
        .lock()
        .is_ok_and(|w| w.is_some_and(|until| Instant::now() < until));
    if waiting {
        return;
    }
    let (Some(install), Some(catalog)) = (ctx.install.as_deref(), ctx.catalog.as_deref()) else {
        return;
    };
    let toon = crate::story::current_toon();
    // A script can take currencies and credits, so the requests stay queued
    // until this character's amounts are read.
    let amounts_read =
        ctx.purse.is_settled() && ctx.taxis.as_deref().is_none_or(|t| t.is_read_for(toon));
    if !amounts_read {
        return;
    }
    let changes = take_bag_changes();
    if changes.is_empty() {
        return;
    }
    let mut retry = Vec::new();
    for change in changes {
        // The player went to another character before this ran.
        let away = change.toon != toon;
        if !change.give {
            if away {
                warn!(
                    "script items: {} x{} was not taken from character {:?}, who left",
                    change.record, change.count, change.toon
                );
                continue;
            }
            let mut taken = inventory.remove_count(&change.record, change.count);
            // Currencies and credits are not in the bag.
            let left = change.count - taken;
            if left > 0 {
                taken += if is_credits(&change.record) {
                    take_credits(ctx.taxis.as_deref_mut(), left)
                } else {
                    ctx.purse.take_item(&change.record, left)
                };
            }
            info!(
                "script items: took {taken} of {} x{}",
                change.record, change.count
            );
            continue;
        }
        if !away && is_credits(&change.record) {
            crate::taxi::queue_credits(i64::from(change.count));
            info!("script items: gave {} credits", change.count);
            continue;
        }
        let given = if away {
            Given::Left(change.count)
        } else {
            give(change.count, |count| {
                crate::combat_flash::put_count_in_bag(
                    inventory,
                    &install.0,
                    &catalog.0,
                    &change.record,
                    count,
                )
            })
        };
        info!(
            "script items: gave {} x{}: {given:?}",
            change.record, change.count
        );
        match given {
            Given::All => {}
            Given::Unreadable => warn_player(
                o,
                format!(
                    "A mission gave you the item {}, but OpenHero could not read it.",
                    change.record
                ),
            ),
            Given::Left(left) => {
                let rest = BagChange {
                    count: left,
                    ..change
                };
                if hold(&rest, &install.0) {
                    if !away {
                        let full = inventory_ui::inventory_full_text(Some(&*install.0));
                        warn_player(o, full);
                        warn_player(o, "The items that did not fit are in your mailbox.");
                    }
                } else {
                    retry.push(rest);
                }
            }
        }
    }
    if !retry.is_empty() {
        requeue_bag_changes(retry);
        if let Ok(mut wait) = WAIT_UNTIL.lock() {
            *wait = Some(Instant::now() + TRY_AGAIN);
        }
    }
}

/// Puts a grant in its character's mailbox. False when it could not be saved.
fn hold(change: &BagChange, install: &tor_vfs::Install) -> bool {
    let Some(dir) = ::input::settings_dir() else {
        return false;
    };
    let char_id = super::mail_ui::char_id_of(change.toon);
    let held = mail::edit(&dir, &char_id, |inbox| {
        inbox.hold_items(
            vec![MailAttachment {
                record: change.record.clone(),
                count: change.count,
            }],
            &LetterTexts::lost_items(Some(install)),
            mail::now_secs(),
        );
    });
    if let Err(e) = &held {
        warn!("script items: {char_id}: {e}");
    }
    held.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flash_hud::panels::ItemEntry;

    #[test]
    fn a_full_bag_leaves_the_rest_for_the_mailbox() {
        let mut inv = inventory_ui::PlayerInventory::default();
        let item = ItemEntry {
            name: "Token".into(),
            ..Default::default()
        };
        let mut put = |count| Some(inv.add_count(&item, "itm.test.token", 1, count));
        assert_eq!(give(48, &mut put), Given::All);
        assert_eq!(give(5, &mut put), Given::Left(3));
        assert_eq!(give(1, &mut put), Given::Left(1));
    }

    #[test]
    fn an_item_that_cannot_be_read_is_reported() {
        assert_eq!(give(1, |_| None), Given::Unreadable);
    }
}
