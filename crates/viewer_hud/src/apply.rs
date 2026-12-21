//! Per-frame HUD update system applying a `Model` to spawned UI entities.

use bevy::prelude::*;

use crate::model::{CastKind, Kind, Model, Part};
use crate::style::{
    edge, gold, hp_color, set_portrait, slot_background, slot_border, slot_text, slot_tint,
    talk_blue, unmark, wedge_ink, white,
};
use crate::{MENU_PAGE, WHEEL_CHOICES, WHEEL_SIDE, fill, seconds};

/// Draws one frame's model into the entities `spawn` created.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    model: &Model,
    text: &mut Query<(&Part, &mut Text)>,
    node: &mut Query<(&Part, &mut Node)>,
    background: &mut Query<(&Part, &mut BackgroundColor)>,
    border: &mut Query<(&Part, &mut BorderColor)>,
    visibility: &mut Query<(&Part, &mut Visibility)>,
    colour: &mut Query<(&Part, &mut TextColor)>,
    photos: &mut Query<(&Part, &mut ImageNode)>,
    fonts: &mut Query<(&Part, &mut TextFont)>,
) {
    let combat = !model.hide_combat
        && model.talk.is_none()
        && model.menu.is_none()
        && model.picker.is_none()
        && model.creator.is_none();
    let talk = model.talk.as_ref().filter(|_| model.menu.is_none());
    let wheel_choices = talk.map_or(0, |t| t.choices.len());
    let wheel = (1..=WHEEL_CHOICES).contains(&wheel_choices);
    let selected = talk.map_or(usize::MAX, |t| t.selected);
    // The options window's page. The cursor's row decides which rows are on
    // it, and the header above them keeps its place on every page.
    let menu_rows: &[String] = model.menu.as_ref().map_or(&[], |m| m.rows.as_slice());
    let menu_cursor = menu_rows
        .iter()
        .position(|row| row.starts_with('>'))
        .unwrap_or(usize::MAX);
    let page_top = if menu_cursor >= 1 {
        1 + ((menu_cursor - 1) / MENU_PAGE) * MENU_PAGE
    } else {
        1
    };
    for (part, mut v) in visibility.iter_mut() {
        let show = match part.0 {
            Kind::Combat => combat,
            Kind::CutsceneFade => model.fade_alpha > 0.005,
            Kind::Talk => talk.is_some(),
            Kind::TalkSubtitle => talk.is_some_and(|t| !t.line.is_empty() || !t.speaker.is_empty()),
            Kind::TalkWheel => wheel,
            Kind::TalkWheelArt => wheel && wheel_choices <= WHEEL_SIDE,
            Kind::TalkWheelArtSix => wheel && wheel_choices > WHEEL_SIDE,
            Kind::TalkFallback => talk.is_some() && wheel_choices > WHEEL_CHOICES,
            Kind::TalkOption(i) | Kind::TalkNumber(i) => wheel && i < wheel_choices,
            // SWTOR's own revive window shows instead while the Flash HUD
            // is drawing.
            Kind::Defeat => model.defeat.is_some() && !model.hide_combat,
            Kind::Menu => model.menu.is_some(),
            Kind::MenuRowPlate(i) => model
                .menu
                .as_ref()
                .and_then(|m| m.rows.get(i))
                .is_some_and(|row| !unmark(row).trim().is_empty()),
            Kind::MenuRowButton(i) | Kind::MenuRowMark(i) => model
                .menu
                .as_ref()
                .and_then(|m| m.rows.get(i))
                .is_some_and(|row| row.starts_with('>')),
            Kind::MenuRowFrame(i) => i == 0 || (i >= page_top && i < page_top + MENU_PAGE),
            Kind::Picker => model.picker.is_some(),
            Kind::Creator => model.creator.is_some(),
            Kind::PlayerPortrait => combat && model.player_portrait.is_some(),
            Kind::TargetPortrait => model.target.is_some() && model.target_portrait.is_some(),
            Kind::TargetPanel => model.target.is_some(),
            Kind::CastPanel => model.cast.is_some(),
            Kind::TargetCastPanel => model.target.as_ref().is_some_and(|t| t.cast.is_some()),
            Kind::ThreatPanel => !model.threats.is_empty(),
            Kind::LogPanel => !model.log.is_empty(),
            Kind::HelpPanel => combat,
            Kind::InteractPrompt => combat && model.interact.is_some(),
            _ => continue,
        };
        let target_vis = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *v != target_vis {
            *v = target_vis;
        }
    }

    let defeat_visible = model.defeat.is_some() && !model.hide_combat;
    let talk_visible = talk.is_some();
    let menu_visible = model.menu.is_some();
    let picker_visible = model.picker.is_some();
    let creator_visible = model.creator.is_some();

    for (part, mut t) in text.iter_mut() {
        let value = match part.0 {
            Kind::PlayerHpText if combat => format!("You   {}", model.hp_text),
            Kind::PlayerResText if combat => model.resource_text.clone(),
            Kind::PlayerBuffs if combat => model.player_buffs.clone(),
            Kind::TargetName if combat => model.target.as_ref().map_or_else(
                || "No target".to_string(),
                |t| {
                    format!(
                        "{}{}{}{}",
                        t.level
                            .map_or_else(String::new, |level| format!("Lv {level}   ")),
                        t.name,
                        if t.boss_immunity {
                            "   Boss Immunity"
                        } else {
                            ""
                        },
                        if t.locked { "   LOCKED" } else { "" }
                    )
                },
            ),
            Kind::TargetHpText if combat => model
                .target
                .as_ref()
                .map_or_else(String::new, |t| format!("{}   {}", t.hp_text, t.distance)),
            Kind::TargetCastText if combat => model
                .target
                .as_ref()
                .and_then(|t| t.cast.as_ref())
                .map_or_else(String::new, |c| format!("{}   {}", c.name, c.left)),
            Kind::TargetDebuffs if combat => model
                .target
                .as_ref()
                .map_or_else(String::new, |t| t.debuffs.clone()),
            Kind::CastText if combat => model
                .cast
                .as_ref()
                .map_or_else(String::new, |c| format!("{}   {}", c.name, c.left)),
            Kind::SlotKey(i) if combat => model
                .slots
                .get(i)
                .map_or_else(String::new, |s| s.key.clone()),
            Kind::SlotName(i) if combat => model
                .slots
                .get(i)
                .map_or_else(String::new, |s| s.name.clone()),
            Kind::SlotCool(i) if combat => model
                .slots
                .get(i)
                .and_then(|s| s.cooldown)
                .map_or_else(String::new, |(left, _)| seconds(left)),
            Kind::SlotCost(i) if combat => model
                .slots
                .get(i)
                .filter(|s| s.cost > 0)
                .map_or_else(String::new, |s| s.cost.to_string()),
            Kind::StatusText if combat => model.status.join("\n"),
            Kind::HelpText if combat => model.help.clone(),
            Kind::InteractPrompt if combat && model.interact.is_some() => {
                model.interact.clone().unwrap_or_default()
            }
            Kind::ThreatText if combat && !model.threats.is_empty() => model.threats.join("\n"),
            Kind::LogText if combat && !model.log.is_empty() => model.log.join("\n"),
            Kind::TalkSpeaker if talk_visible => model
                .talk
                .as_ref()
                .map_or_else(String::new, |t| t.speaker.clone()),
            Kind::TalkLine if talk_visible => model
                .talk
                .as_ref()
                .map_or_else(String::new, |t| t.line.clone()),
            Kind::TalkOption(i) if wheel && i < wheel_choices => model
                .talk
                .as_ref()
                .and_then(|t| t.choices.get(i))
                .cloned()
                .unwrap_or_default(),
            Kind::TalkNumber(i) if wheel && i < wheel_choices => format!("{}", i + 1),
            Kind::TalkOptions if talk_visible && wheel_choices > WHEEL_CHOICES => {
                model.talk.as_ref().map_or_else(String::new, |t| {
                    t.choices
                        .iter()
                        .enumerate()
                        .map(|(i, c)| format!("{}. {c}", i + 1))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            }
            Kind::TalkHint if talk_visible => model
                .talk
                .as_ref()
                .map_or_else(String::new, |t| t.hint.clone()),
            Kind::MenuRow(i) if menu_visible => model
                .menu
                .as_ref()
                .and_then(|m| m.rows.get(i))
                .map_or_else(String::new, |row| unmark(row)),
            Kind::MenuPage if menu_visible => {
                let total = menu_rows.len().saturating_sub(1);
                if total <= MENU_PAGE {
                    String::new()
                } else {
                    let first = page_top.min(total);
                    let last = (page_top + MENU_PAGE - 1).min(total);
                    format!("rows {first} to {last} of {total}")
                }
            }
            Kind::PickerTitle if picker_visible => model
                .picker
                .as_ref()
                .map_or_else(String::new, |p| p.title.clone()),
            Kind::PickerRow(i) if picker_visible => model
                .picker
                .as_ref()
                .and_then(|p| p.rows.get(i))
                .cloned()
                .unwrap_or_default(),
            Kind::PickerHint if picker_visible => model
                .picker
                .as_ref()
                .map_or_else(String::new, |p| p.hint.clone()),
            Kind::CreatorTitle if creator_visible => model
                .creator
                .as_ref()
                .map_or_else(String::new, |c| c.title.clone()),
            Kind::CreatorRow(i) if creator_visible => model
                .creator
                .as_ref()
                .and_then(|c| c.rows.get(i))
                .cloned()
                .unwrap_or_default(),
            Kind::CreatorNote if creator_visible => model
                .creator
                .as_ref()
                .map_or_else(String::new, |c| c.note.clone()),
            Kind::CreatorHint if creator_visible => model
                .creator
                .as_ref()
                .map_or_else(String::new, |c| c.hint.clone()),
            Kind::DefeatTitle if defeat_visible => model
                .defeat
                .as_ref()
                .map_or_else(String::new, |d| d.title.clone()),
            Kind::DefeatLine if defeat_visible => model
                .defeat
                .as_ref()
                .map_or_else(String::new, |d| d.line.clone()),
            Kind::DefeatHint if defeat_visible => model
                .defeat
                .as_ref()
                .map_or_else(String::new, |d| d.hint.clone()),
            _ => continue,
        };
        if t.0 != value {
            t.0 = value;
        }
    }

    for (part, mut n) in node.iter_mut() {
        // A row that is not on the current page takes no room at all, so the
        // rows under it move up rather than being clipped.
        if let Kind::MenuRowFrame(i) = part.0 {
            let on_page = i == 0 || (i >= page_top && i < page_top + MENU_PAGE);
            let display = if on_page {
                Display::Flex
            } else {
                Display::None
            };
            if n.display != display {
                n.display = display;
            }
            continue;
        }
        // Keep the dialogue wheel low at the bottom of the screen like SWTOR
        // when subtitles sit above it, and lift it above the subtitle strip
        // when the player places subtitles at the bottom.
        if part.0 == Kind::TalkWheel || part.0 == Kind::TalkFallback {
            let target = Val::Px(if model.subtitle.above { 10.0 } else { 96.0 });
            if n.bottom != target {
                n.bottom = target;
            }
            continue;
        }
        // Subtitles sit above the wheel when the player asked for that and
        // there are choices; otherwise cleanly at the bottom.
        if part.0 == Kind::TalkSubtitle {
            let target = Val::Px(if wheel && model.subtitle.above {
                162.0
            } else {
                20.0
            });
            if n.bottom != target {
                n.bottom = target;
            }
            continue;
        }
        let percent = match part.0 {
            Kind::PlayerHpFill => fill(model.hp_percent as f32 / 100.0),
            Kind::PlayerResFill => fill(model.resource_percent as f32 / 100.0),
            Kind::TargetHpFill => {
                fill(model.target.as_ref().map_or(0, |t| t.hp_percent) as f32 / 100.0)
            }
            Kind::CastFill => fill(model.cast.as_ref().map_or(0, |c| c.percent) as f32 / 100.0),
            Kind::TargetCastFill => fill(
                model
                    .target
                    .as_ref()
                    .and_then(|t| t.cast.as_ref())
                    .map_or(0, |c| c.percent) as f32
                    / 100.0,
            ),
            _ => continue,
        };
        let target_w = Val::Percent(percent);
        if n.width != target_w {
            n.width = target_w;
        }
    }

    for (part, mut b) in background.iter_mut() {
        let colour = match part.0 {
            Kind::PlayerHpFill => hp_color(model.hp_percent as f32 / 100.0),
            Kind::PlayerResFill => Color::srgb(0.35, 0.55, 0.9),
            Kind::TargetHpFill => {
                hp_color(model.target.as_ref().map_or(0, |t| t.hp_percent) as f32 / 100.0)
            }
            Kind::CastFill => match model.cast.as_ref().map_or(CastKind::Player, |c| c.kind) {
                CastKind::Player => Color::srgb(0.35, 0.6, 0.95),
                CastKind::Gcd => Color::srgb(0.5, 0.55, 0.62),
                CastKind::Interruptible => Color::srgb(0.68, 0.35, 0.95),
                CastKind::Unavoidable => Color::srgb(0.95, 0.55, 0.2),
            },
            Kind::TargetCastFill => match model
                .target
                .as_ref()
                .and_then(|t| t.cast.as_ref())
                .map_or(CastKind::Unavoidable, |c| c.kind)
            {
                CastKind::Interruptible => Color::srgb(0.68, 0.35, 0.95),
                _ => Color::srgb(0.95, 0.55, 0.2),
            },
            Kind::Slot(i) => model
                .slots
                .get(i)
                .map_or(Color::srgba(0.1, 0.14, 0.2, 0.95), |s| {
                    slot_background(s.state, s.suggested)
                }),
            Kind::CutsceneFade => Color::srgba(0.0, 0.0, 0.0, model.fade_alpha.clamp(0.0, 1.0)),
            Kind::TalkSubtitle => Color::srgba(0.005, 0.01, 0.02, model.subtitle.background),
            Kind::TalkOption(i) => {
                if i == selected {
                    Color::srgba(0.95, 0.8, 0.35, 0.16)
                } else {
                    Color::srgba(0.0, 0.0, 0.0, 0.0)
                }
            }
            _ => continue,
        };
        if b.0 != colour {
            b.0 = colour;
        }
    }

    for (part, mut c) in border.iter_mut() {
        let colour = match part.0 {
            Kind::Slot(i) => model
                .slots
                .get(i)
                .map_or(edge(), |s| slot_border(s.state, s.suggested)),
            Kind::TalkOption(i) if i == selected => gold(),
            Kind::TalkOption(_) => Color::srgba(0.0, 0.0, 0.0, 0.0),
            _ => continue,
        };
        if c.top != colour {
            *c = BorderColor::all(colour);
        }
    }

    for (part, mut photo) in photos.iter_mut() {
        match part.0 {
            Kind::SlotArt(i) => {
                let tint = model
                    .slots
                    .get(i)
                    .map_or(Color::WHITE, |s| slot_tint(s.state, s.suggested));
                if photo.color != tint {
                    photo.color = tint;
                }
            }
            Kind::PlayerPortrait => set_portrait(&mut photo, &model.player_portrait),
            Kind::TargetPortrait => set_portrait(&mut photo, &model.target_portrait),
            _ => {}
        }
    }

    for (part, mut c) in colour.iter_mut() {
        let value = match part.0 {
            Kind::SlotName(i) => model
                .slots
                .get(i)
                .map_or_else(white, |s| slot_text(s.state, s.suggested)),
            Kind::SlotCool(i) => model
                .slots
                .get(i)
                .map_or_else(white, |s| slot_text(s.state, s.suggested)),
            Kind::TalkSpeaker => {
                let [r, g, b] = model.subtitle.speaker_rgb();
                Color::srgb(r, g, b)
            }
            Kind::TalkOption(i) => {
                if i == selected {
                    white()
                } else {
                    talk_blue()
                }
            }
            Kind::TalkNumber(i) => {
                if i == selected {
                    Color::srgb(1.0, 0.94, 0.7)
                } else {
                    wedge_ink()
                }
            }
            Kind::MenuRow(i) => {
                if model
                    .menu
                    .as_ref()
                    .and_then(|m| m.rows.get(i))
                    .is_some_and(|row| row.starts_with('>'))
                {
                    gold()
                } else {
                    white()
                }
            }
            Kind::PickerTitle | Kind::CreatorTitle => gold(),
            Kind::CreatorRow(i) => {
                if model
                    .creator
                    .as_ref()
                    .and_then(|c| c.rows.get(i))
                    .is_some_and(|row| row.starts_with('>'))
                {
                    gold()
                } else {
                    white()
                }
            }
            Kind::PickerRow(i) => {
                if model
                    .picker
                    .as_ref()
                    .and_then(|p| p.rows.get(i))
                    .is_some_and(|row| row.starts_with('>'))
                {
                    gold()
                } else {
                    white()
                }
            }
            _ => continue,
        };
        if c.0 != value {
            c.0 = value;
        }
    }

    for (part, mut font) in fonts.iter_mut() {
        let size = match part.0 {
            Kind::TalkSpeaker => 13.0 * model.subtitle.scale,
            Kind::TalkLine => 17.5 * model.subtitle.scale,
            _ => continue,
        };
        let size = FontSize::Px(size);
        if font.font_size != size {
            font.font_size = size;
        }
    }
}
