//! Which mission script commands OpenHero carries out.
//!
//! This is the one list of them. The viewer runs the commands in
//! `viewer_area` (`hydra_runner.rs` and `hydra/commands.rs`), and applies the
//! queued ones in `viewer_combat` (`script_requests.rs`) and in the HUD. The
//! `tor` command cannot depend on those crates, so it reads this list to say
//! which missions use a command that does nothing yet.
//!
//! Whoever adds a handler, or makes a handler take full effect, changes the
//! command's row here in the same commit. A test below reads the viewer's
//! source and fails when a command has a handler and no row, or a row and no
//! handler. It cannot tell whether a handler takes effect, so `LogOnly` and
//! `Working` have to be kept right by hand.

/// How far OpenHero carries a script command out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Support {
    /// Nothing recognises the command.
    NoHandler,
    /// The command is recognised, but only a message or a note nothing reads
    /// comes of it. The player's game does not change as the script asks.
    LogOnly,
    /// The command changes the game.
    Working,
}

impl Support {
    /// The word a report prints.
    pub fn word(self) -> &'static str {
        match self {
            Support::NoHandler => "no handler",
            Support::LogOnly => "log only",
            Support::Working => "working",
        }
    }
}

use Support::{LogOnly, Working};

/// Every command the viewer recognises, in lower case. A command that is not
/// here has no handler.
pub const COMMANDS: &[(&str, Support)] = &[
    // Timing, control flow and variables.
    ("wait", Working),
    ("set callback timer", Working),
    ("clear all callback timers", Working),
    ("clear actions", Working),
    ("start phase timed run", Working),
    ("execute hydra script", Working),
    ("set target", Working),
    ("set quest state", Working),
    ("=", Working),
    ("+=", Working),
    ("-=", Working),
    ("+", Working),
    ("-", Working),
    ("set counter", Working),
    ("add counter", Working),
    ("wait for owner", Working),
    // Missions.
    ("set quest granted", Working),
    ("set quest failed", Working),
    ("set quest removed", Working),
    ("give items", Working),
    ("take items", Working),
    ("give quest item", Working),
    ("take quest item", Working),
    ("roll loot package", Working),
    ("send mail", Working),
    ("achievement event", LogOnly),
    ("unlock additional advanced class", Working),
    // Conversations and messages.
    ("play conversation", Working),
    ("play ambush conversation", Working),
    ("play transmission", Working),
    ("broadcast string", Working),
    ("broadcast string from player", Working),
    ("debug broadcast string", Working),
    // Who and what is in the world.
    ("set active", Working),
    ("activate", Working),
    ("spawn", Working),
    ("deactivate", Working),
    ("despawn", Working),
    ("set active and owned", Working),
    ("set visible", Working),
    ("set state", Working),
    ("set dynamic placeable state", Working),
    ("transition to state", Working),
    ("set dyn piece visible", Working),
    ("set dyn piece invisible", Working),
    ("reset encounter", Working),
    ("reset placeable", Working),
    ("deactivate dispensed encounter", Working),
    ("set attack wave", Working),
    ("set faction", Working),
    ("set owner", Working),
    ("force leash", Working),
    ("start dynamic world event", Working),
    ("stop dynamic world event", Working),
    // Fighting and moving.
    ("use ability", Working),
    ("execute ability", Working),
    ("area cast", Working),
    ("use walk path", Working),
    ("pause walk path", Working),
    ("resume walk path", Working),
    ("clear walk path", Working),
    // A character that can fight does not go to its move point yet.
    ("use move point", Working),
    ("walk to", Working),
    ("run to", Working),
    ("set facing", Working),
    // Travel. The explored notes are kept, and nothing reads them back.
    ("teleport to", Working),
    ("move to checkpoint", Working),
    ("travel to", Working),
    ("travel to via path", Working),
    ("forbid quick travel", Working),
    ("show taxi ui", Working),
    ("discover bindpoint", Working),
    ("bind to mapnote", Working),
    ("force bind to mapnote", Working),
    ("jump to medcenter", Working),
    ("unlock taxi destination", Working),
    ("lock taxi destination", Working),
    ("set area explored", LogOnly),
    ("set area unexplored", LogOnly),
    ("take taxi route", Working),
    ("queue taxi route", Working),
    ("set medcenter enable", Working),
    ("toggle exhaustion volume", Working),
    ("disable wnkavator", Working),
    // Codex and titles.
    ("grant codex", Working),
    ("grant title", LogOnly),
    // Companions, styles and unlocks. The last three are saved, and nothing
    // reads them yet.
    ("contact revive", Working),
    ("contact grant reaction", Working),
    ("prime quest state", Working),
    ("fail absent owners", Working),
    ("stop dynamic world events from group", Working),
    ("set discipline", Working),
    ("mirror advanced class", Working),
    ("reload ability packages", Working),
    ("boost to max level", Working),
    ("grant collection unlock", LogOnly),
    ("grant mount", LogOnly),
    ("grant player flair", LogOnly),
    // Sound.
    ("play sfx", Working),
    ("play sfx from camera", Working),
    ("start looping sound", Working),
    ("stop looping sound", Working),
    ("play music", Working),
    ("play bark", Working),
    ("play ambient", Working),
    ("play ambient cc", Working),
    // Effects, animation and the screen.
    ("play vfx", Working),
    ("play targeted vfx", Working),
    ("stop character vfx", Working),
    ("play animation", Working),
    ("play class animation", Working),
    ("play weapontype animation", Working),
    ("queue animation", Working),
    ("play appearance", Working),
    ("pop weapon out", Working),
    ("pop weapon in", Working),
    ("morph apply", LogOnly),
    ("morph remove", LogOnly),
    ("remove active morph", LogOnly),
    ("play camera shake", Working),
    ("fade to black", Working),
    ("fade from black", Working),
    ("fade to color", Working),
    ("fade from color", Working),
    ("override fade timeout", Working),
    ("fade to overlay", Working),
    ("fade from overlay", Working),
    // Windows.
    ("show gui dialog", Working),
    ("open gui", Working),
    ("show tutorial", Working),
    ("show ability tutorial notification", Working),
    ("show credits", Working),
    ("show gui info popup", Working),
    ("set game option", LogOnly),
    // Companions and contacts.
    ("set all companions status to hidden", Working),
    ("contact transition", Working),
    ("grant companion", Working),
    ("summon companion", Working),
    ("dismiss companion", Working),
    ("dismiss_companion", Working),
    ("delete companion", Working),
    ("contact add", Working),
    ("contact add at status", Working),
    ("contact set status", Working),
    ("contact summon", Working),
    ("contact summon active", Working),
    ("contact modify influence", Working),
    ("contact set influence level", Working),
    ("contact set role", Working),
    // Space combat has no mode of its own yet.
    ("space combat vo line", LogOnly),
    ("space combat change spacedust", LogOnly),
    ("space combat encounter", LogOnly),
];

/// How far OpenHero carries out `command`, as a script names it.
pub fn support(command: &str) -> Support {
    let command = command.trim();
    COMMANDS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(command))
        .map_or(Support::NoHandler, |(_, support)| *support)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn a_command_is_found_whatever_its_case_and_an_unknown_one_has_no_handler() {
        assert_eq!(support("Set Quest State"), Support::Working);
        assert_eq!(support(" Set Area Explored "), Support::LogOnly);
        assert_eq!(support("End Warzone"), Support::NoHandler);
    }

    #[test]
    fn every_row_is_lower_case_and_listed_once() {
        let mut seen = BTreeSet::new();
        for (name, _) in COMMANDS {
            assert_eq!(*name, name.trim().to_ascii_lowercase());
            assert!(seen.insert(*name), "{name} is listed twice");
        }
    }

    /// The names a `match` arm line tests: `"a" | "b" => …`, or one line of
    /// an arm written over several.
    fn arm_names(line: &str) -> Vec<String> {
        let mut rest = line.trim().trim_start_matches('|').trim_start();
        let mut names = vec![];
        while let Some(tail) = rest.strip_prefix('"') {
            let Some((name, after)) = tail.split_once('"') else {
                return vec![];
            };
            names.push(name.to_string());
            rest = after.trim_start();
            if rest.is_empty() || rest.starts_with("=>") {
                return names;
            }
            let Some(next) = rest.strip_prefix('|') else {
                return vec![];
            };
            rest = next.trim_start();
        }
        vec![]
    }

    #[test]
    fn arm_lines_give_their_names_and_other_strings_give_none() {
        assert_eq!(arm_names(r#""a" | "b" => {"#), ["a", "b"]);
        assert_eq!(arm_names(r#"| "contact add""#), ["contact add"]);
        assert!(arm_names(r#""no script {name}","#).is_empty());
        assert!(arm_names("let x = 1;").is_empty());
    }

    #[test]
    fn the_list_and_the_viewers_handlers_name_the_same_commands() {
        let viewer = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../viewer_area/src");
        let mut handled = BTreeSet::new();
        for (file, from, to) in [
            (
                "hydra_runner.rs",
                "match name.as_str() {",
                "commands::dispatch_command(",
            ),
            ("hydra/commands.rs", "match name_lower {", "_ => false,"),
        ] {
            let Ok(text) = std::fs::read_to_string(viewer.join(file)) else {
                return; // The crate was built away from the workspace.
            };
            let body = text
                .split_once(from)
                .and_then(|(_, tail)| tail.split_once(to))
                .map(|(body, _)| body)
                .unwrap_or_else(|| panic!("{file} no longer has `{from}` before `{to}`"));
            handled.extend(body.lines().flat_map(arm_names));
        }
        let listed: BTreeSet<String> = COMMANDS.iter().map(|(n, _)| n.to_string()).collect();
        let no_row: Vec<_> = handled.difference(&listed).collect();
        let no_handler: Vec<_> = listed.difference(&handled).collect();
        assert!(
            no_row.is_empty() && no_handler.is_empty(),
            "handled without a row: {no_row:?}; listed without a handler: {no_handler:?}"
        );
    }
}
