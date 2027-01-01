//! Record overlays: `records/*.txt` in a package, field-level edits to the
//! game's named records, applied where a record is read instead of replacing
//! the file it lives in (`docs/MODS.md` §4).
//!
//! Nothing here knows the game's schema. A layer is text; the record reader
//! implements [`Record`], so values land in its own field tree and a path is
//! resolved where the field names are. That keeps the grammar and the layering
//! testable without an install, and field typing with the fields.
//!
//! A `look` line names a file in its package's `looks/`: an appearance record
//! (`docs/MODS.md` §4.5) whose text this crate reads and only
//! `fmt_swtor::appearance` parses, because a slot is the format's business.
//! Each look file also folds into its package's number, so an addon that only
//! restyles a face is an addon like any other.

use crate::overrides::Row;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// One step into a record: a field, or an entry of a list or map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Field(String),
    /// `[0]`: a position in the base record. Moves when a patch inserts.
    Index(usize),
    /// `[zap]`: a list entry's key, or the name a reference resolves to.
    Key(String),
}

/// A field path: names from the record down (`docs/MODS.md` §4.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldPath {
    pub steps: Vec<Step>,
}

impl FieldPath {
    pub fn parse(s: &str) -> Result<FieldPath, String> {
        if s.is_empty() {
            return Err("empty path".into());
        }
        let mut steps = vec![];
        let mut rest = s;
        loop {
            let end = rest.find(['.', '[']).unwrap_or(rest.len());
            let field = &rest[..end];
            let named =
                !field.is_empty() && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !named {
                return Err(format!("`{s}`: expected a field name at `{rest}`"));
            }
            steps.push(Step::Field(field.to_string()));
            let mut tail = &rest[end..];
            while let Some(t) = tail.strip_prefix('[') {
                let close = t.find(']').ok_or_else(|| format!("`{s}`: unclosed `[`"))?;
                let inner = &t[..close];
                if inner.is_empty() {
                    return Err(format!("`{s}`: empty `[]`"));
                }
                steps.push(match inner.parse::<usize>() {
                    Ok(i) => Step::Index(i),
                    Err(_) => Step::Key(inner.to_string()),
                });
                tail = &t[close + 1..];
            }
            match tail.strip_prefix('.') {
                Some(next) if !next.is_empty() => rest = next,
                Some(_) => return Err(format!("`{s}`: trailing `.`")),
                None if tail.is_empty() => return Ok(FieldPath { steps }),
                None => return Err(format!("`{s}`: `{tail}` after a field")),
            }
        }
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, step) in self.steps.iter().enumerate() {
            match step {
                Step::Field(name) => {
                    if i > 0 {
                        f.write_str(".")?;
                    }
                    f.write_str(name)?;
                }
                Step::Index(i) => write!(f, "[{i}]")?,
                Step::Key(k) => write!(f, "[{k}]")?,
            }
        }
        Ok(())
    }
}

/// A value as an overlay writes it. Typed by the field it lands in: an
/// integer sent to a float field is the record reader's decision, not this
/// parser's.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    /// `ref fx.zap`: a name the record reader resolves, so the overlay never
    /// carries an id a patch could renumber.
    Name(String),
    /// `enum Force`: an enum member by name.
    Enum(String),
    List(Vec<Value>),
}

impl Value {
    pub fn parse(s: &str) -> Result<Value, String> {
        let s = s.trim();
        if s.is_empty() {
            return Err("no value".into());
        }
        if s == "ref" || s == "enum" {
            return Err(format!("`{s}`: names nothing"));
        }
        for (prefix, make) in [
            ("ref", Value::Name as fn(String) -> Value),
            ("enum", Value::Enum),
        ] {
            if let Some(rest) = s.strip_prefix(prefix).filter(|r| r.starts_with(' ')) {
                let name = rest.trim();
                return if name.is_empty() {
                    Err(format!("`{s}`: names nothing"))
                } else {
                    Ok(make(name.to_string()))
                };
            }
        }
        if let Some(mut inner) = s.strip_prefix('[') {
            inner = inner
                .strip_suffix(']')
                .ok_or_else(|| format!("`{s}`: unclosed `[`"))?;
            if inner.trim().is_empty() {
                return Ok(Value::List(vec![]));
            }
            return inner
                .split(',')
                .map(Value::parse)
                .collect::<Result<Vec<_>, _>>()
                .map(Value::List);
        }
        if let Some(quoted) = s.strip_prefix('"') {
            let text = quoted
                .strip_suffix('"')
                .ok_or_else(|| format!("`{s}`: unclosed quote"))?;
            return Ok(Value::Str(text.to_string()));
        }
        match s {
            "true" => return Ok(Value::Bool(true)),
            "false" => return Ok(Value::Bool(false)),
            _ => {}
        }
        if let Ok(i) = s.parse::<i64>() {
            return Ok(Value::Int(i));
        }
        if let Ok(f) = s.parse::<f64>() {
            return Ok(Value::Float(f));
        }
        let bare = !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
        if bare {
            return Ok(Value::Str(s.to_string()));
        }
        Err(format!("`{s}` is not a value"))
    }

    /// How the value is written, for a guard's message.
    pub fn show(&self) -> String {
        match self {
            Value::Int(i) => i.to_string(),
            Value::Float(f) => f.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Str(s) => format!("\"{s}\""),
            Value::Name(n) => format!("ref {n}"),
            Value::Enum(e) => format!("enum {e}"),
            Value::List(items) => {
                let shown: Vec<String> = items.iter().map(Value::show).collect();
                format!("[{}]", shown.join(", "))
            }
        }
    }
}

/// What a layer asks for. `unset` never reaches a record: it cancels every
/// earlier write of a path in the plan — a lower addon's as well as its own —
/// so the base shows through (§4.2).
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Set(FieldPath, Value),
    Add(FieldPath, Value),
    Remove(FieldPath, Value),
    Unset(FieldPath),
}

/// A `check` guard: the base value the overlay was written against.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub line: usize,
    pub path: FieldPath,
    pub value: Value,
}

/// One operation, with the line it came from so a report can point at it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub line: usize,
    pub op: Op,
}

/// A `look` line: an appearance record from the package's `looks/`, worn
/// over the record's own appearance before its field edits (`docs/MODS.md`
/// §4.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    /// The package folder the line was read from: its `looks/` sits beside
    /// that `records/`, and two addons may each own a file of the same name.
    pub package: PathBuf,
    pub line: usize,
    /// The file's name inside `looks/`, never a path.
    pub file: String,
}

/// One `records/*.txt` file: one record, its guards, its edits.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub file: PathBuf,
    pub record: String,
    pub checks: Vec<Check>,
    pub ops: Vec<Stmt>,
    /// `look` lines, in the order the file writes them.
    pub looks: Vec<Look>,
    /// `disable`: the record is absent for this addon set.
    pub disabled: bool,
}

impl Layer {
    /// A guardless overlay follows a patch blindly; `tor check` lists it
    /// (`OverlayUnguarded`).
    pub fn guarded(&self) -> bool {
        !self.checks.is_empty()
    }

    /// The first failed guard, with what was written for and what is there.
    fn stale(&self, base: &dyn Record) -> Option<Problem> {
        for check in &self.checks {
            let message = match base.get(&check.path) {
                None => format!("check {}: no field at that path", check.path),
                Some(found) if found != check.value => format!(
                    "check {}: written for {}, found {}",
                    check.path,
                    check.value.show(),
                    found.show()
                ),
                _ => continue,
            };
            return Some(Problem {
                line: check.line,
                message,
            });
        }
        None
    }
}

/// The record fields more than one addon writes, from every layer beside the
/// id of its addon in load order: `(<record> <path>, winner's id, loser's
/// id)`. The last to `set` a path wins, as in [`Plan::build`]. An `add` or a
/// `remove` changes a list beside what others do to it, so it is no conflict.
pub fn overlaps(layers: &[(String, Layer)]) -> Vec<(String, String, String)> {
    let mut writers: std::collections::BTreeMap<String, Vec<&str>> = Default::default();
    for (id, layer) in layers {
        for stmt in &layer.ops {
            let (Op::Set(path, _) | Op::Unset(path)) = &stmt.op else {
                continue;
            };
            let ids = writers
                .entry(format!("{} {path}", layer.record))
                .or_default();
            ids.retain(|i| i != id);
            ids.push(id);
        }
    }
    let mut out = vec![];
    for (target, ids) in writers {
        if let Some((winner, losers)) = ids.split_last() {
            for loser in losers {
                out.push((target.clone(), winner.to_string(), loser.to_string()));
            }
        }
    }
    out
}

/// Something to tell the player, and where: `line` 0 is the whole file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub message: String,
}

/// A file read, whether or not it made a layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub file: PathBuf,
    pub layer: Option<Layer>,
    pub problems: Vec<Problem>,
}

/// Reads one overlay file. A line that cannot be read is reported and
/// skipped: one broken line must not cost the player the addon (§4.3).
pub fn parse(file: &Path, text: &str) -> Parsed {
    let mut problems = vec![];
    let mut record: Option<String> = None;
    let mut checks = vec![];
    let mut ops = vec![];
    let mut looks = vec![];
    let mut disabled = false;
    let mut seen_any = false;
    // `<package>/records/x.txt`: `looks/` is the package's, beside `records/`.
    let package = file
        .parent()
        .and_then(Path::parent)
        .map_or_else(PathBuf::new, Path::to_path_buf);
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let text = strip_comment(raw).trim();
        if text.is_empty() {
            continue;
        }
        let (word, rest) = head(text);
        let (arg, value) = head(rest);
        let mut problem = |message: String| problems.push(Problem { line, message });
        match word {
            "record" => {
                let bad = !arg.contains('.') || arg.split('.').any(str::is_empty);
                if bad {
                    problem(format!("`{arg}` is not a record name (`abl.…`, `npc.…`)"));
                } else if record.is_some() {
                    problem("second `record` line".into());
                } else if seen_any {
                    problem("`record` must be the first line".into());
                } else {
                    record = Some(arg.to_string());
                }
            }
            "check" | "set" | "add" | "remove" => {
                let path = match FieldPath::parse(arg) {
                    Ok(p) => p,
                    Err(e) => {
                        problem(e);
                        continue;
                    }
                };
                let v = match Value::parse(value) {
                    Ok(v) => v,
                    Err(e) => {
                        problem(e);
                        continue;
                    }
                };
                match word {
                    "check" => checks.push(Check {
                        line,
                        path,
                        value: v,
                    }),
                    "set" => ops.push(Stmt {
                        line,
                        op: Op::Set(path, v),
                    }),
                    // `add`/`remove` take a single entry, not a list.
                    "add" | "remove" => {
                        let single = match v {
                            Value::List(mut items) if items.len() == 1 => items.remove(0),
                            v => v,
                        };
                        let op = if word == "add" {
                            Op::Add(path, single)
                        } else {
                            Op::Remove(path, single)
                        };
                        ops.push(Stmt { line, op });
                    }
                    _ => unreachable!(),
                }
            }
            "unset" => match FieldPath::parse(arg) {
                Ok(path) => ops.push(Stmt {
                    line,
                    op: Op::Unset(path),
                }),
                Err(e) => problem(e),
            },
            "look" if value.is_empty() => match look_file(arg) {
                Ok(file) => looks.push(Look {
                    package: package.clone(),
                    line,
                    file,
                }),
                Err(e) => problem(e),
            },
            "look" => problem("`look` takes one file name".into()),
            "disable" if arg.is_empty() => disabled = true,
            other => problem(format!("`{other}` is not an overlay line")),
        }
        seen_any = true;
    }
    if disabled && !(ops.is_empty() && looks.is_empty()) {
        problems.push(Problem {
            line: 0,
            message: "`disable` with edits: a disabled record has no fields to set and no look to \
                      wear"
                .into(),
        });
        ops.clear();
        looks.clear();
    }
    let layer = record.map(|record| Layer {
        file: file.to_path_buf(),
        record,
        checks,
        ops,
        looks,
        disabled,
    });
    if layer.is_none() && problems.is_empty() {
        problems.push(Problem {
            line: 0,
            message: "no `record` line".into(),
        });
    }
    Parsed {
        file: file.to_path_buf(),
        layer,
        problems,
    }
}

/// A `look` line names one file inside the package's own `looks/`: a bare
/// name, not a path, so an addon cannot reach a file outside its own folder.
fn look_file(name: &str) -> Result<String, String> {
    if name.is_empty() {
        return Err("`look` needs the name of a file in `looks/`".into());
    }
    if name.contains(['/', '\\']) || name == "." || name == ".." {
        return Err(format!("`look {name}`: a name in `looks/`, not a path"));
    }
    Ok(name.to_string())
}

/// Every `.txt` directly in a package's `records/`, by file name. Other
/// files are ignored, so a README beside them is not a broken overlay.
pub(crate) fn txt_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")))
        .collect();
    files.sort();
    files
}

/// A package's `records/`, read in one pass: a [`Parsed`] per file, and the
/// rows that fold into its package's number beside its `files/`
/// (`overrides::scan`). An addon that only changes records is then an addon like
/// any other instead of reading as the stock game.
#[derive(Debug, Default)]
pub struct Scan {
    pub files: Vec<Parsed>,
    /// `(hash, size, checksum)` per overlay, keyed by `/records/<name>` so an
    /// overlay and a game file never claim one target. Sorted by name.
    pub rows: Vec<Row>,
}

/// Reads every overlay file in a package's `records/`.
pub fn scan(dir: &Path) -> Scan {
    let mut out = Scan::default();
    for file in txt_files(dir) {
        let text = fs::read_to_string(&file).unwrap_or_default();
        let name = file.file_name().unwrap_or(file.as_os_str());
        out.rows.push((
            crate::hash::file_hash(&format!("/records/{}", name.to_string_lossy())),
            text.len() as u32,
            crate::overrides::fnv32(text.as_bytes()),
        ));
        out.files.push(parse(&file, &text));
    }
    out
}

/// One `looks/*.txt` file: the appearance record's text. This crate holds no
/// schema, so nothing here parses it: `fmt_swtor::appearance::parse` does,
/// where a slot is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookFile {
    /// The file's name inside `looks/`, which is what a `look` line names.
    pub name: String,
    /// The text, or why the file could not be read. A look that cannot be
    /// read has no text at all: an empty one would be a restyle that
    /// silently changes nothing.
    pub text: Result<String, String>,
}

/// A package's `looks/`, read: each file's text, and the rows that fold into
/// its package's number beside its `files/` and `records/`.
#[derive(Debug, Default)]
pub struct LookScan {
    pub files: Vec<LookFile>,
    /// `(hash, size, checksum)` per look, keyed by `/looks/<name>` so a look
    /// and a record overlay never claim one target. Sorted by name.
    pub rows: Vec<Row>,
}

/// Reads every look file in a package's `looks/`, by file name: `.txt` only,
/// for the reason `records/` is. A file that is not readable text is kept
/// with its error, so `tor check` can name it and nothing wears it as an
/// empty restyle.
pub fn looks(dir: &Path) -> LookScan {
    let mut out = LookScan::default();
    for file in txt_files(dir) {
        let text = fs::read_to_string(&file).map_err(|e| e.to_string());
        let name = file.file_name().unwrap_or(file.as_os_str());
        let name = name.to_string_lossy().into_owned();
        // An unreadable look still says a file is there, with no contents to
        // tell apart: the addon differs from one without the file at all.
        let (len, checksum) = match &text {
            Ok(text) => (text.len() as u32, crate::overrides::fnv32(text.as_bytes())),
            Err(_) => (0, crate::overrides::fnv32(&[])),
        };
        out.rows.push((
            crate::hash::file_hash(&format!("/looks/{name}")),
            len,
            checksum,
        ));
        out.files.push(LookFile { name, text });
    }
    out
}

/// Every layer for one record, merged in load order: what the record reader
/// applies. A stale layer contributes nothing; a later `set` replaces an
/// earlier one for the same path; `unset` drops every earlier write of the
/// path, whichever layer made it, so the base comes back.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub record: String,
    pub ops: Vec<Stmt>,
    /// The record's `look` lines, in load order: appearance edits, applied
    /// before `ops`, so an explicit `set` still wins (`docs/MODS.md` §4.5).
    pub looks: Vec<Look>,
    pub disabled: bool,
}

impl Plan {
    pub fn build(record: &str, layers: &[&Layer], base: &dyn Record) -> (Plan, Vec<Problem>) {
        let mut plan = Plan {
            record: record.to_string(),
            ops: vec![],
            looks: vec![],
            disabled: false,
        };
        let mut problems = vec![];
        for layer in layers {
            if layer.record != record {
                continue;
            }
            if let Some(stale) = layer.stale(base) {
                problems.push(stale);
                continue;
            }
            plan.disabled |= layer.disabled;
            plan.looks.extend(layer.looks.iter().cloned());
            for stmt in &layer.ops {
                let path = match &stmt.op {
                    Op::Set(p, _) | Op::Add(p, _) | Op::Remove(p, _) | Op::Unset(p) => p,
                };
                match &stmt.op {
                    Op::Unset(_) => plan.ops.retain(|s| path_of(&s.op) != path),
                    Op::Set(..) => {
                        plan.ops
                            .retain(|s| !matches!(&s.op, Op::Set(p, _) if p == path));
                        plan.ops.push(stmt.clone());
                    }
                    _ => plan.ops.push(stmt.clone()),
                }
            }
        }
        (plan, problems)
    }

    pub fn apply(&self, record: &mut dyn Record) -> Vec<Problem> {
        let mut problems = vec![];
        for stmt in &self.ops {
            let result = match &stmt.op {
                Op::Set(path, v) => record.set(path, v),
                Op::Add(path, v) => record.add(path, v),
                Op::Remove(path, v) => record.remove(path, v),
                Op::Unset(_) => Ok(()),
            };
            if let Err(message) = result {
                problems.push(Problem {
                    line: stmt.line,
                    message,
                });
            }
        }
        problems
    }
}

fn path_of(op: &Op) -> &FieldPath {
    match op {
        Op::Set(p, _) | Op::Add(p, _) | Op::Remove(p, _) | Op::Unset(p) => p,
    }
}

/// A record as an overlay edits it. The GOM's field tree implements this
/// beside the reader that knows which field id a name means; tests use a map.
pub trait Record {
    fn get(&self, path: &FieldPath) -> Option<Value>;
    fn set(&mut self, path: &FieldPath, value: &Value) -> Result<(), String>;
    fn add(&mut self, path: &FieldPath, value: &Value) -> Result<(), String>;
    fn remove(&mut self, path: &FieldPath, value: &Value) -> Result<(), String>;
}

/// The text before a `#`, with quotes respected so a value may hold one.
fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

/// The first word and the rest, with the rest trimmed.
fn head(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], s[i..].trim_start()),
        None => (s, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A record as a flat map of path to value: enough to check the grammar,
    /// the guards and the layering without the game's schema.
    #[derive(Debug, Default, Clone, PartialEq)]
    struct Map(BTreeMap<String, Value>);

    impl Map {
        fn with(rows: &[(&str, Value)]) -> Map {
            Map(rows
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect())
        }
        fn get_str(&self, path: &str) -> Option<&Value> {
            self.0.get(path)
        }
    }

    impl Record for Map {
        fn get(&self, path: &FieldPath) -> Option<Value> {
            self.0.get(&path.to_string()).cloned()
        }
        fn set(&mut self, path: &FieldPath, value: &Value) -> Result<(), String> {
            self.0.insert(path.to_string(), value.clone());
            Ok(())
        }
        fn add(&mut self, path: &FieldPath, value: &Value) -> Result<(), String> {
            match self.0.get_mut(&path.to_string()) {
                Some(Value::List(items)) => {
                    items.push(value.clone());
                    Ok(())
                }
                Some(other) => Err(format!("{path} holds {}, not a list", other.show())),
                None => Err(format!("{path}: no field at that path")),
            }
        }
        fn remove(&mut self, path: &FieldPath, value: &Value) -> Result<(), String> {
            match self.0.get_mut(&path.to_string()) {
                Some(Value::List(items)) => {
                    items.retain(|v| v != value);
                    Ok(())
                }
                Some(_) => Err(format!("{path} is not a list")),
                None => Err(format!("{path}: no field at that path")),
            }
        }
    }

    /// The file `docs/MODS.md` §4.2 shows, verbatim.
    const WORKED: &str = "\
# override/sith-tuning/records/force_lightning.txt
record abl.sith_warrior.force_lightning   # exactly once, the record edited
check ablCooldownMs 15000                 # guard: the value it was written against
set ablCooldownMs 12000                   # replace a field
set ablDamage[0].standardDamageMul 1.15   # a field inside a list entry
add ablEffects ref fx.zap                 # append to a list
remove ablEffects fx.old                  # drop a matching list entry
unset ablTargeting.requiresTarget         # cancel earlier writes: the game's value shows
";

    fn layer(text: &str) -> Layer {
        let parsed = parse(Path::new("records/x.txt"), text);
        assert_eq!(parsed.problems, [], "{text}");
        parsed.layer.unwrap()
    }

    #[test]
    fn the_worked_file_parses() {
        let l = layer(WORKED);
        assert_eq!(l.record, "abl.sith_warrior.force_lightning");
        assert!(l.guarded());
        assert_eq!(l.checks.len(), 1);
        assert_eq!(l.checks[0].path.to_string(), "ablCooldownMs");
        assert_eq!(l.checks[0].value, Value::Int(15000));
        assert_eq!(l.ops.len(), 5);
        assert_eq!(
            l.ops[1].op,
            Op::Set(
                FieldPath::parse("ablDamage[0].standardDamageMul").unwrap(),
                Value::Float(1.15)
            )
        );
        assert_eq!(
            l.ops[2].op,
            Op::Add(
                FieldPath::parse("ablEffects").unwrap(),
                Value::Name("fx.zap".into())
            )
        );
        assert_eq!(
            l.ops[3].op,
            Op::Remove(
                FieldPath::parse("ablEffects").unwrap(),
                Value::Str("fx.old".into())
            )
        );
        assert_eq!(
            l.ops[4].op,
            Op::Unset(FieldPath::parse("ablTargeting.requiresTarget").unwrap())
        );
    }

    #[test]
    fn paths_take_keys_before_indices() {
        let p = FieldPath::parse("nppAppearanceSlotList[head].appAppearanceSlotModelID").unwrap();
        assert_eq!(
            p.steps,
            [
                Step::Field("nppAppearanceSlotList".into()),
                Step::Key("head".into()),
                Step::Field("appAppearanceSlotModelID".into())
            ]
        );
        assert_eq!(
            p.to_string(),
            "nppAppearanceSlotList[head].appAppearanceSlotModelID"
        );
        assert_eq!(
            FieldPath::parse("a[0][1].b").unwrap().to_string(),
            "a[0][1].b"
        );
        for bad in ["", "a..b", "a[", "a[]", "a.", "a b", "a]"] {
            assert!(FieldPath::parse(bad).is_err(), "`{bad}` should not parse");
        }
    }

    #[test]
    fn values_are_typed_by_how_they_are_written() {
        let cases = [
            ("12000", Value::Int(12000)),
            ("-1", Value::Int(-1)),
            ("1.15", Value::Float(1.15)),
            ("true", Value::Bool(true)),
            ("\"Sith Tuning\"", Value::Str("Sith Tuning".into())),
            ("ref fx.zap", Value::Name("fx.zap".into())),
            ("enum Force", Value::Enum("Force".into())),
            (
                "[1, 2, 3]",
                Value::List(vec![Value::Int(1), Value::Int(2), Value::Int(3)]),
            ),
        ];
        for (text, want) in cases {
            let v = Value::parse(text).unwrap();
            assert_eq!(v, want, "{text}");
            assert_eq!(v.show(), text, "showing `{text}`");
        }
        for bad in ["", "ref", "enum ", "\"open", "[1, 2"] {
            assert!(Value::parse(bad).is_err(), "`{bad}` should not parse");
        }
    }

    #[test]
    fn a_bad_line_is_reported_and_the_rest_still_applies() {
        let text = "\
record abl.one
make ablCooldownMs 12000
set ablCooldownMs 12000
set a..b 1
set ablDamage 1.15 extra
set ablRange 0.4
";
        let parsed = parse(Path::new("records/x.txt"), text);
        let problems: Vec<(usize, &str)> = parsed
            .problems
            .iter()
            .map(|p| (p.line, p.message.as_str()))
            .collect();
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(problems[0].0, 2);
        assert_eq!(problems[1].0, 4);
        assert_eq!(problems[2].0, 5);
        let l = parsed.layer.unwrap();
        assert_eq!(l.ops.len(), 2, "the good lines still apply");
    }

    #[test]
    fn a_file_without_one_record_is_not_a_layer() {
        let parsed = parse(Path::new("records/x.txt"), "set a 1\n");
        assert!(parsed.layer.is_none());
        assert_eq!(parsed.problems[0].message, "no `record` line");

        let parsed = parse(Path::new("records/x.txt"), "set a 1\nrecord abl.one\n");
        assert!(parsed.layer.is_none());
        assert!(
            parsed
                .problems
                .iter()
                .any(|p| p.message == "`record` must be the first line")
        );

        let parsed = parse(Path::new("records/x.txt"), "# only a comment\n");
        assert!(parsed.layer.is_none());
        assert_eq!(parsed.problems[0].message, "no `record` line");

        let parsed = parse(
            Path::new("records/x.txt"),
            "record abl.one\nrecord abl.two\n",
        );
        assert_eq!(parsed.layer.unwrap().record, "abl.one");
        assert_eq!(parsed.problems[0].message, "second `record` line");

        let parsed = parse(Path::new("records/x.txt"), "record not-a-name\n");
        assert!(parsed.layer.is_none());
        assert!(parsed.problems[0].message.contains("is not a record name"));
    }

    #[test]
    fn disable_has_no_fields_to_set() {
        let l = layer("record abl.one\ndisable\n");
        assert!(l.disabled);
        let parsed = parse(
            Path::new("records/x.txt"),
            "record abl.one\ndisable\nset a 1\n",
        );
        assert_eq!(
            parsed.problems[0].message,
            "`disable` with edits: a disabled record has no fields to set and no look to wear"
        );
        let l = parsed.layer.unwrap();
        assert!(l.disabled);
        assert!(l.ops.is_empty());
        // A look is an edit too: a disabled record wears nothing.
        let parsed = parse(
            Path::new("records/x.txt"),
            "record npp.one\ndisable\nlook face.txt\n",
        );
        assert!(parsed.problems[0].message.contains("no look to wear"));
        assert!(parsed.layer.unwrap().looks.is_empty());
    }

    #[test]
    fn a_failed_guard_skips_the_whole_file() {
        let base = Map::with(&[("ablCooldownMs", Value::Int(16000))]);
        let l = layer(WORKED);
        let (plan, problems) = Plan::build("abl.sith_warrior.force_lightning", &[&l], &base);
        assert!(
            problems[0]
                .message
                .contains("written for 15000, found 16000")
        );
        assert!(plan.ops.is_empty(), "a stale overlay changes nothing");
        // The same guard against the value it was written for lets it through.
        let base = Map::with(&[
            ("ablCooldownMs", Value::Int(15000)),
            ("ablDamage", Value::List(vec![])),
            ("ablEffects", Value::List(vec![Value::Str("fx.old".into())])),
        ]);
        let (plan, problems) = Plan::build("abl.sith_warrior.force_lightning", &[&l], &base);
        assert_eq!(problems, []);
        // `unset` is merged away: it cancels, it does not travel to the record.
        assert_eq!(plan.ops.len(), 4);
    }

    #[test]
    fn layers_stack_and_unset_goes_back_to_the_base() {
        let base = Map::with(&[("cooldown", Value::Int(15000))]);
        let one = layer("record abl.one\nset cooldown 12000\n");
        let two = layer("record abl.one\nset cooldown 9000\n");
        let (plan, _) = Plan::build("abl.one", &[&one, &two], &base);
        let mut record = base.clone();
        assert_eq!(plan.apply(&mut record), []);
        assert_eq!(record.get_str("cooldown"), Some(&Value::Int(9000)));

        // `unset` in the last layer cancels the lower addon's write too: the
        // path goes back to the base, not to the earlier addon.
        let three = layer("record abl.one\nunset cooldown\n");
        let (plan, _) = Plan::build("abl.one", &[&one, &two, &three], &base);
        assert!(plan.ops.is_empty());
        let mut record = base.clone();
        plan.apply(&mut record);
        assert_eq!(record.get_str("cooldown"), Some(&Value::Int(15000)));
    }

    #[test]
    fn list_edits_append_and_drop_one_entry() {
        let base = Map::with(&[(
            "effects",
            Value::List(vec![
                Value::Str("fx.old".into()),
                Value::Name("fx.keep".into()),
            ]),
        )]);
        let l = layer("record abl.one\nadd effects ref fx.zap\nremove effects fx.old\n");
        let (plan, problems) = Plan::build("abl.one", &[&l], &base);
        assert_eq!(problems, []);
        let mut record = base.clone();
        assert_eq!(plan.apply(&mut record), []);
        assert_eq!(
            record.get_str("effects"),
            Some(&Value::List(vec![
                Value::Name("fx.keep".into()),
                Value::Name("fx.zap".into())
            ]))
        );
        // A list op on a field that isn't there is reported, not fatal.
        let l = layer("record abl.one\nadd missing 1\n");
        let (plan, _) = Plan::build("abl.one", &[&l], &base);
        let mut record = base.clone();
        let problems = plan.apply(&mut record);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, 2);
        assert!(problems[0].message.contains("no field"));
    }

    #[test]
    fn a_packages_overlays_fold_into_one_number() {
        let d = crate::tests::tempdir::Dir::new();
        let dir = d.0.join("records");
        let number = |dir: &Path| {
            let rows = scan(dir).rows;
            (!rows.is_empty()).then(|| crate::overrides::fold(&rows))
        };
        assert_eq!(number(&dir), None, "no records folder: no number");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(number(&dir), None, "an empty one is no number either");
        std::fs::write(dir.join("notes.md"), "not an overlay").unwrap();
        assert_eq!(number(&dir), None, "only .txt is an overlay");
        std::fs::write(dir.join("a.txt"), "record abl.a\nset cooldown 1\n").unwrap();
        let one = number(&dir).unwrap();
        // Another overlay file is another addon.
        std::fs::write(dir.join("b.txt"), "record abl.b\n").unwrap();
        let two = number(&dir).unwrap();
        assert_ne!(one, two);
        // The same file name with another value is another addon too.
        std::fs::write(dir.join("b.txt"), "record abl.b\nset cooldown 2\n").unwrap();
        assert_ne!(two, number(&dir).unwrap());
        // Written back as it was, the number comes back.
        std::fs::write(dir.join("b.txt"), "record abl.b\n").unwrap();
        assert_eq!(number(&dir), Some(two));
    }

    #[test]
    fn a_package_is_scanned_for_txt_only() {
        let d = crate::tests::tempdir::Dir::new();
        let dir = d.0.join("records");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.txt"), "record abl.b\nset cooldown 1\n").unwrap();
        std::fs::write(dir.join("a.txt"), "record abl.a\n").unwrap();
        std::fs::write(dir.join("notes.md"), "not an overlay").unwrap();
        let found = scan(&dir).files;
        let records: Vec<&str> = found
            .iter()
            .filter_map(|p| p.layer.as_ref().map(|l| l.record.as_str()))
            .collect();
        assert_eq!(records, ["abl.a", "abl.b"], "by file name, txt only");
    }

    #[test]
    fn a_look_line_names_one_file_in_the_packages_looks() {
        let l = layer("record npp.one\nlook jaesadark.txt\nlook hair.txt\n");
        assert_eq!(
            l.looks,
            [
                Look {
                    package: PathBuf::new(),
                    line: 2,
                    file: "jaesadark.txt".into(),
                },
                Look {
                    package: PathBuf::new(),
                    line: 3,
                    file: "hair.txt".into(),
                },
            ]
        );
        // The package is the folder the `records/` file was read from.
        let parsed = parse(
            Path::new("/mods/pkg/records/x.txt"),
            "record npp.one\nlook face.txt\n",
        );
        assert_eq!(
            parsed.layer.unwrap().looks[0].package,
            PathBuf::from("/mods/pkg")
        );
        // A path would reach outside the package: only a name is a look.
        for (text, want) in [
            ("look ../outside.txt\n", "not a path"),
            ("look looks/x.txt\n", "not a path"),
            ("look\n", "needs the name"),
            ("look a.txt b.txt\n", "one file name"),
        ] {
            let parsed = parse(
                Path::new("records/x.txt"),
                &format!("record npp.one\n{text}"),
            );
            assert_eq!(parsed.problems[0].line, 2, "{text}");
            assert!(
                parsed.problems[0].message.contains(want),
                "{text}: {}",
                parsed.problems[0].message
            );
            assert!(parsed.layer.unwrap().looks.is_empty(), "{text}");
        }
    }

    #[test]
    fn look_lines_merge_in_load_order_with_their_own_package() {
        let base = Map::default();
        let one = layer("record npp.one\nlook face.txt\n");
        let two = parse(
            Path::new("/mods/two/records/x.txt"),
            "record npp.one\nlook hair.txt\n",
        )
        .layer
        .unwrap();
        let other = layer("record npp.two\nlook eyes.txt\n");
        let (plan, problems) = Plan::build("npp.one", &[&one, &other, &two], &base);
        assert_eq!(problems, []);
        let looks: Vec<(&str, &str)> = plan
            .looks
            .iter()
            .map(|l| (l.package.to_str().unwrap(), l.file.as_str()))
            .collect();
        assert_eq!(looks, [("", "face.txt"), ("/mods/two", "hair.txt")]);
        // A guard that fails takes the file's looks with it.
        let guarded = layer("record npp.one\ncheck cooldown 15000\nlook face.txt\n");
        let (plan, problems) = Plan::build("npp.one", &[&guarded], &base);
        assert_eq!(problems.len(), 1);
        assert!(plan.looks.is_empty());
    }

    #[test]
    fn a_packages_looks_are_scanned_for_txt_only() {
        let d = crate::tests::tempdir::Dir::new();
        let dir = d.0.join("looks");
        assert!(looks(&dir).files.is_empty(), "no folder: no looks");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.txt"), "body bfn\nslot head 1 -\n").unwrap();
        std::fs::write(dir.join("a.txt"), "body bfn\n").unwrap();
        std::fs::write(dir.join("notes.md"), "not a look").unwrap();
        let found = looks(&dir);
        let names: Vec<&str> = found.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "b.txt"], "by file name, txt only");
        assert_eq!(
            found.files[1].text.as_deref(),
            Ok("body bfn\nslot head 1 -\n")
        );
        // A look's text is what its package's number is keyed by.
        let one = crate::overrides::fold(&found.rows);
        std::fs::write(dir.join("b.txt"), "body bfn\nslot head 2 -\n").unwrap();
        assert_ne!(one, crate::overrides::fold(&looks(&dir).rows));
        // A look never claims a record's row: the folders are named apart.
        let records = d.0.join("records");
        std::fs::create_dir_all(&records).unwrap();
        std::fs::write(records.join("a.txt"), "record abl.a\n").unwrap();
        assert_ne!(scan(&records).rows, looks(&dir).rows);
        // A file that is not text is named as unreadable, not read as empty.
        std::fs::write(dir.join("c.txt"), [0xff, 0xfe]).unwrap();
        let found = looks(&dir);
        assert_eq!(found.files[2].name, "c.txt");
        assert!(found.files[2].text.is_err(), "{:?}", found.files[2].text);
    }
}
