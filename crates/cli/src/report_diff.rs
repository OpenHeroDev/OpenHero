//! `tor diff <old.json> <new.json>`: two saved reports of `tor quest --check
//! --json` or `tor planet --json`, compared row by row.
//!
//! A difference has one of two causes: OpenHero reads the game differently, or
//! SWTOR's own files changed. Each report carries a fingerprint of the game's
//! archives, and each row one of the game's own record and the area it is in.
//!
//! - When both reports were made from the same game files, nothing can be
//!   SWTOR's doing. Whatever got worse broke, and whatever got better was fixed.
//! - When the game files differ, a row that appeared, disappeared, or whose
//!   record or area changed is SWTOR's change, and says so if it is now worse.
//!   A row whose record and area are the same and that got worse still counts
//!   as broken.
//!
//! Two cases can fall on the wrong side when the game files differ. A patch
//! hides a fault of ours when it changes a record that we then fail to read.
//! And a patch that changes only a spawner's, a conversation's or a script's
//! record makes a task that needs it look broken, because the fingerprints do
//! not cover those. Running the old build on the new game files and comparing
//! that report with the new build's settles both, because the files are then
//! the same.

use std::collections::{BTreeMap, BTreeSet};

use crate::reachability::{SCHEMA, State};

/// A JSON value. The workspace's JSON crate is not one of this program's
/// dependencies, and the reports need no more than this.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn text(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Json::Text(s)) => Some(s),
            _ => None,
        }
    }

    fn number(&self, key: &str) -> Option<f64> {
        match self.get(key) {
            Some(Json::Number(n)) => Some(*n),
            _ => None,
        }
    }

    fn texts(&self, key: &str) -> BTreeSet<String> {
        match self.get(key) {
            Some(Json::List(items)) => items
                .iter()
                .filter_map(|i| match i {
                    Json::Text(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => BTreeSet::new(),
        }
    }
}

/// How deep lists and objects may lie in each other. The reports use five.
const MAX_DEPTH: usize = 32;

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn fail<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at byte {}", self.at))
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
    }

    fn take(&mut self, wanted: u8) -> Result<(), String> {
        self.space();
        if self.peek() == Some(wanted) {
            self.at += 1;
            Ok(())
        } else {
            self.fail(&format!("expected '{}'", wanted as char))
        }
    }

    fn word(&mut self, word: &str, value: Json) -> Result<Json, String> {
        if self.text[self.at..].starts_with(word) {
            self.at += word.len();
            Ok(value)
        } else {
            self.fail("unknown word")
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return self.fail("nested too deeply");
        }
        self.space();
        match self.peek() {
            Some(b'{') => {
                self.at += 1;
                let mut fields = vec![];
                self.space();
                if self.peek() == Some(b'}') {
                    self.at += 1;
                    return Ok(Json::Object(fields));
                }
                loop {
                    self.space();
                    let key = self.string()?;
                    self.take(b':')?;
                    fields.push((key, self.value(depth + 1)?));
                    self.space();
                    if self.peek() != Some(b',') {
                        break;
                    }
                    self.at += 1;
                }
                self.take(b'}')?;
                Ok(Json::Object(fields))
            }
            Some(b'[') => {
                self.at += 1;
                let mut items = vec![];
                self.space();
                if self.peek() == Some(b']') {
                    self.at += 1;
                    return Ok(Json::List(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.space();
                    if self.peek() != Some(b',') {
                        break;
                    }
                    self.at += 1;
                }
                self.take(b']')?;
                Ok(Json::List(items))
            }
            Some(b'"') => Ok(Json::Text(self.string()?)),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => {
                let from = self.at;
                while matches!(
                    self.peek(),
                    Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                ) {
                    self.at += 1;
                }
                match self.text[from..self.at].parse() {
                    Ok(number) => Ok(Json::Number(number)),
                    Err(_) => self.fail("bad number"),
                }
            }
            _ => self.fail("expected a value"),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.take(b'"')?;
        let mut out = String::new();
        loop {
            let Some(c) = self.text[self.at..].chars().next() else {
                return self.fail("a string does not end");
            };
            self.at += c.len_utf8();
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let escape = self.peek();
                    self.at += 1;
                    match escape {
                        Some(b'n') => out.push('\n'),
                        Some(b'r') => out.push('\r'),
                        Some(b't') => out.push('\t'),
                        Some(b'b') => out.push('\u{8}'),
                        Some(b'f') => out.push('\u{c}'),
                        Some(c @ (b'"' | b'\\' | b'/')) => out.push(c as char),
                        Some(b'u') => {
                            let code = self
                                .text
                                .get(self.at..self.at + 4)
                                .and_then(|hex| u32::from_str_radix(hex, 16).ok());
                            let Some(code) = code else {
                                return self.fail("bad escape");
                            };
                            self.at += 4;
                            // The reports escape only control characters this
                            // way, so half of a pair never comes up.
                            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        _ => {
                            self.at -= 1;
                            return self.fail("bad escape");
                        }
                    }
                }
                c => out.push(c),
            }
        }
    }
}

fn read_json(text: &str) -> Result<Json, String> {
    let mut reader = Reader { text, at: 0 };
    let value = reader.value(0)?;
    reader.space();
    if reader.at < text.len() {
        return reader.fail("more text after the report");
    }
    Ok(value)
}

/// One row of a saved report.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    data: String,
    area: Option<String>,
    state: State,
    how: BTreeSet<String>,
    problems: BTreeSet<String>,
    unknown: BTreeSet<String>,
}

/// A saved report.
#[derive(Debug, Clone, PartialEq)]
struct Saved {
    kind: String,
    planet: Option<String>,
    game: String,
    addons: String,
    lang: String,
    unreadable: usize,
    rows: BTreeMap<String, Row>,
}

fn read_report(text: &str) -> Result<Saved, String> {
    let json = read_json(text)?;
    let word = |key: &str| {
        json.text(key)
            .map(str::to_string)
            .ok_or_else(|| format!("not a saved report: it has no \"{key}\""))
    };
    let kind = word("report")?;
    let schema = json.number("schema").unwrap_or(0.0) as i64;
    if schema != SCHEMA {
        return Err(format!(
            "the report is of version {schema}, and this program compares version {SCHEMA}; make it again"
        ));
    }
    let Some(Json::List(items)) = json.get("items") else {
        return Err("not a saved report: it has no \"items\"".into());
    };
    let mut rows = BTreeMap::new();
    for item in items {
        let (Some(id), Some(data), Some(state)) = (
            item.text("id"),
            item.text("data"),
            item.text("state").and_then(State::parse),
        ) else {
            return Err("a row of the report has no id, data or state".into());
        };
        rows.insert(
            id.to_string(),
            Row {
                data: data.to_string(),
                area: item.text("area").map(str::to_string),
                state,
                how: item.texts("how"),
                problems: item.texts("problems"),
                unknown: item.texts("unknown"),
            },
        );
    }
    Ok(Saved {
        kind,
        planet: json.text("planet").map(str::to_string),
        game: word("game")?,
        addons: word("addons")?,
        lang: word("lang")?,
        unreadable: json.number("unreadable").unwrap_or(0.0) as usize,
        rows,
    })
}

/// What two reports differ in. Each line names a row and what became of it.
#[derive(Debug, Default, PartialEq)]
struct Diff {
    broke: Vec<String>,
    fixed: Vec<String>,
    /// SWTOR's own changes.
    game: Vec<String>,
    /// Rows that could not be checked before and turn out to be missing.
    learned: Vec<String>,
    /// What makes the comparison less sure.
    warnings: Vec<String>,
}

fn joined(set: impl IntoIterator<Item = String>) -> String {
    set.into_iter().collect::<Vec<_>>().join("; ")
}

/// How a row in both reports moved: what it lost and what it gained.
struct Moved {
    worse: Option<String>,
    better: Option<String>,
    learned: Option<String>,
}

fn moved(old: &Row, new: &Row) -> Moved {
    let less = |a: &BTreeSet<String>, b: &BTreeSet<String>| -> Vec<String> {
        a.difference(b).cloned().collect()
    };
    let mark = |mark: &str, list: Vec<String>| -> Vec<String> {
        list.into_iter().map(|l| format!("{mark}{l}")).collect()
    };
    let states =
        (old.state != new.state).then(|| format!("{} -> {}", old.state.word(), new.state.word()));
    let line = |parts: Vec<String>| joined(states.iter().cloned().chain(parts));

    // It was never known to work, so finding it missing is news, not a fault.
    if old.state == State::Unchecked && new.state == State::Missing {
        return Moved {
            worse: None,
            better: None,
            learned: Some(line(less(&new.problems, &old.problems))),
        };
    }
    let new_problems = less(&new.problems, &old.problems);
    let lost_ways = less(&old.how, &new.how);
    let gone_problems = less(&old.problems, &new.problems);
    let new_ways = less(&new.how, &old.how);
    let worse = new.state < old.state
        || (new.state == old.state && !(new_problems.is_empty() && lost_ways.is_empty()));
    let better = new.state > old.state
        || (new.state == old.state && !(gone_problems.is_empty() && new_ways.is_empty()));
    Moved {
        worse: worse.then(|| {
            let mut parts = new_problems;
            if new.state == State::Unchecked {
                parts.extend(mark("not checked: ", less(&new.unknown, &old.unknown)));
            }
            parts.extend(mark("no longer found: ", lost_ways));
            line(parts)
        }),
        better: better.then(|| {
            let mut parts = mark("no longer a problem: ", gone_problems);
            parts.extend(mark("now found: ", new_ways));
            line(parts)
        }),
        learned: None,
    }
}

/// Compares two reports of the same kind.
fn compare(old: &Saved, new: &Saved) -> Result<Diff, String> {
    if (&old.kind, &old.planet) != (&new.kind, &new.planet) {
        let name = |s: &Saved| match &s.planet {
            Some(planet) => format!("{} of {planet}", s.kind),
            None => s.kind.clone(),
        };
        return Err(format!(
            "the reports are of different things: {} and {}",
            name(old),
            name(new)
        ));
    }
    let mut out = Diff::default();
    let patched = old.game != new.game;
    if old.addons != new.addons {
        out.warnings.push(
            "The two reports were made with different addons, and an addon can change any row."
                .into(),
        );
    }
    if old.lang != new.lang {
        out.warnings.push(format!(
            "The two reports are of different languages ({} and {}), so voices are not comparable.",
            old.lang, new.lang
        ));
    }
    if new.unreadable > old.unreadable {
        out.broke.push(format!(
            "{} mission records cannot be read, up from {}",
            new.unreadable, old.unreadable
        ));
    } else if new.unreadable < old.unreadable {
        out.fixed.push(format!(
            "{} mission records cannot be read, down from {}",
            new.unreadable, old.unreadable
        ));
    }

    let area_data = |saved: &Saved, row: &Row| -> Option<String> {
        let area = saved.rows.get(row.area.as_deref()?)?;
        Some(area.data.clone())
    };
    let ids: BTreeSet<&String> = old.rows.keys().chain(new.rows.keys()).collect();
    for id in ids {
        match (old.rows.get(id), new.rows.get(id)) {
            (Some(before), Some(after)) => {
                let theirs = patched
                    && (before.data != after.data
                        || before.area != after.area
                        || area_data(old, before) != area_data(new, after));
                let m = moved(before, after);
                if theirs {
                    let mut parts = vec![];
                    if let Some(worse) = m.worse {
                        parts.push(format!("now worse: {worse}"));
                    }
                    if let Some(better) = m.better {
                        parts.push(format!("now better: {better}"));
                    }
                    if let Some(learned) = m.learned {
                        parts.push(format!("now known: {learned}"));
                    }
                    // A changed area alone, with every row in it as before,
                    // is told by the area's own row.
                    if before.data != after.data || !parts.is_empty() {
                        parts.insert(0, "changed".into());
                        out.game.push(format!("{id}  {}", parts.join("; ")));
                    }
                    continue;
                }
                if let Some(worse) = m.worse {
                    out.broke.push(format!("{id}  {worse}"));
                }
                if let Some(better) = m.better {
                    out.fixed.push(format!("{id}  {better}"));
                }
                if let Some(learned) = m.learned {
                    out.learned.push(format!("{id}  {learned}"));
                }
            }
            (Some(_), None) if patched => out.game.push(format!("{id}  removed")),
            (None, Some(row)) if patched => {
                out.game.push(format!("{id}  added, {}", row.state.word()));
            }
            (Some(row), None) if row.state >= State::Gap => {
                out.broke.push(format!("{id}  no longer in the report"));
            }
            (None, Some(row)) if row.state >= State::Gap => {
                out.fixed.push(format!("{id}  now in the report"));
            }
            (None, Some(row)) => {
                out.learned
                    .push(format!("{id}  now in the report, {}", row.state.word()));
            }
            (Some(_), None) | (None, None) => {}
        }
    }
    Ok(out)
}

impl Diff {
    fn lines(&self, patched: bool, limit: usize) -> Vec<String> {
        let mut out = vec![if patched {
            "The game's files differ between the two reports.".to_string()
        } else {
            "Both reports were made from the same game files, so no difference is SWTOR's."
                .to_string()
        }];
        out.extend(self.warnings.iter().cloned());
        for (heading, rows) in [
            ("broke", &self.broke),
            ("fixed", &self.fixed),
            ("changed by SWTOR", &self.game),
            ("now known to be missing, not checked before", &self.learned),
        ] {
            out.push(format!("{heading}: {}", rows.len()));
            out.extend(rows.iter().take(limit).map(|r| format!("  {r}")));
            if rows.len() > limit {
                out.push(format!(
                    "  {} more are not shown (--limit n)",
                    rows.len() - limit
                ));
            }
        }
        out
    }

    /// The exit code: 1 when something broke and the caller asked for it.
    fn code(&self, fail_when_broken: bool) -> i32 {
        i32::from(fail_when_broken && !self.broke.is_empty())
    }
}

/// Compares two saved reports, prints the result, and exits with its code. A
/// report that cannot be read or compared exits with 2.
pub fn show(old: &str, new: &str, fail_when_broken: bool, limit: usize) {
    let read = |path: &str| {
        std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| read_report(&text))
            .map_err(|e| format!("{path}: {e}"))
    };
    let result = read(old)
        .and_then(|old| Ok((old, read(new)?)))
        .and_then(|(old, new)| Ok((compare(&old, &new)?, old.game != new.game)));
    match result {
        Ok((diff, patched)) => {
            for line in diff.lines(patched, limit) {
                println!("{line}");
            }
            std::process::exit(diff.code(fail_when_broken));
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reachability::Item;

    fn row(id: &str, data: u64, state: State, problems: &[&str]) -> Item {
        let mut item = Item::new(id.into(), data);
        item.state = state;
        item.problems = problems.iter().map(|p| p.to_string()).collect();
        item
    }

    /// A report as `tor planet` writes it, read back.
    fn saved(game: &str, items: &[Item]) -> Saved {
        let items: Vec<String> = items.iter().map(Item::json).collect();
        read_report(&format!(
            "{{\"report\":\"planet\",\"schema\":{SCHEMA},\"planet\":\"tython\",\"game\":\"{game}\",\"addons\":\"0\",\"lang\":\"en-us\",\"unreadable\":0,\"items\":[{}]}}",
            items.join(",\n")
        ))
        .expect("the report reads")
    }

    #[test]
    fn json_reads_back_what_the_reports_write() {
        let text = r#"{"a":[1,-2.5,true,false,null,"x\"\\\nA"],"b":{},"c":[]}"#;
        let json = read_json(text).expect("reads");
        assert_eq!(
            json.get("a"),
            Some(&Json::List(vec![
                Json::Number(1.0),
                Json::Number(-2.5),
                Json::Bool(true),
                Json::Bool(false),
                Json::Null,
                Json::Text("x\"\\\nA".into()),
            ]))
        );
        assert_eq!(json.get("b"), Some(&Json::Object(vec![])));
        for bad in [
            "",
            "{",
            "[1",
            "[1,]",
            "\"a",
            "{\"a\" 1}",
            "[] []",
            "\"\\u00",
        ] {
            assert!(read_json(bad).is_err(), "{bad}");
        }
        assert!(read_json(&"[".repeat(1000)).is_err());
    }

    #[test]
    fn the_same_game_files_leave_only_broken_and_fixed() {
        let old = saved(
            "g1",
            &[
                row("task:a", 1, State::Ok, &[]),
                row("task:b", 2, State::Missing, &["target is not placed"]),
                row("task:c", 3, State::Ok, &[]),
                row("task:same", 4, State::Gap, &["voice missing: x"]),
            ],
        );
        let new = saved(
            "g1",
            &[
                row("task:a", 1, State::Missing, &["target has no record"]),
                row("task:b", 2, State::Ok, &[]),
                row("task:same", 4, State::Gap, &["voice missing: x"]),
            ],
        );
        let diff = compare(&old, &new).expect("compares");
        assert_eq!(
            diff.broke,
            [
                "task:a  ok -> missing; target has no record",
                "task:c  no longer in the report"
            ]
        );
        assert_eq!(
            diff.fixed,
            ["task:b  missing -> ok; no longer a problem: target is not placed"]
        );
        assert!(diff.game.is_empty() && diff.learned.is_empty());
    }

    #[test]
    fn a_patch_owns_rows_it_added_removed_or_changed() {
        let old = saved(
            "g1",
            &[
                row("task:changed", 1, State::Ok, &[]),
                row("task:gone", 2, State::Ok, &[]),
                row("task:untouched", 3, State::Ok, &[]),
            ],
        );
        let new = saved(
            "g2",
            &[
                row("task:changed", 9, State::Missing, &["target has no record"]),
                row("task:new", 4, State::Ok, &[]),
                row("task:untouched", 3, State::Gap, &["voice missing: x"]),
            ],
        );
        let diff = compare(&old, &new).expect("compares");
        assert_eq!(
            diff.game,
            [
                "task:changed  changed; now worse: ok -> missing; target has no record",
                "task:gone  removed",
                "task:new  added, ok"
            ]
        );
        assert_eq!(diff.broke, ["task:untouched  ok -> gap; voice missing: x"]);
    }

    #[test]
    fn a_changed_area_explains_a_task_in_it() {
        let report = |game: &str, area: u64, state: State, problems: &[&str]| {
            let mut task = row("task:a", 1, state, problems);
            task.area = Some("area:7".into());
            saved(game, &[row("area:7", area, State::Ok, &[]), task])
        };
        let old = report("g1", 1, State::Ok, &[]);
        let gone = ["target is not placed"];
        let moved = compare(&old, &report("g2", 2, State::Missing, &gone)).expect("compares");
        assert!(moved.broke.is_empty());
        assert_eq!(moved.game.len(), 2, "{:?}", moved.game);
        let same = compare(&old, &report("g2", 1, State::Missing, &gone)).expect("compares");
        assert_eq!(same.broke.len(), 1);
        assert!(same.game.is_empty());
    }

    #[test]
    fn a_way_that_is_no_longer_found_broke() {
        let mut before = row("creature:7:guard", 1, State::Ok, &[]);
        before.how.insert("talks: cnv.guard".into());
        let after = row("creature:7:guard", 1, State::Ok, &[]);
        let diff = compare(&saved("g1", &[before]), &saved("g1", &[after])).expect("compares");
        assert_eq!(
            diff.broke,
            ["creature:7:guard  no longer found: talks: cnv.guard"]
        );
    }

    #[test]
    fn a_row_first_checked_now_did_not_break() {
        let old = saved("g1", &[row("task:a", 1, State::Unchecked, &[])]);
        let new = saved("g1", &[row("task:a", 1, State::Missing, &["gone"])]);
        let diff = compare(&old, &new).expect("compares");
        assert!(diff.broke.is_empty() && diff.fixed.is_empty());
        assert_eq!(diff.learned, ["task:a  unchecked -> missing; gone"]);
        // The other way round, a check that worked no longer does.
        let back = compare(
            &saved("g1", &[row("task:a", 1, State::Ok, &[])]),
            &saved("g1", &[row("task:a", 1, State::Unchecked, &[])]),
        )
        .expect("compares");
        assert_eq!(back.broke.len(), 1);
    }

    #[test]
    fn records_that_stop_reading_broke_even_after_a_patch() {
        let old = saved("g1", &[]);
        let mut new = saved("g2", &[]);
        new.unreadable = 3;
        assert_eq!(compare(&old, &new).expect("compares").broke.len(), 1);
    }

    #[test]
    fn only_something_broken_fails_and_only_when_asked() {
        let ok = saved("g1", &[row("task:a", 1, State::Ok, &[])]);
        let bad = saved("g1", &[row("task:a", 1, State::Missing, &["gone"])]);
        let patched = saved("g2", &[row("task:a", 2, State::Missing, &["gone"])]);
        let code = |old: &Saved, new: &Saved, fail| compare(old, new).expect("compares").code(fail);
        assert_eq!(code(&ok, &bad, true), 1);
        assert_eq!(code(&ok, &bad, false), 0);
        assert_eq!(code(&bad, &ok, true), 0);
        assert_eq!(code(&ok, &ok, true), 0);
        assert_eq!(code(&ok, &patched, true), 0);
    }

    #[test]
    fn reports_of_different_things_are_refused() {
        let old = saved("g1", &[]);
        let mut new = saved("g1", &[]);
        new.planet = Some("hutta".into());
        assert!(compare(&old, &new).is_err());
        assert!(read_report("{\"report\":\"planet\",\"schema\":999,\"items\":[]}").is_err());
        assert!(read_report("{}").is_err());
    }

    #[test]
    fn different_addons_and_languages_are_warned_of() {
        let old = saved("g1", &[]);
        let mut new = saved("g1", &[]);
        new.addons = "1".into();
        new.lang = "fr-fr".into();
        assert_eq!(compare(&old, &new).expect("compares").warnings.len(), 2);
    }
}
