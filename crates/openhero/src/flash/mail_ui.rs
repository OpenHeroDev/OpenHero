//! The mail window (`Mail`, `MailViewMessage`) and the mail count on the
//! menu bar, over the letters in `saves/<char_id>/mail.txt`.
//!
//! The window asks for its letters with `cmdGetMailHeaders` and keeps a row
//! until `setDeleteMailResponse` removes it. There are no other players to
//! write to, so a letter the player sends is refused the way SWTOR refuses an
//! unknown name, and the draft stays in the window.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use flash_hud::panels::{ItemEntry, item_slot_tuple};
use flash_hud::{HudThread, Value};
use swtor_world::mail::{self, MAX_ATTACHMENTS, MailInbox, MailMessage};

use super::commands::{CommandContext, warn_player};
use super::{Overlay, inventory_ui};

/// `HSLEnums.MAIL_FLAG_*`.
const FLAG_HAS_ATTACHMENTS: u32 = 1 << 3;
const FLAG_ALREADY_READ: u32 = 1 << 7;
const FLAG_NOT_RESPONDABLE: u32 = 1 << 8;
const FLAG_DO_NOT_EXPIRE: u32 = 1 << 14;

/// `Mail.RESPONSE_*`.
const RESPONSE_SUCCESS: f64 = 0.0;
const RESPONSE_SERVER_FAIL: f64 = 1.0;
const RESPONSE_BAD_NAME: f64 = 2.0;
const RESPONSE_ATTACHMENT_FAIL: f64 = 7.0;

/// `IconButtonIdBase.ICONBUTTONID_TYPE_MAILITEM`.
const ICON_TYPE_MAIL_ITEM: f64 = 15.0;

/// How often the fixed answers are given again: the HUD forgets them when it
/// changes its movie.
const ANSWERS_EVERY: Duration = Duration::from_secs(1);

/// What the HUD was last told.
struct Shown {
    /// The mailbox and its save count, once read.
    mailbox: Option<(String, u64)>,
    count: usize,
    /// When the next letter on its way comes.
    next_arrival: Option<u64>,
    answered: Option<Instant>,
    /// The letter in the reading window: a click on one attachment sends the
    /// slot and not the letter.
    open_letter: Option<u64>,
    window: bool,
    /// A save slot replaced the character's mailbox.
    reload: bool,
}

static SHOWN: Mutex<Shown> = Mutex::new(Shown {
    mailbox: None,
    count: 0,
    next_arrival: None,
    answered: None,
    open_letter: None,
    window: false,
    reload: false,
});

fn shown<T>(with: impl FnOnce(&mut Shown) -> T) -> T {
    with(&mut SHOWN.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Reads the character's mailbox again, after a save slot replaced it, and
/// closes the mail windows.
pub(crate) fn reload() {
    shown(|s| s.reload = true);
}

fn num(n: impl Into<f64>) -> Value {
    Value::Number(n.into())
}

/// The save folder name of character `toon`.
pub(super) fn char_id_of(toon: Option<u32>) -> String {
    toon.map_or_else(
        || swtor_world::save::DEFAULT_CHAR_ID.to_string(),
        |id| id.to_string(),
    )
}

/// Changes the playing character's mailbox and saves it. During a scene the
/// change is made to a copy, which only serves to show the mail.
fn edit<T>(change: impl FnOnce(&mut MailInbox) -> T) -> Option<T> {
    let dir = ::input::settings_dir()?;
    let char_id = char_id_of(crate::story::current_toon());
    if super::saves_held() {
        let mut copy = MailInbox::load(&dir, &char_id).ok()?;
        return Some(change(&mut copy));
    }
    match mail::edit(&dir, &char_id, change) {
        Ok(out) => Some(out),
        Err(e) => {
            warn!("mail: {char_id}: {e}");
            None
        }
    }
}

/// Shows the number of unread letters on the menu bar.
pub(crate) fn push_count(thread: &HudThread, inbox: &MailInbox) {
    let count = count_args(inbox.unread_count(mail::now_secs()));
    flash_hud::set_answer("getsMailCount", Value::List(count.clone()));
    thread.invoke("toggleMailIndicator", count);
}

/// Whether the mail icon lights up, the unread count, and a second reason to
/// light it, which nothing here has.
fn count_args(unread: usize) -> Vec<Value> {
    vec![
        Value::Bool(unread > 0),
        num(unread as f64),
        Value::Bool(false),
    ]
}

/// `setMailHeaders`' nine values for each letter that has come.
fn header_args(inbox: &MailInbox, now: u64) -> Vec<Value> {
    let letters = inbox.arrived(now);
    let mut args = Vec::with_capacity(letters.len() * 9);
    for msg in letters {
        args.extend([
            num(msg.id as f64),
            num(flags_of(msg)),
            num(msg.age_secs(now) as f64),
            // Letters do not expire (`FLAG_DO_NOT_EXPIRE`), so the window
            // does not read this.
            num(0.0),
            num(msg.attachment_count() as f64),
            num(msg.credits as f64),
            Value::String(msg.sender.clone()),
            Value::String(msg.subject.clone()),
            // Not greyed out.
            Value::Bool(false),
        ]);
    }
    args
}

fn flags_of(msg: &MailMessage) -> u32 {
    let mut flags = FLAG_DO_NOT_EXPIRE | FLAG_NOT_RESPONDABLE;
    if msg.read {
        flags |= FLAG_ALREADY_READ;
    }
    // A letter that carries only credits is marked too.
    if msg.holds_anything() {
        flags |= FLAG_HAS_ATTACHMENTS;
    }
    flags
}

/// The item id of an attachment on the HUD, apart from the bag's ids.
fn attachment_id(letter: u64, slot: usize) -> u32 {
    0x5000_0000 | ((letter as u32 & 0xff_ffff) << 4) | (slot as u32 & 0xf)
}

/// `onChangedPlayerRecievedMailSlots`' values for a slot (from 0). An empty
/// slot has no type.
fn slot_args(slot: usize, item: Option<&ItemEntry>) -> Vec<Value> {
    let number = slot as u8 + 1;
    let Some(item) = item else {
        return vec![num(number), num(f64::NAN)];
    };
    let mut args = item_slot_tuple(number, item).to_vec();
    args[1] = num(ICON_TYPE_MAIL_ITEM);
    args
}

/// Shows a letter's attachments, and empties the other slots.
fn push_slots(thread: &HudThread, ctx: &CommandContext, msg: &MailMessage) {
    for slot in 0..MAX_ATTACHMENTS {
        let item = msg
            .attachments
            .get(slot)
            .filter(|a| a.count > 0)
            .map(|held| {
                let read = ctx
                    .install
                    .as_deref()
                    .zip(ctx.catalog.as_deref())
                    .and_then(|(i, c)| inventory_ui::item_from_record(&i.0, &c.0, &held.record));
                ItemEntry {
                    id: attachment_id(msg.id, slot),
                    stack_count: held.count,
                    ..read.unwrap_or_else(|| ItemEntry {
                        name: held.record.clone(),
                        ..Default::default()
                    })
                }
            });
        if let Some(item) = &item {
            // For its tooltip.
            thread.set_item(item.clone());
        }
        thread.invoke(
            "onChangedPlayerRecievedMailSlots",
            slot_args(slot, item.as_ref()),
        );
    }
}

/// The letters a command names: a number, or a list of them.
fn ids_in(arg: Option<&Value>) -> Vec<u64> {
    match arg {
        Some(Value::List(list)) => list.iter().flat_map(|v| ids_in(Some(v))).collect(),
        Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => vec![*n as u64],
        Some(Value::String(s)) => s.trim().parse().into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Sends every letter's row, when the window is open.
fn push_headers(thread: &HudThread) {
    if let Some(args) = edit(|inbox| header_args(inbox, mail::now_secs())) {
        thread.invoke("setMailHeaders", args);
    }
}

/// Takes what the letters `ids` hold, or only the attachment in `slot`.
fn take(
    o: &Overlay,
    inventory: &mut inventory_ui::PlayerInventory,
    ctx: &CommandContext,
    ids: &[u64],
    slot: Option<usize>,
) {
    if super::saves_held() {
        for &id in ids {
            o.thread.invoke(
                "setAttachmentExtractResponse",
                vec![num(id as f64), num(RESPONSE_SERVER_FAIL)],
            );
        }
        warn_player(o, "You cannot take mail during a conversation or cutscene.");
        return;
    }
    let game = ctx.install.as_deref().zip(ctx.catalog.as_deref());
    let mut unreadable = Vec::new();
    let mut left = 0;
    let mut unsaved = false;
    for &id in ids {
        let bag = inventory.clone();
        let done = edit(|inbox| {
            let taken = inbox.take(id, slot, &mut |record, count| {
                let fitted = game.and_then(|(i, c)| {
                    crate::combat_flash::put_count_in_bag(inventory, &i.0, &c.0, record, count)
                });
                if fitted.is_none() {
                    unreadable.push(record.to_string());
                }
                fitted.unwrap_or(0)
            });
            (taken, inbox.get(id).cloned())
        });
        let Some((taken, Some(msg))) = done else {
            // The letter still holds everything, so the bag must not have
            // it too.
            *inventory = bag;
            unsaved |= done.is_none();
            o.thread.invoke(
                "setAttachmentExtractResponse",
                vec![num(id as f64), num(RESPONSE_SERVER_FAIL)],
            );
            continue;
        };
        left += taken.left;
        if taken.credits > 0 {
            crate::taxi::queue_credits(taken.credits);
        }
        if shown(|s| s.open_letter) == Some(id) {
            push_slots(&o.thread, ctx, &msg);
            o.thread.invoke(
                "updateMailCreditsAfterClaiming",
                vec![num(msg.credits as f64)],
            );
        }
        let result = if taken.left > 0 {
            RESPONSE_ATTACHMENT_FAIL
        } else {
            RESPONSE_SUCCESS
        };
        o.thread.invoke(
            "setAttachmentExtractResponse",
            vec![num(id as f64), num(result)],
        );
    }
    if unsaved {
        warn_player(
            o,
            "Your mail could not be saved, so nothing was taken from the letter.",
        );
    }
    for record in &unreadable {
        warn_player(
            o,
            format!("OpenHero could not read the item {record}. It is still in the letter."),
        );
    }
    if left > 0 && unreadable.is_empty() {
        let text = inventory_ui::inventory_full_text(ctx.install.as_deref().map(|i| &*i.0));
        warn_player(o, text);
    }
}

/// Acts on a command of the mail window. False when it is not one.
pub(super) fn take_command(
    o: &Overlay,
    inventory: &mut inventory_ui::PlayerInventory,
    ctx: &CommandContext,
    name: &str,
    args: &[Value],
) -> bool {
    let letter = ids_in(args.first()).first().copied();
    match name {
        "cmdGetMailHeaders" => {
            shown(|s| s.window = true);
            push_headers(&o.thread);
        }
        // The inbox is tab 0, and the window names it 3 when the player turns
        // back to it. The others are for writing a letter.
        "cmdViewingMailTab" => {
            if matches!(letter, Some(0 | 3)) {
                push_headers(&o.thread);
            }
        }
        "cmdCloseMailBox" => {
            shown(|s| {
                s.window = false;
                s.open_letter = None;
            });
            o.thread
                .invoke("setShowMailWindow", vec![Value::Bool(false)]);
        }
        "cmdOpenMailMessage" => {
            let Some(id) = letter else { return true };
            let opened = edit(|inbox| {
                inbox.mark_read(id);
                inbox.get(id).cloned()
            });
            if let Some(Some(msg)) = opened {
                shown(|s| s.open_letter = Some(id));
                o.thread.invoke(
                    "setMailMessageDetails",
                    vec![
                        num(msg.id as f64),
                        Value::String(msg.body.clone()),
                        num(msg.credits as f64),
                        // Nobody taxes the credits.
                        num(0.0),
                    ],
                );
                push_slots(&o.thread, ctx, &msg);
            }
        }
        "cmdClosedMailMessage" => shown(|s| {
            if letter.is_none() || s.open_letter == letter {
                s.open_letter = None;
            }
        }),
        "cmdDeleteMailMessage" => {
            let Some(id) = letter else { return true };
            let gone = (!super::saves_held())
                .then(|| edit(|inbox| inbox.delete_message(id)))
                .flatten();
            let result = if gone.is_some() {
                RESPONSE_SUCCESS
            } else {
                RESPONSE_SERVER_FAIL
            };
            o.thread
                .invoke("setDeleteMailResponse", vec![num(id as f64), num(result)]);
        }
        "cmdTakeMailAttachment" => {
            let slot = letter.and_then(|n| (n as usize).checked_sub(1));
            if let (Some(slot), Some(id)) = (slot, shown(|s| s.open_letter)) {
                take(o, inventory, ctx, &[id], Some(slot));
            }
        }
        // The button names the filled slots too, which is everything the
        // letter holds.
        "cmdTakeMailCreditsAndItemsAttachments" => {
            take(o, inventory, ctx, &ids_in(args.first()), None);
        }
        "cmdTakeAllAttachments" => take(o, inventory, ctx, &ids_in(args.first()), None),
        "cmdSendPersonalMailMessage" => {
            o.thread.invoke(
                "setCreateMailResponse",
                vec![num(0.0), num(RESPONSE_BAD_NAME)],
            );
        }
        "cmdSendGuildMailMessage" => {
            o.thread.invoke(
                "setCreateMailResponse",
                vec![num(0.0), num(RESPONSE_SERVER_FAIL)],
            );
        }
        // Items cannot be put in a draft, so there is nothing to hand back.
        "cmdComposeMailCancel" => {}
        // Answered at once (`give_answers`).
        "cmdComputeMaxMailableCreditsForTarget" | "cmdGetMailCreditTaxForTarget" => {}
        _ => return false,
    }
    true
}

/// The answers the window reads as it opens.
fn give_answers(unread: usize) {
    flash_hud::set_answers_batch([
        ("getsMailCount".to_string(), Value::List(count_args(unread))),
        (
            "getsMaxMailAttachments".to_string(),
            num(MAX_ATTACHMENTS as f64),
        ),
        // Whether the character is in a guild, and its name.
        (
            "getsPlayerGuildMailInfo".to_string(),
            Value::List(vec![Value::Bool(false), Value::String(String::new())]),
        ),
        // A letter to nobody can carry no credits, and is not taxed.
        (
            "cmdComputeMaxMailableCreditsForTarget".to_string(),
            Value::List(vec![num(0.0)]),
        ),
        ("cmdGetMailCreditTaxForTarget".to_string(), num(0.0)),
    ]);
}

/// What [`Shown::look`] found.
#[derive(Debug, PartialEq, Eq)]
struct Look {
    /// The mailbox has to be read again.
    changed: bool,
    /// The windows show another mailbox and have to close.
    close: bool,
}

impl Shown {
    /// Compares what is shown with the mailbox `now`. A letter whose time has
    /// come by `clock` changes it too.
    fn look(&mut self, now: &(String, u64), clock: u64) -> Look {
        let reload = std::mem::take(&mut self.reload);
        let other = self.mailbox.as_ref().is_some_and(|(id, _)| *id != now.0);
        let came = self.next_arrival.is_some_and(|at| at <= clock);
        let changed = reload || came || self.mailbox.as_ref() != Some(now);
        let close = reload || other;
        if close {
            self.open_letter = None;
            self.window = false;
        }
        if changed {
            self.mailbox = Some(now.clone());
        }
        Look { changed, close }
    }
}

/// Keeps the mail count and the open window in step with the playing
/// character's mailbox. The file is read when it was saved, a save slot
/// replaced it, a letter on its way came or the character changed.
pub(super) fn sync(o: &Overlay) {
    let now = (char_id_of(crate::story::current_toon()), mail::revision());
    let clock = mail::now_secs();
    let (Look { changed, close }, open) = shown(|s| {
        let look = s.look(&now, clock);
        (look, s.window)
    });
    if close {
        // The mail window closes the reading window with it.
        o.thread
            .invoke("setShowMailWindow", vec![Value::Bool(false)]);
    }
    if changed {
        let inbox = edit(|inbox| inbox.clone()).unwrap_or_default();
        shown(|s| {
            s.count = inbox.unread_count(clock);
            s.next_arrival = inbox.next_arrival(clock);
        });
        push_count(&o.thread, &inbox);
        if open {
            let args = header_args(&inbox, clock);
            o.thread.invoke("setMailHeaders", args);
        }
    }
    let due = shown(|s| {
        let due = changed || s.answered.is_none_or(|at| at.elapsed() >= ANSWERS_EVERY);
        if due {
            s.answered = Some(Instant::now());
        }
        due.then_some(s.count)
    });
    if let Some(unread) = due {
        give_answers(unread);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::mail::{LetterTexts, MailAttachment};

    fn inbox() -> MailInbox {
        let mut inbox = MailInbox::default();
        let now = 2_000_000_000;
        inbox.deliver_script_letter("mail.a", LetterTexts::script(None, "mail.a", None), now);
        inbox.hold_items(
            vec![MailAttachment {
                record: "itm.test".into(),
                count: 3,
            }],
            &LetterTexts::lost_items(None),
            now,
        );
        inbox
    }

    #[test]
    fn headers_carry_the_flags_and_the_age_the_window_reads() {
        let mut inbox = inbox();
        inbox.mark_read(1);
        let args = header_args(&inbox, 2_000_000_090);
        assert_eq!(args.len(), 18);
        let number = |i: usize| match args[i] {
            Value::Number(n) => n as u32,
            _ => panic!("value {i} is not a number"),
        };
        // Read, no attachments, 90 seconds old.
        assert_eq!(number(1), 128 + 256 + 16384);
        assert_eq!(number(2), 90);
        assert_eq!(number(4), 0);
        // Unread, one stack.
        assert_eq!(number(10), 8 + 256 + 16384);
        assert_eq!(number(13), 1);
    }

    #[test]
    fn a_letter_on_its_way_is_not_in_the_window() {
        let inbox = inbox();
        assert!(header_args(&inbox, 1_999_999_999).is_empty());
        assert_eq!(header_args(&inbox, 2_000_000_000).len(), 18);
    }

    #[test]
    fn credits_count_as_an_attachment() {
        let mut inbox = inbox();
        inbox.messages[0].credits = 500;
        assert_ne!(flags_of(&inbox.messages[0]) & FLAG_HAS_ATTACHMENTS, 0);
    }

    #[test]
    fn another_mailbox_closes_the_windows_and_is_read() {
        let mut shown = Shown {
            mailbox: Some(("7".into(), 3)),
            count: 0,
            next_arrival: None,
            answered: None,
            open_letter: Some(1),
            window: true,
            reload: false,
        };
        let look = |shown: &mut Shown, id: &str, saves| {
            let Look { changed, close } = shown.look(&(id.to_string(), saves), 100);
            (changed, close)
        };
        assert_eq!(look(&mut shown, "7", 3), (false, false));
        assert_eq!(look(&mut shown, "7", 4), (true, false));
        assert!(shown.window && shown.open_letter.is_some());
        // A letter on its way comes at its time, and the windows stay open.
        shown.next_arrival = Some(101);
        assert_eq!(look(&mut shown, "7", 4), (false, false));
        shown.next_arrival = Some(100);
        assert_eq!(look(&mut shown, "7", 4), (true, false));
        assert!(shown.window);
        shown.next_arrival = None;
        // A save slot was loaded: neither the character nor the save count
        // tells.
        shown.reload = true;
        assert_eq!(look(&mut shown, "7", 4), (true, true));
        assert!(!shown.window && shown.open_letter.is_none());
        assert_eq!(look(&mut shown, "7", 4), (false, false));
        shown.window = true;
        assert_eq!(look(&mut shown, "8", 4), (true, true));
        assert!(!shown.window);
    }

    #[test]
    fn take_all_reads_the_list_of_letters() {
        let list = Value::List(vec![num(3.0), num(7.0)]);
        assert_eq!(ids_in(Some(&list)), [3, 7]);
        assert_eq!(ids_in(Some(&num(4.0))), [4]);
        assert!(ids_in(None).is_empty());
        assert!(ids_in(Some(&num(f64::NAN))).is_empty());
    }

    #[test]
    fn a_slot_has_the_mail_item_type_or_none() {
        let item = ItemEntry {
            id: attachment_id(2, 0),
            name: "Token".into(),
            stack_count: 3,
            ..Default::default()
        };
        let args = slot_args(0, Some(&item));
        assert!(matches!(args[0], Value::Number(1.0)));
        assert!(matches!(args[1], Value::Number(15.0)));
        assert!(matches!(args[5], Value::Number(3.0)));
        let empty = slot_args(7, None);
        assert!(matches!(empty[0], Value::Number(8.0)));
        assert!(matches!(empty[1], Value::Number(n) if n.is_nan()));
    }
}
