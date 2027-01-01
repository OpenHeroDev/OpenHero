//! The galaxy map's words and text colours, from the game's own tables.

use flash_hud::game::GameData;

/// Declares every line the window shows, with its table and its number.
macro_rules! lines {
    ($($(#[$doc:meta])* $name:ident = $table:literal, $id:literal;)*) => {
        /// One line of the window's text.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Line {
            $($(#[$doc])* $name,)*
        }

        impl Line {
            const ALL: &'static [(Line, &'static str, u32)] = &[
                $((Line::$name, $table, $id),)*
            ];
        }
    };
}

lines! {
    /// The range of levels. It takes the lowest and the highest level.
    Levels = "galaxymap", 301;
    ControlledBy = "galaxymap", 302;
    TravelNow = "galaxymap", 303;
    /// It takes the names of the two ends of the trip.
    FromTo = "galaxymap", 304;
    AtThisPlace = "galaxymap", 307;
    CannotAfford = "galaxymap", 308;
    ExitMap = "galaxymap", 309;
    GalaxyView = "galaxymap", 311;
    Space = "galaxymap", 316;
    /// One level. It takes the level.
    Level = "galaxymap", 317;
    BuyShipPerk = "galaxymap", 321;
    TrackedMissions = "galaxymap", 322;
    PartyMembers = "galaxymap", 323;
    Prohibited = "galaxymap", 324;
    CurrentLocation = "galaxymap", 325;
    Details = "galaxymap", 337;
    AnyLevel = "galaxymap", 338;
    /// It takes the region's name.
    Region = "galaxymap", 339;
    OpenWorldMap = "map", 1039;
    PersonalEncounter = "map", 6163;
    SharedEncounter = "map", 6164;
    EncounterType = "map", 6165;
    Codex = "missionlog", 36;
    /// It takes the time.
    TimeRemaining = "missionlog", 336;
    Events = "collection", 333;
    /// It takes days, hours, minutes and seconds.
    Timer = "tooltips", 748;
}

/// Declares every colour the window's code sets, with its name in the game's
/// colour table and the value that stands in when the table lacks it.
macro_rules! colours {
    ($($field:ident = $name:literal, $fallback:literal;)*) => {
        /// The text colours that the window sets itself. The movies hold the
        /// other ones.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) struct Colours {
            $(pub(crate) $field: [u8; 3],)*
        }

        impl Default for Colours {
            fn default() -> Self {
                Self { $($field: rgb($fallback),)* }
            }
        }

        impl Colours {
            /// Reads the colours from a flat list of a name, its colour, the
            /// next name and so on.
            fn read(table: &[String]) -> Self {
                let find = |name: &str| {
                    table
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .find(|pair| pair[0] == name)
                        .and_then(|pair| u32::from_str_radix(pair[1].trim(), 16).ok())
                };
                Self { $($field: rgb(find($name).unwrap_or($fallback)),)* }
            }
        }
    };
}

colours! {
    label = "clr.font.cyan_extremely_light", 0xb2eaff;
    republic = "clr.font.lightside", 0x00a2ff;
    empire = "clr.font.alert_light", 0xff4e4e;
    zakuul = "clr.font.amber", 0xefbc55;
    contested = "clr.font.chat.channel.whisper", 0xa59ff3;
    credits = "clr.font.easy", 0x63f578;
    credits_short = "clr.font.alert_light", 0xff4e4e;
    tooltip_shadow = "clr.font.grey_dark", 0x222222;
}

const fn rgb(value: u32) -> [u8; 3] {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8]
}

/// Every text of the window in the player's language, and its colours.
#[derive(Debug, Clone)]
pub(crate) struct MapStrings {
    /// In the order of [`Line::ALL`], which is also the order of [`Line`].
    lines: Vec<String>,
    pub(crate) colours: Colours,
}

impl MapStrings {
    pub(crate) fn read(game: &GameData) -> Self {
        let lines = Line::ALL
            .iter()
            .map(|(_, table, id)| {
                game.string(table, *id).unwrap_or_else(|| {
                    bevy::log::warn!("galaxy map: the game has no string {id} in {table}");
                    String::new()
                })
            })
            .collect();
        Self {
            lines,
            colours: Colours::read(game.colour_table_slice()),
        }
    }

    pub(super) fn get(&self, line: Line) -> &str {
        &self.lines[line as usize]
    }

    /// The line with `values` in the places of its tokens.
    pub(super) fn with(&self, line: Line, values: &[&str]) -> String {
        fill_tokens(self.get(line), values)
    }

    /// The largest unit of a length of time, such as `20m`.
    pub(super) fn timer(&self, seconds: u64) -> String {
        self.time_in_units(seconds, 1)
    }

    /// The time in a tooltip, which has a second unit in the last ten minutes.
    pub(super) fn tooltip_timer(&self, seconds: u64) -> String {
        self.time_in_units(seconds, if seconds < 601 { 2 } else { 1 })
    }

    /// The largest `count` units of a time that are not zero.
    fn time_in_units(&self, seconds: u64, count: usize) -> String {
        let units = [
            seconds / 86_400,
            seconds / 3_600 % 24,
            seconds / 60 % 60,
            seconds % 60,
        ];
        let mut left = count;
        let shown = units.map(|n| {
            let show = n > 0 && left > 0;
            left -= usize::from(show);
            if show { n.to_string() } else { "0".into() }
        });
        let shown: [&str; 4] = std::array::from_fn(|i| shown[i].as_str());
        // The units that are not shown leave their spaces behind.
        self.with(Line::Timer, &shown).trim().to_string()
    }

    /// The English texts, for tests that run without the game.
    #[cfg(test)]
    pub(super) fn english() -> Self {
        let text = |line: Line| match line {
            Line::Levels => "Levels: <<1>>-<<2>>",
            Line::ControlledBy => "Controlled By:",
            Line::TravelNow => "TRAVEL NOW",
            Line::FromTo => "<<1>> to <<2>>",
            Line::AtThisPlace => "Current Location",
            Line::CannotAfford => "Can not afford travel",
            Line::ExitMap => "EXIT MAP",
            Line::GalaxyView => "GALAXY VIEW",
            Line::Space => "Space",
            Line::Level => "Level <<1>>",
            Line::BuyShipPerk => "Purchase the Legacy Perk",
            Line::TrackedMissions => "TRACKED MISSIONS:",
            Line::PartyMembers => "PARTY MEMBERS:",
            Line::Prohibited => "Traveling directly to this location is prohibited.",
            Line::CurrentLocation => "CURRENT LOCATION:",
            Line::Details => "DETAILS",
            Line::AnyLevel => "Level: Any",
            Line::Region => "Region: <<1>>",
            Line::OpenWorldMap => "Open the World Map.",
            Line::PersonalEncounter => "Personal Encounter",
            Line::SharedEncounter => "Shared Encounter",
            Line::EncounterType => "Type: ",
            Line::Codex => "CODEX",
            Line::TimeRemaining => "Time Remaining: <<1>>",
            Line::Events => "Events",
            Line::Timer => "<<1[/$dd/$dd]>> <<2[/$dh/$dh]>> <<3[/$dm/$dm]>> <<4[/$ds/$ds]>>",
        };
        Self {
            lines: Line::ALL
                .iter()
                .map(|(line, ..)| text(*line).to_string())
                .collect(),
            colours: Colours::default(),
        }
    }
}

/// Puts `values` in the places of the tokens `<<1>>`, `<<2>>` and so on.
///
/// A token such as `<<1[none/one/many]>>` picks its form by its number, and
/// `$d` in the form stands for the number.
fn fill_tokens(text: &str, values: &[&str]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<<") {
        let Some(length) = rest[start..].find(">>") else {
            break;
        };
        out.push_str(&rest[..start]);
        let token = &rest[start + 2..start + length];
        rest = &rest[start + length + 2..];
        let digits = token
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(token.len());
        let value = token[..digits]
            .parse::<usize>()
            .ok()
            .and_then(|n| values.get(n.checked_sub(1)?))
            .copied()
            .unwrap_or_default();
        let forms = token[digits..]
            .strip_prefix('[')
            .and_then(|forms| forms.strip_suffix(']'));
        match forms {
            Some(forms) => {
                let form = match value.parse::<u64>() {
                    Ok(0) => 0,
                    Ok(1) => 1,
                    _ => 2,
                };
                let form = forms
                    .split('/')
                    .nth(form)
                    .or_else(|| forms.split('/').next_back())
                    .unwrap_or_default();
                out.push_str(&form.replace("$d", value));
            }
            None => out.push_str(value),
        }
    }
    out.push_str(rest);
    out
}

/// A whole number with a comma after every three digits.
pub(super) fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_stands_at_its_own_number() {
        for (i, (line, ..)) in Line::ALL.iter().enumerate() {
            assert_eq!(*line as usize, i);
        }
    }

    #[test]
    fn tokens_take_their_values() {
        let strings = MapStrings::english();
        assert_eq!(strings.with(Line::Levels, &["1", "10"]), "Levels: 1-10");
        assert_eq!(
            strings.with(Line::FromTo, &["Hoth", "Ilum"]),
            "Hoth to Ilum"
        );
        assert_eq!(strings.with(Line::TimeRemaining, &[""]), "Time Remaining: ");
        assert_eq!(fill_tokens("open << token", &["x"]), "open << token");
    }

    #[test]
    fn a_timer_shows_only_its_largest_unit() {
        let strings = MapStrings::english();
        assert_eq!(strings.timer(1_200), "20m");
        assert_eq!(strings.timer(3_661), "1h");
        assert_eq!(strings.timer(2 * 86_400 + 5), "2d");
        assert_eq!(strings.timer(9), "9s");
        assert_eq!(strings.tooltip_timer(125), "2m 5s");
        assert_eq!(strings.tooltip_timer(1_205), "20m");
        assert_eq!(strings.timer(0), "");
    }

    #[test]
    fn prices_have_commas() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_652), "1,652");
        assert_eq!(grouped(1_000_000), "1,000,000");
    }

    #[test]
    fn colours_come_from_the_games_table() {
        let table: Vec<String> = ["clr.font.amber", "010203"].map(String::from).to_vec();
        let colours = Colours::read(&table);
        assert_eq!(colours.zakuul, [1, 2, 3]);
        assert_eq!(colours.republic, [0, 0xa2, 0xff]);
    }

    #[test]
    fn the_live_game_has_every_line() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping the galaxy map's strings: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open the SWTOR install");
        let strings = MapStrings::read(&GameData::new(install));
        for (line, table, id) in Line::ALL {
            assert!(!strings.get(*line).is_empty(), "{table} {id}");
        }
        assert_eq!(strings.timer(1_200), "20m");
    }
}
