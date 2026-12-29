//! `tor`: the install, read without a window. `hash`, `ls`, `extract` and
//! `check` work on the archives themselves; then there is a report per
//! reader — area, lighting, materials, occlusion, spawners, arena, walk,
//! terrain, outfit, palette, ability, combat, conversation, face — so each
//! guess is settled on the game's own files before the viewer draws it.
//! `tor --help` lists every command, and `tor <command> --help` prints that
//! command's line alone.
//! The viewer is its own binary (`openhero`, crate `viewer`).

mod areas;
mod arena;
mod cloth;
mod companion_outfit;
mod companion_sim;
mod content;
mod coverage;
mod face;
mod faction_trace;
mod json;
mod lamps;
mod lights;
mod occlusion;
mod outfit;
mod palette;
mod phase_trace;
mod planet;
mod probe;
mod reachability;
mod report_diff;
mod saber;
mod skin;
mod spawners;
mod story;
mod terrain;
mod walk;
mod water;

use std::path::PathBuf;
use tor_vfs::{Install, hash};

/// The commands and the shape of their arguments: `tor --help` prints it on
/// stdout, a bad command line on stderr.
fn usage_text() -> &'static str {
    "usage:\n  tor hash <path>\n  tor ls [glob-substring] [--names dict.txt]\n  tor extract <path|hash> [--out dir] (copies one file out, for inspection only)\n  tor check                         (every archive table read; patch, version, addon and format-change report)\n  tor addon                         (every addon in the override folder, and whether it is on)\n  tor addon on|off <id>             (turns one on or off, for the game too; saved in OpenHero's settings folder)\n  tor saber                         (the lightsaber parts there are, and who made them)\n  tor saber random <character> [--double] [--seed n] (builds a character, by the folder name in saves, a lightsaber from random parts)\n  tor saber off <character>         (that character carries the game's own saber again)\n  tor gom [name-prefix] [--show name|id] [--all] [--find number] (game objects by name; decodes and checks their fields)\n  tor area <area id>                (an area's rooms, assets and placed instances)\n  tor areas [--all] [--names dict.txt] (every area the install holds, by folder id and the name its data carries, which is the viewer's picker; --all also names the listed ones this install lacks)\n  tor areas --levels                (the highest level a character fights at in each area, and the areas with no limit)\n  tor lights <area id> [--json]     (what the area's files carry for lighting: its settings text, its rooms' properties, its models' texture coordinate sets and the material inputs not read yet)\n  tor lights --areas [--names dict.txt] [--json] (the same across every area the install names, each finding once with the areas it appears in; reads model material names only)\n  tor water <area id>               (every water body its rooms place, with each property by the game's name for it; no window)\n  tor lamps <area id>               (the lights its rooms place: each one's colour, strength, ramp and falloff, and where it hangs; no window)\n  tor materials <area id> [--json] [--budget Mtexels] (its models' materials and maps, priced at the viewer's caps; no window)\n  tor occlusion <area id> [--eye x,y,z] [--look x,y,z] [--fov deg] [--sweep [--step deg]] [--json] (what one frame would hide, which structures cover it and what the pass costs, or a sweep round and up and down; no window)\n  tor spawners <area id> [--json]   (every spawner its rooms place, the record each names, and its anchor)\n  tor arena <area id> [--json]      (where the player enters, and the enemies its spawners post: each spawner, its npc record and anchor, with what could not be read)\n  tor walk <area id> [--steps n] [--heading deg] [--stride m] [--json] (the capsule walks from the arrival point; where it ends up; no window)\n  tor terrain <area id> [--tiles] [--json] (the area's heightmap tiles decoded and placed: samples, triangles, heights and world box; no window)\n  tor coverage <area id> [--json]   (which spawners wear a head, link to a conversation and are voiced)\n  tor outfit <npc.…|npp.…> [--json] (the whole look a record assembles to: each slot's mesh and material from its own art/dynamic index; no window)\n  tor creator [--body bfn] [--species Chiss] (what the character creator offers each body type and species: heads, colours, hair and face paint per part, and the undersuit; no window)\n  tor palette <mat name|path>       (a recolourable material's palette numbers, mask and resulting hue; no window)\n  tor palette --area <area id> [--all] (every recolourable material the area places, one line each; --all to dump each)\n  tor palette --areas [--all] [--names dict.txt] (every named area in the install, and the materials that raise a doubt)\n  tor dds <path>                    (a texture's size, format and whether the reader decodes it)\n  tor ui [hash] [--json] [--sheet file.ppm] [--numbered] [--tile n] [--columns n] [--skip n] [--limit n] [--check] (the interface's own pictures from the main_gfx archives, by hash, or drawn into one contact sheet so a person can name them; --check reads data/ui/pictures.txt against the install; no window)\n  tor gfx [hash|name] [--json] [--images] [--layout] [--link] [--check] (the interface's Scaleform movies from the main_gfx archives: each one's own name, its stage, and the pictures it asks the player for, found by hash or by a part of its name; --images lists every picture once with its size and how many movies ask for it, --layout prints where each movie puts each cut of a picture on its stage and the exported symbol that paints each region, --link joins a picture name to the archive picture when only one picture has the size the movie declares, --check reads every movie and reports the ones that would not read; no window)\n  tor envmats <area id> [--areas]   (the environment blends an area names, in the order its settings count them, with each one's two textures and numbers; no window)\n  tor ability <abl.…|short name|id> [--json] [--actions] [--fields] (one ability's cooldown, costs, range, animation and damage, from your install; --actions prints every effect action's type and parameters, --fields the record's own fields, id by id)\n  tor loadout <class[.advanced]|npc.…|apc.…|apn.…> [--all] [--sim [--discipline key]] (the abilities a player class or an NPC fights with (a class alone gets its first advanced class, and `jedi_knight.sentinel` picks one), from its ability package: each one's learned level, priority, range, cooldown and damage; --all also lists the ones that do not strike; --sim prints the bar the viewer builds from it, with each ability's damage at the practice level; --discipline picks one of the class's disciplines, defense for the Knight and plasmatech for the Trooper by default; no window)\n  tor combat [<abl.…|short name|id>] [--level n] [--bonus n] [--json] [--definition] (the install's standard damage and healing tables, the key each attacker reads and the alacrity tiers; with an ability, its range and every table key at the level it trains at, so a tooltip settles the key; --definition prints the sim::AbilityDef built from it)\n  tor companions [--json] [--check] [--lang en-us] [--character <save>] (every companion row, the origin class that owns it, the contact it appears under and its on-screen name; --check reports what did not resolve; --character prints saved companion state beside the roster)
  tor companion --sim [--role tank|dps|heal] [--stance follow|active|passive] [--rank n] [--ticks n] (runs a scripted encounter and prints CompanionBrain decisions)
  tor companion --outfit <spec> [--equip slot=item] [--lang en-us] [--json] (prints a companion's equipment container, slots, equipped items, and appearance resolution)\n  tor clips [--folder humanoid/bmanew] [--weapon saber] [--list text] (which of one animation folder's clips plays each movement and combat role, stance by stance, which roles have none, and the death clips; --list prints every clip whose name holds the text; no window)\n  tor plays <abl.…|short name|id> [--weapon Saber] (what its effect scripts make the caster and the target play: each action, the script trigger that starts it, and the clip, network state or request the humanoid action table gives it; no window)\n  tor motions [--json] [--all] (every animation your install's abilities name, the abilities that play it and the motion bound to it)\n  tor clip <clip.jba|hash|find:name> [--skeleton <skeleton.gr2|hash>] [--json] [--names dict.txt] (a clip's length and rate, how many of the humanoid skeleton's bones it drives, and whether its last frame comes back to its first; no window)\n  tor probe [<area id>] [--preset data/demo/ship.txt] [--cnv <name>] [--out dir] [--names dict.txt] (a session's headless checks in one go: the area, its lighting, materials, an occlusion sweep, the walk, its spawners and coverage, its palette, and the preset's conversation, head and whole look; each report written to <dir>, with the clips the demo will play and its command in index.json; no window)\n  tor cnv <cnv name | --check> [--text] [--step n | --at value] (a conversation's nodes, links and camera instructions; its lines with --text)\n  tor face <npc.… | head.gr2 | actor.fxa | bundle.tor[:/path/inside.gr2]> [--actor body|.fxa|bundle.tor:/path] [--json] (a head's fc_* bones and the actor's bones it lacks; loose files need no install)\n  tor skin <npc.… | head.gr2> [--json] (a head's vertices mapped onto the body skeleton: the joints they use, the bones it lacks, and the rest pose drawn back; no window)\n  tor cloth <model.gr2> [--skeleton <skeleton.gr2>] [--seconds n] (the particle bones a hair or skirt moves on: their rest places against the mesh, the bone each hangs from, and a short simulation; no window)\n  tor quest <qst.…|id>             (a mission: its title, level, flags and credits, then every step's tasks with their line, count, tick records and log key; no window)\n  tor quest --list [text] [--limit n] (missions whose name or title holds the text; every one when none is given)\n  tor quest --tick <npc.…|plc.…|id> (each mission task a kill or an interaction with that record ticks)\n  tor quest --check [--lang en-us] [--limit n] [--json] (whether each mission can be finished: every task whose target, conversation, voice, script or reward cannot be found, with the reason, and those that could not be checked; the eight starting class stories and both first flashpoints are always listed; reads the whole install; --json holds names, ids and counts, for tor diff; no window)\n  tor planet <name> [--area <area id>]… [--lang en-us] [--limit n] [--json] (one planet's missions, tasks, conversations, characters, objects, script triggers and phase gateways in one table, such as tython, ord_mantell, korriban or hutta; its areas are those its missions have the most tasks in, and --area adds one; no window)\n  tor diff <old.json> <new.json> [--fail-on-regression] [--limit n] (compares two saved --json reports of tor quest --check or tor planet, and lists what broke, what was fixed and what SWTOR changed. With the same game files in both reports, every difference is OpenHero's. With different game files, a row is SWTOR's change when it was added or removed, or when the fingerprint of its record or of its area changed; a row that got worse while both stayed the same counts as broken. The fingerprints do not cover the records of spawners, conversations and scripts, so run the old build on the new game files too when a patch seems to have broken something. --fail-on-regression exits with 1 only when something broke; a report that cannot be read exits with 2)\n  tor quest <qst.…|id> --walk [--at n] [--kill <npc.…|plc.…>]… (take the mission at step 1, or at --at, apply each kill in turn, and print its quest log; no window)\n  tor story [class] [--steps] [--lang en-us] (a class story's missions in order: where each is given and ended, from the conversations that grant and end them, and the class's intro script; jedi_knight by default, also jedi_wizard, trooper, smuggler, sith_warrior, sith_sorcerer, bounty_hunter, spy; --steps lists each mission's task lines; no window)\n  tor str <str.table#id | table> [--lang en-us] (one string from your install, or a table's check)\n  tor grep <text>                   (every file holding the text, as bytes or UTF-16; reads the whole install, minutes; no window)\n  tor scan [--names dict.txt]       (kinds of file by magic; runs the format readers on each)\n  tor scpt <path|hash|0xd000...> [--strings] [--gom] (decodes a compiled HeroScript SCPT container: strings, FNV-1a function hashes, GOM IDs, and AOT code summary)\n\
  tor phase-trace [--all | <1..5>] [--lang en-us] (runs the five live-archive phasing visibility traces)\n  tor faction-trace [--all | <1..4>] [--lang en-us] (runs the three live-archive faction combat traces)\n\nThe install is $OPENHERO_GAME_DIR or the usual Steam folder.\nAddons: loose files in $OPENHERO_OVERRIDE or OpenHero's override folder win over the archives.\nA folder there with an addon.txt is an addon; check lists them in load order."
}

/// The usage lines that describe one command, for `tor <command> --help`:
/// `lights` and `palette` have more than one shape, so a command may take
/// several lines.
fn command_usage(command: &str) -> Vec<&'static str> {
    usage_text()
        .lines()
        .filter(|line| {
            line.strip_prefix("  tor ")
                .is_some_and(|rest| rest.split(' ').next() == Some(command))
        })
        .map(|line| line.trim_start())
        .collect()
}

/// Print the usage after a bad command line, on stderr, and exit 2.
fn usage() -> ! {
    eprintln!("{}", usage_text());
    std::process::exit(2)
}

/// `tor --help`: the same text on stdout, so it can be piped, with the two
/// flags beside the commands it prints.
fn help() -> ! {
    println!("{}", usage_text());
    println!(
        "\ntor --help or -h prints this; tor <command> --help prints that command's line;\n\
         tor --version or -V prints the version."
    );
    std::process::exit(0)
}

/// `--limit n` for the reports that list every row unless told otherwise.
fn row_limit(given: Option<&str>) -> usize {
    match given {
        Some(n) => n.parse().unwrap_or_else(|_| usage()),
        None => usize::MAX,
    }
}

/// `tor --version`: the version this binary was built from.
fn version() -> ! {
    println!("tor {}", env!("CARGO_PKG_VERSION"));
    std::process::exit(0)
}

/// `tor clip <path|hash|find:name>`: a clip measured against the humanoid
/// skeleton, so an animation name guessed for a demo is settled without the
/// viewer: how long it is, how much of the skeleton it drives, and whether
/// its last frame comes back to its first. A `find:` value is searched for
/// through the dictionary the way the viewer searches the demo's clips.
fn clip(install: &mut Install, what: &str, skeleton: &str, as_json: bool, names: Option<&str>) {
    let mut spec = what.to_string();
    if swtor_world::clips::searches(what) {
        // `open --names` has already loaded the one the flag named; a
        // discovered one has not been read yet. Without either, the
        // install's own animation lists name its clips.
        match swtor_world::clips::dictionary(names) {
            Some(dictionary) => {
                if names.is_none()
                    && let Err(error) = swtor_world::clips::load(install, &dictionary)
                {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
            None => {
                if swtor_world::clips::load_game_names(install) == 0 {
                    eprintln!(
                        "{what}: the install's animation lists name no clip; {}",
                        swtor_world::clips::HINT
                    );
                    std::process::exit(1);
                }
            }
        }
        let answer = swtor_world::clips::resolve(&[what], |query| {
            swtor_world::clips::find_named(install, query)
        })
        .pop()
        .unwrap_or_else(|| Err(format!("{what}: names nothing")));
        match answer {
            Ok(path) => {
                if !as_json {
                    println!("{what} -> {path}");
                }
                spec = path;
            }
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    let check = match swtor_world::clips::inspect(install, &spec, skeleton) {
        Ok(check) => check,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    if as_json {
        println!(
            "{{\"asked\":{},\"clip\":{},\"skeleton\":{},\"length_seconds\":{},\"fps\":{},\"frames\":{},\"bones\":{},\"keyed\":{},\"skeleton_bones\":{},\"loop\":{{\"turn_degrees\":{},\"move_units\":{},\"loops\":{}}}}}",
            json::str(what),
            json::str(&check.clip),
            json::str(&check.skeleton),
            check.length,
            check.fps,
            check.frames,
            check.clip_bones,
            check.keyed_bones,
            check.skeleton_bones,
            check.loop_turn_degrees,
            check.loop_move_units,
            check.loops,
        );
        return;
    }
    for line in check.lines() {
        println!("{line}");
    }
}

/// What `tor ui` was asked for: one picture or all of them, how they are
/// printed, and the shape of the contact sheet.
struct UiOptions {
    only: Option<u64>,
    json: bool,
    sheet: Option<String>,
    tile: Option<u32>,
    columns: Option<u32>,
    skip: Option<usize>,
    limit: Option<usize>,
    check: bool,
    numbered: bool,
    profile: bool,
    element: Option<String>,
}

/// `tor ui`: the interface's own pictures, from the game's `main_gfx`
/// archives. Listed by hash, or drawn into one contact sheet, so a person
/// can look at the game's art and write down which picture is which widget.
/// The hash is the file's path hash: content, not a place, so a patch that
/// moves the art keeps the name a table gives it.
fn ui(install: &Install, options: UiOptions) {
    let UiOptions {
        only,
        json,
        sheet,
        tile,
        columns,
        skip,
        limit,
        check,
        numbered,
        profile,
        element,
    } = options;
    if profile {
        // A saved layout, such as the game keeps for each character, can be
        // read instead of the install's own profile: OPENHERO_PROFILE names it.
        let (read, from) = match std::env::var("OPENHERO_PROFILE") {
            Ok(path) => (
                std::fs::read_to_string(&path)
                    .map_err(|error| format!("{path}: {error}"))
                    .and_then(|text| swtor_world::ui::read_profile(&text)),
                path,
            ),
            Err(_) => (
                swtor_world::ui::profile(install),
                swtor_world::ui::PROFILE.to_string(),
            ),
        };
        match read {
            Ok(elements) => {
                let wanted = element.is_some();
                let shown: Vec<&swtor_world::ui::Element> = elements
                    .iter()
                    .filter(|one| {
                        element
                            .as_deref()
                            .is_none_or(|word| one.name.eq_ignore_ascii_case(word))
                    })
                    .collect();
                println!("{} HUD elements in {from}", shown.len());
                for element in &shown {
                    // The size is there for the panels that carry one, and 0 for
                    // the elements that take their size from their own art.
                    let size = if element.width > 0.0 || element.height > 0.0 {
                        format!("  {:>5.0}x{:<5.0}", element.width, element.height)
                    } else {
                        String::new()
                    };
                    // Where the code and the offsets put the element on a
                    // 1920x1080 screen, so the numbers can be read as a layout.
                    let (placed_x, placed_y) = element.place((1920.0, 1080.0));
                    println!(
                        "{:<26} {:<14} {:>6.1},{:>6.1} -> {:>6.1},{:>6.1}  scale {:.2}{size}{}",
                        element.name,
                        element.anchor_name(),
                        element.x,
                        element.y,
                        placed_x,
                        placed_y,
                        element.scale,
                        if element.enabled { "" } else { "  (off)" }
                    );
                    // Named one element, so every number it keeps is shown:
                    // this is where a frame's own geometry is.
                    if wanted {
                        for (field, number) in &element.numbers {
                            println!("      {field} {number}");
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }
    let mut textures = swtor_world::ui::textures(install);
    if check {
        let path = std::env::var("OPENHERO_UI").unwrap_or_else(|_| swtor_world::ui::TABLE.into());
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            eprintln!("{path}: {e}");
            std::process::exit(1)
        });
        let names = swtor_world::ui::read_names(&text).unwrap_or_else(|e| {
            eprintln!("{path}: {e}");
            std::process::exit(1)
        });
        let report = swtor_world::ui::check_names(install, &names);
        println!(
            "{} named pictures, {} pictures still unnamed",
            report.matched, report.unnamed
        );
        for named in &report.not_in_the_archive {
            println!(
                "  {} {:016x}: no picture answers to this hash",
                named.name, named.hash
            );
        }
        if !report.not_in_the_archive.is_empty() {
            std::process::exit(1);
        }
        return;
    }
    if let Some(hash) = only {
        textures.retain(|texture| texture.hash == hash);
        if textures.is_empty() {
            eprintln!("{hash:016x}: not among the interface's pictures");
            std::process::exit(1);
        }
    }
    // A sheet is for looking at the pictures, so the movies that place them
    // are left out of it; the list still names both kinds.
    if sheet.is_some() {
        textures.retain(swtor_world::ui::Texture::is_picture);
    }
    if let Some(skip) = skip {
        textures = textures.split_off(skip.min(textures.len()));
    }
    if let Some(limit) = limit {
        textures.truncate(limit);
    }
    if let Some(path) = sheet {
        let tile = tile.unwrap_or(96);
        let columns = columns.unwrap_or(12);
        let report = swtor_world::ui::sheet(install, &textures, tile, columns, numbered);
        if let Err(e) = std::fs::write(&path, swtor_world::ui::ppm(&report.sheet)) {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
        println!(
            "{} pictures, {} drawn, {} by {} texels each -> {path}",
            textures.len(),
            report.drawn,
            report.sheet.width,
            report.sheet.height
        );
        for (hash, reason) in &report.skipped {
            println!("  {hash:016x} left out: {reason}");
        }
        if numbered {
            for (index, texture) in textures.iter().enumerate() {
                println!("{index:03} {:02x} {hash:016x}", index, hash = texture.hash);
            }
        }
        return;
    }
    if json {
        let rows: Vec<String> = textures
            .iter()
            .map(|texture| {
                format!(
                    "{{\"hash\":\"{:016x}\",\"width\":{},\"height\":{},\"format\":{},\"stored\":{},\"archive\":{}}}",
                    texture.hash,
                    texture.width,
                    texture.height,
                    json::str(&texture.format),
                    texture.stored,
                    json::str(&texture.archive)
                )
            })
            .collect();
        println!(
            "{{\"count\":{},\"pictures\":[{}]}}",
            textures.len(),
            rows.join(",")
        );
        return;
    }
    println!("{} pictures in the interface archives", textures.len());
    for texture in &textures {
        let size = if texture.is_picture() {
            format!("{}x{}", texture.width, texture.height)
        } else {
            "not a picture".to_string()
        };
        println!(
            "{:016x}  {size:>13}  {:>10}  {:>9} B  [{}]",
            texture.hash, texture.format, texture.stored, texture.archive
        );
    }
}

/// `tor gfx`: the interface's Scaleform movies, from the game's `main_gfx`
/// archives. A movie names itself in its own tag 1000 and asks for each
/// picture in tag 1009, so both are read without a name dictionary. The
/// movies are what place the art, so this is the step between a picture's
/// hash and a widget on screen.
#[allow(clippy::too_many_arguments)]
fn gfx(
    install: &Install,
    which: Option<&str>,
    json: bool,
    images: bool,
    layout: bool,
    link: bool,
    imports: bool,
    check: bool,
) {
    let entries: Vec<swtor_world::ui::Texture> = swtor_world::ui::textures(install)
        .into_iter()
        .filter(|texture| !texture.is_picture())
        .collect();
    let mut movies: Vec<(u64, u64, fmt_swtor::gfx::Movie)> = Vec::new();
    let mut failed: Vec<(u64, String)> = Vec::new();
    for entry in &entries {
        // The archive holds a few entries that are neither a picture nor a
        // movie; their first bytes say which, before paying to inflate one.
        let starts_a_movie = install
            .read_hash_prefix(entry.hash, 4)
            .and_then(Result::ok)
            .is_some_and(|header| fmt_swtor::gfx::is_movie(&header));
        if !starts_a_movie {
            continue;
        }
        let read = install
            .read_hash(entry.hash)
            .and_then(Result::ok)
            .ok_or_else(|| "missing from the install".to_string())
            .and_then(|bytes| fmt_swtor::gfx::read(&bytes));
        match read {
            Ok(movie) => movies.push((entry.hash, entry.stored, movie)),
            Err(reason) => failed.push((entry.hash, reason)),
        }
    }
    if let Some(which) = which {
        let wanted = u64::from_str_radix(which.trim_start_matches("0x"), 16).ok();
        let needle = which.to_ascii_lowercase();
        movies.retain(|(hash, _, movie)| {
            wanted == Some(*hash) || movie.name.to_ascii_lowercase().contains(&needle)
        });
        if movies.is_empty() {
            eprintln!("{which}: no movie's name or hash answers to that");
            std::process::exit(1);
        }
    }
    if images {
        // Every picture the movies ask for, once, with its size and how many
        // movies ask for it: the art's own shopping list.
        let mut asked: std::collections::BTreeMap<&str, (u16, u16, usize)> =
            std::collections::BTreeMap::new();
        for (_, _, movie) in &movies {
            for image in &movie.images {
                let entry =
                    asked
                        .entry(image.file.as_str())
                        .or_insert((image.width, image.height, 0));
                entry.2 += 1;
            }
        }
        println!(
            "{} pictures asked for by {} movies",
            asked.len(),
            movies.len()
        );
        for (file, (width, height, count)) in asked {
            println!("{file:<44} {width:>5}x{height:<5} {count:>4} movie(s)");
        }
    } else if layout {
        gfx_layout(&movies);
    } else if link {
        gfx_link(install, &movies);
    } else if imports {
        gfx_imports(&movies);
    } else if json {
        for (hash, stored, movie) in &movies {
            let images: Vec<String> = movie
                .images
                .iter()
                .map(|image| {
                    format!(
                        "{{\"id\":{},\"file\":{},\"original\":{},\"width\":{},\"height\":{}}}",
                        image.id,
                        json::str(&image.file),
                        json::str(&image.original),
                        image.width,
                        image.height
                    )
                })
                .collect();
            println!(
                "{{\"hash\":\"{hash:016x}\",\"name\":{},\"version\":{},\"width\":{:.0},\"height\":{:.0},\"fps\":{:.2},\"frames\":{},\"tags\":{},\"trailing\":{},\"stored\":{stored},\"images\":[{}]}}",
                json::str(&movie.name),
                movie.version,
                movie.width,
                movie.height,
                movie.fps,
                movie.frames,
                movie.tags,
                movie.trailing,
                images.join(",")
            );
        }
    } else {
        println!("{} movies in the interface archives", movies.len());
        for (hash, stored, movie) in &movies {
            let name = if movie.name.is_empty() {
                "(no name)"
            } else {
                &movie.name
            };
            println!(
                "{hash:016x}  {name:<38}  {:>9.0}x{:<9.0}  {:>4.0} fps  {:>5} pictures  {:>5} cuts  {:>9} B",
                movie.width,
                movie.height,
                movie.fps,
                movie.images.len(),
                movie.cuts.len(),
                stored
            );
        }
    }
    if check {
        let mut names: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for (_, _, movie) in &movies {
            *names.entry(movie.name.as_str()).or_insert(0) += 1;
        }
        let unnamed = names.get("").copied().unwrap_or(0);
        let repeated: Vec<(&str, usize)> = names
            .iter()
            .filter(|(name, count)| !name.is_empty() && **count > 1)
            .map(|(name, count)| (*name, *count))
            .collect();
        println!(
            "{} movies read, {} would not read",
            movies.len(),
            failed.len()
        );
        if unnamed > 0 {
            println!("  {unnamed} movie(s) carry no name");
        }
        for (name, count) in &repeated {
            println!("  `{name}` is the name of {count} movies");
        }
        // A picture a shape asks for but no tag defines is already dropped,
        // so the only check left is that every kept cut lies on its picture.
        let cuts: usize = movies.iter().map(|(_, _, movie)| movie.cuts.len()).sum();
        let escaped: usize = movies
            .iter()
            .map(|(_, _, movie)| {
                movie
                    .cuts
                    .iter()
                    .filter(|cut| match movie.image_of(cut) {
                        Some(image) => {
                            let width = f32::from(image.width) + 0.01;
                            let height = f32::from(image.height) + 0.01;
                            cut.source.x < -0.01
                                || cut.source.y < -0.01
                                || cut.source.x + cut.source.width > width
                                || cut.source.y + cut.source.height > height
                        }
                        None => true,
                    })
                    .count()
            })
            .sum();
        let blank = movies
            .iter()
            .filter(|(_, _, movie)| !movie.images.is_empty() && movie.cuts.is_empty())
            .count();
        // A movie's widgets sit on its stage; a cut far outside it means a
        // placement was misread, not that the movie draws off its own canvas.
        let adrift: usize = movies
            .iter()
            .map(|(_, _, movie)| {
                movie
                    .cuts
                    .iter()
                    // Art may sit off the canvas on purpose: snow drifts
                    // past the screen edges and lists scroll past the frame.
                    // Only a cut four stages away says a matrix is wrong.
                    .filter(|cut| {
                        cut.stage.x + cut.stage.width < -4.0 * movie.width - 64.0
                            || cut.stage.y + cut.stage.height < -4.0 * movie.height - 64.0
                            || cut.stage.x > 4.0 * movie.width + 64.0
                            || cut.stage.y > 4.0 * movie.height + 64.0
                    })
                    .count()
            })
            .sum();
        // A region is the other half of the same promise: its rectangle must
        // lie on the picture it names, and that picture must be declared.
        let regions: usize = movies.iter().map(|(_, _, movie)| movie.regions.len()).sum();
        let lost: usize = movies
            .iter()
            .map(|(_, _, movie)| {
                movie
                    .regions
                    .iter()
                    .filter(|region| match movie.image_of_region(region) {
                        Some(image) => {
                            let width = f32::from(image.width) + 0.01;
                            let height = f32::from(image.height) + 0.01;
                            region.source.x < -0.01
                                || region.source.y < -0.01
                                || region.source.x + region.source.width > width
                                || region.source.y + region.source.height > height
                        }
                        None => true,
                    })
                    .count()
            })
            .sum();
        println!(
            "  {cuts} cuts, {escaped} outside their picture, {adrift} off their stage, {regions} regions, {lost} regions off their picture, {blank} movie(s) place nothing themselves"
        );
        for (_, _, movie) in movies.iter() {
            for region in &movie.regions {
                let Some(image) = movie.image_of_region(region) else {
                    println!(
                        "  {} measures {} but names picture {} which it does not declare",
                        movie.name, region.character, region.image
                    );
                    break;
                };
                if region.source.x < -0.01
                    || region.source.y < -0.01
                    || region.source.x + region.source.width > f32::from(image.width) + 0.01
                    || region.source.y + region.source.height > f32::from(image.height) + 0.01
                {
                    println!(
                        "  {} measures {} at {:.0},{:.0} but its picture is {}x{}",
                        movie.name,
                        region.character,
                        region.source.x,
                        region.source.y,
                        image.width,
                        image.height
                    );
                    break;
                }
            }
        }
        for (hash, reason) in &failed {
            println!("  {hash:016x}: {reason}");
        }
        if !failed.is_empty() || escaped > 0 {
            std::process::exit(1);
        }
    }
}

/// `tor gfx --layout`: where each movie puts each cut of its pictures. This
/// is the table the HUD draws from: a cut is a rectangle of an external
/// picture, and a stage rectangle is where the movie puts it on screen.
fn gfx_layout(movies: &[(u64, u64, fmt_swtor::gfx::Movie)]) {
    // A picture carries the name its art had before packing as well as the
    // name the player is asked for; both help a person recognise the art.
    fn picture_label(image: &fmt_swtor::gfx::Image) -> String {
        if image.original.is_empty() {
            image.file.clone()
        } else {
            format!("{} ({})", image.file, image.original)
        }
    }

    let total: usize = movies.iter().map(|(_, _, movie)| movie.cuts.len()).sum();
    println!("{total} cuts over {} movies", movies.len());
    for (hash, _, movie) in movies {
        if movie.cuts.is_empty() && movie.regions.is_empty() && movie.imports.is_empty() {
            continue;
        }
        println!(
            "\n{hash:016x}  {:<38}  {:.0}x{:.0}",
            if movie.name.is_empty() {
                "(no name)"
            } else {
                &movie.name
            },
            movie.width,
            movie.height
        );
        // A movie that borrows clips is not self-contained: what it shows
        // comes partly from another library, so the loans are named beside
        // the cuts with the ids it places them by.
        let mut libraries: Vec<(&str, Vec<(u16, &str)>)> = Vec::new();
        for import in &movie.imports {
            let clips = import.symbols.iter().map(|(id, name)| (*id, name.as_str()));
            match libraries
                .iter_mut()
                .find(|(library, _)| *library == import.movie.as_str())
            {
                Some((_, held)) => held.extend(clips),
                None => libraries.push((import.movie.as_str(), clips.collect())),
            }
        }
        for (library, clips) in libraries {
            let listed: Vec<String> = clips
                .iter()
                .map(|(id, name)| format!("{name} ({id})"))
                .collect();
            println!("  borrows {} from {library}", listed.join(", "));
        }
        if movie.cuts.is_empty() {
            // A movie is skipped entirely when it has neither cuts, regions
            // nor loans to report.
            if movie.regions.is_empty() {
                continue;
            }
            // A library movie draws nothing on its own: the movie that loads
            // it places these regions by name. Only the rectangles are known.
            println!(
                "  nothing placed here; {} regions for whichever movie loads it",
                movie.regions.len()
            );
            for image in &movie.images {
                let regions: Vec<&fmt_swtor::gfx::Region> = movie
                    .regions
                    .iter()
                    .filter(|region| region.image == image.id)
                    .collect();
                if regions.is_empty() {
                    continue;
                }
                println!(
                    "  {}  {}x{}",
                    picture_label(image),
                    image.width,
                    image.height
                );
                for region in regions {
                    let source = region.source.rounded();
                    // A library's region belongs to the symbol its shapes sit
                    // under, which is the only name a caller can ask for: the
                    // movie that loads it is not written in any file here.
                    let symbol = movie
                        .symbol_of(region)
                        .map_or_else(String::new, |name| format!("   symbol {name}"));
                    println!(
                        "    region {:>5.0},{:<5.0} {:>5.0}x{:<5.0}   fill id {}{symbol}",
                        source.x, source.y, source.width, source.height, region.character
                    );
                }
            }
            continue;
        }
        for image in &movie.images {
            let cuts: Vec<&fmt_swtor::gfx::Cut> = movie
                .cuts
                .iter()
                .filter(|cut| cut.image == image.id)
                .collect();
            if cuts.is_empty() {
                continue;
            }
            println!(
                "  {}  {}x{}",
                picture_label(image),
                image.width,
                image.height
            );
            for cut in cuts {
                let source = cut.source.rounded();
                let stage = cut.stage.rounded();
                // Which sprite places the cut: the movie's own timeline, or
                // one of the sprites it keeps its separate parts in.
                let sprite = if cut.sprite == 0 {
                    "root".to_string()
                } else {
                    format!("sprite {}", cut.sprite)
                };
                println!(
                    "    {sprite:<11} stage {:>6.0},{:<6.0} {:>5.0}x{:<5.0}   cut {:>5.0},{:<5.0} {:>5.0}x{:<5.0}",
                    stage.x,
                    stage.y,
                    stage.width,
                    stage.height,
                    source.x,
                    source.y,
                    source.width,
                    source.height
                );
            }
        }
    }
}

/// `tor gfx --link`: which archive picture each picture name a movie asks for
/// belongs to.
///
/// A movie names its art the way the artist did (`bwa_uitexture_41.dds`), and
/// the game loads that art from the interface's art folder, so the archive's
/// hash of `/resources/gfx/gfx_production/<name>` settles the link for every
/// atlas: the path `.../bwa_uitexture_41.dds` hashes to 321332dba40eb4d8, and
/// the archive holds it. A name whose path is not in the archive falls back to
/// the size: tag 1009 declares the size the movie expects, and when the
/// pictures hold exactly one of that size, that picture is the one meant.
/// Every library a movie borrows clips from, and the names it borrows them as.
/// A HUD element movie holds no window of its own: it names its parts and
/// imports the rest, so this is what the HUD's code has to place.
fn gfx_imports(movies: &[(u64, u64, fmt_swtor::gfx::Movie)]) {
    let borrowers: Vec<&(u64, u64, fmt_swtor::gfx::Movie)> = movies
        .iter()
        .filter(|(_, _, movie)| !movie.imports.is_empty())
        .collect();
    println!(
        "{} of {} movies borrow clips from another",
        borrowers.len(),
        movies.len()
    );
    for (hash, _, movie) in borrowers {
        let name = if movie.name.is_empty() {
            "(no name)"
        } else {
            &movie.name
        };
        println!("\n{hash:016x}  {name}");
        for import in &movie.imports {
            println!("  {}", import.movie);
            for (id, symbol) in &import.symbols {
                println!("    {id:>5}  {symbol}");
            }
        }
    }
}

fn gfx_link(install: &Install, movies: &[(u64, u64, fmt_swtor::gfx::Movie)]) {
    use std::collections::BTreeMap;

    let pictures: Vec<swtor_world::ui::Texture> = swtor_world::ui::textures(install)
        .into_iter()
        .filter(|texture| texture.is_picture())
        .collect();
    let mut by_size: BTreeMap<(u32, u32), Vec<u64>> = BTreeMap::new();
    for picture in &pictures {
        by_size
            .entry((picture.width, picture.height))
            .or_default()
            .push(picture.hash);
    }
    let names = std::fs::read_to_string(swtor_world::ui::TABLE)
        .ok()
        .and_then(|text| swtor_world::ui::read_names(&text).ok())
        .unwrap_or_default();
    // One entry a name: the same picture is asked for by many movies and they
    // agree on its size, so the first one speaks for all of them.
    // The first movie to ask for a name speaks for all of them, so a name that
    // does not settle can be tracked back to the movie it was found in.
    let mut asked: BTreeMap<&str, (u16, u16, u64)> = BTreeMap::new();
    for (hash, _, movie) in movies {
        for image in &movie.images {
            asked
                .entry(image.file.as_str())
                .or_insert((image.width, image.height, *hash));
        }
    }
    // The path the game loads a picture by, hashed: the archive's own key.
    let by_path = |file: &str| {
        let path = format!("/resources/gfx/gfx_production/{file}");
        let hash = tor_vfs::hash::file_hash(&tor_vfs::hash::game_path(&path));
        install.read_hash_prefix(hash, 4).is_some().then_some(hash)
    };
    let mut linked = 0;
    let mut shared = 0;
    let mut missing = 0;
    // The names that did not settle, with the pictures their size leaves open,
    // so the next attempt starts from the candidates rather than from nothing.
    #[allow(clippy::type_complexity)]
    let mut open: Vec<(&str, (u16, u16, u64), Vec<u64>)> = Vec::new();
    for (file, (width, height, asker)) in &asked {
        if let Some(hash) = by_path(file) {
            linked += 1;
            let name = swtor_world::ui::name_of(&names, hash).unwrap_or("(unnamed)");
            println!("{file:<28} {width:>5}x{height:<5}  {hash:016x}  {name}  (by its path)");
            continue;
        }
        match by_size.get(&(u32::from(*width), u32::from(*height))) {
            Some(hashes) if hashes.len() == 1 => {
                linked += 1;
                let hash = hashes[0];
                let name = swtor_world::ui::name_of(&names, hash).unwrap_or("(unnamed)");
                println!("{file:<28} {width:>5}x{height:<5}  {hash:016x}  {name}  (by its size)");
            }
            Some(hashes) => {
                shared += 1;
                open.push((file, (*width, *height, *asker), hashes.clone()));
            }
            None => {
                missing += 1;
                open.push((file, (*width, *height, *asker), Vec::new()));
            }
        }
    }
    for (file, (width, height, asker), candidates) in &open {
        if candidates.is_empty() {
            println!(
                "{file:<28} {width:>5}x{height:<5}  no picture of that size and no path in the archive, asked for by {asker:016x}"
            );
        } else {
            let listed: Vec<String> = candidates
                .iter()
                .map(|hash| format!("{hash:016x}"))
                .collect();
            println!(
                "{file:<28} {width:>5}x{height:<5}  {} pictures of that size, asked for by {asker:016x}: {}",
                candidates.len(),
                listed.join(" ")
            );
        }
    }
    println!(
        "{} picture names asked for by {} movies: {linked} linked, {shared} matching more than one picture, {missing} with no picture of that size and no path in the archive",
        asked.len(),
        movies.len()
    );
}

/// `tor dds <path>`: what a texture is, what each cap makes of it, and
/// whether the reader can decode it at all, so a grey prop is explained
/// before the viewer is opened.
fn dds(install: &Install, path: &str) {
    let Some(bytes) = install.read(path) else {
        eprintln!("{path}: not in any archive");
        std::process::exit(1);
    };
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
    };
    let format = fmt_swtor::dds::format(&bytes).unwrap_or_else(|e| format!("not a DDS file ({e})"));
    match fmt_swtor::dds::size(&bytes) {
        Err(e) => println!("{path}: {format}, and its size cannot be read: {e}"),
        Ok((width, height)) => {
            let (prop_width, prop_height) = fmt_swtor::dds::capped_size(width, height, 512);
            let (head_width, head_height) = fmt_swtor::dds::capped_size(width, height, 1024);
            let decoded = match fmt_swtor::dds::read(&bytes) {
                Ok(decoded) => format!("decodes ({}x{})", decoded.width, decoded.height),
                Err(e) => format!("the reader cannot decode it: {e}"),
            };
            println!(
                "{path}: {format}, {width}x{height} ({} Mtexels as stored); props at 512 px: {prop_width}x{prop_height}, heads at 1024 px: {head_width}x{head_height}; {decoded}",
                f64::from(width) * f64::from(height) / 1_000_000.0
            );
        }
    }
}

/// `tor loadout <class[.advanced]|npc.…|apc.…|apn.…>`: the abilities a player class or
/// an NPC fights with. A bare class name reads `apc.<class>.base`, an
/// `npc.…` record reads the package its class package names, and a package
/// name is read as it is.
fn loadout(install: &Install, spec: &str, all: bool, sim: bool, discipline: Option<&str>) {
    use swtor_combat_data::{arsenal, loadout};
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(install);
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install,
    };
    if sim {
        let (tables, problems) = swtor_combat_data::combat::Tables::read(&source);
        for problem in problems {
            eprintln!("tables: {problem}");
        }
        let keys = standard_keys();
        let practice = arsenal::Practice::parse(include_str!("../../../data/combat/practice.txt"))
            .unwrap_or_default();
        let (kit, rank, level) = if spec.starts_with("npc.") {
            match catalog.fields_by_name(install, spec) {
                Ok(npc) => {
                    let fight = arsenal::npc_fight(&source, &tables, &keys, &npc, &practice);
                    (
                        fight.kit,
                        format!(
                            "{:?}, level {}, {} health",
                            fight.rank,
                            fight.level,
                            fight.max_hp / 100
                        ),
                        fight.level,
                    )
                }
                Err(error) => {
                    eprintln!("{spec}: {error}");
                    std::process::exit(1);
                }
            }
        } else {
            // `jedi_knight.sentinel` names the advanced class too; a bare
            // class gets its first.
            let class = match spec.split_once('.') {
                Some((class, advanced)) => arsenal::advanced_kit(class, advanced),
                None => arsenal::class_kit(spec),
            };
            let names =
                catalog.names_starting_with(&format!("apc.{}.{}.", class.class, class.advanced));
            let disciplines = class.disciplines(&names);
            let chosen = discipline.or_else(|| disciplines.first().map(String::as_str));
            (
                arsenal::player_kit(&source, &tables, &keys, class, chosen, practice.level),
                match chosen {
                    Some(key) => format!("player, {:?}, {key}", class.weapon),
                    None => format!("player, {:?}", class.weapon),
                },
                practice.level,
            )
        };
        println!("{spec} ({rank}) at level {level}:");
        let names = swtor_combat_data::abilities::english_names(install, &kit.name_refs);
        for (def, name) in &kit.abilities {
            let role = if Some(def.id) == kit.basic {
                "basic"
            } else if Some(def.id) == kit.interrupt {
                "interrupt"
            } else if kit.bar.contains(&def.id) {
                "bar"
            } else {
                "spare"
            };
            println!(
                "  {:<9} {:<24} damage {:>7}, range {:>4} cm, cooldown {:>5} ms, cost {:>4}, builds {:>4}, {:?}{}{}{}",
                role,
                names
                    .get(&def.id)
                    .cloned()
                    .unwrap_or_else(|| arsenal::display_name(name)),
                def.damage / 100,
                def.range,
                def.cooldown,
                def.cost,
                def.builds,
                def.activation,
                if def.on_gcd { "" } else { ", off the GCD" },
                def.guard.map_or(String::new(), |g| format!(
                    ", guard {:.1} s: defence +{}%, weapon damage -{}%, Force and tech damage -{}%",
                    g.ms as f32 / 1000.0,
                    g.defence as f32 / 10.0,
                    g.weapon_cut as f32 / 10.0,
                    g.force_cut as f32 / 10.0
                )),
                if def.follow_ups.is_empty() {
                    String::new()
                } else {
                    format!(
                        ", then {:?}",
                        def.follow_ups.iter().map(|d| d / 100).collect::<Vec<_>>()
                    )
                },
            );
            // Its buffs and debuffs, as the sim plays them.
            for u in &def.auras {
                let a = &u.aura;
                println!(
                    "              aura {:016x} on {}: {} {:.1} s, stacks {}{}{}{}{}{}{}{}",
                    a.id.0,
                    if u.on_self { "self" } else { "target" },
                    if a.positive { "buff" } else { "debuff" },
                    a.duration as f32 / 1000.0,
                    a.max_stacks,
                    if a.hidden { ", hidden" } else { "" },
                    if a.stun { ", stun" } else { "" },
                    if a.root { ", root" } else { "" },
                    a.slow.map_or(String::new(), |p| format!(", slow to {p}%")),
                    if a.stats.is_empty() {
                        String::new()
                    } else {
                        format!(", stats {:?}", a.stats)
                    },
                    a.tick.map_or(String::new(), |t| format!(
                        ", tick {} every {} ms",
                        t.amount / 100,
                        t.every
                    )),
                    a.absorb.map_or(String::new(), |b| format!(
                        ", absorb {} at {}%",
                        b.amount / 100,
                        b.cut / 10
                    )),
                );
                print_aura_extras(a, "                ");
            }
        }
        for t in &kit.talents {
            println!("  talent (level {}) {}", t.1, t.0);
        }
        let glows = swtor_combat_data::auras::proc_abilities(&kit);
        if !glows.is_empty() {
            let named: Vec<String> = glows
                .iter()
                .map(|id| {
                    kit.abilities
                        .iter()
                        .find(|(d, _)| d.id == *id)
                        .map_or_else(|| format!("{:016x}", id.0), |(_, n)| n.clone())
                })
                .collect();
            println!("  proc glows can light: {}", named.join(", "));
        }
        let talent_auras = kit.passives.len() - kit.passive_sources.len();
        for (i, p) in kit.passives.iter().enumerate() {
            let from = if i < talent_auras {
                "talents"
            } else {
                kit.passive_sources[i - talent_auras].as_str()
            };
            println!(
                "  passive {:016x} ({from}): stats {:?}, meta {:?}",
                p.id.0, p.stats, p.meta
            );
            print_aura_extras(p, "    ");
        }
        for problem in &kit.problems {
            println!("  problem: {problem}");
        }
        return;
    }
    let package = if spec.starts_with("npc.") {
        catalog
            .fields_by_name(install, spec)
            .and_then(|npc| loadout::npc_packages(&source, &npc, &mut Vec::new()))
    } else {
        let name = if spec.starts_with("apc.") || spec.starts_with("apn.") {
            spec.to_string()
        } else {
            loadout::class_package_name(spec)
        };
        catalog
            .fields_by_name(install, &name)
            .map(|fields| vec![(name, fields)])
    };
    let packages = match package {
        Ok(found) => found,
        Err(error) => {
            eprintln!("{spec}: {error}");
            std::process::exit(1);
        }
    };
    let name = packages
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(" + ");
    let packages: Vec<_> = packages.into_iter().map(|(_, fields)| fields).collect();
    let (read, unread) = loadout::read_packages(&source, &packages);
    let striking = read.iter().filter(|(a, _)| loadout::strikes(a)).count();
    println!(
        "{name}: {} abilities, {striking} of them strike an enemy",
        read.len()
    );
    let mut rows: Vec<_> = read
        .iter()
        .filter(|(a, _)| all || loadout::strikes(a))
        .collect();
    rows.sort_by_key(|(a, e)| {
        (
            e.level.unwrap_or(0),
            -e.priority.unwrap_or(0),
            a.name.clone(),
        )
    });
    for (a, e) in rows {
        let shape = a.derived_shape();
        let activation = match shape.activation {
            None => "instant".to_string(),
            Some(swtor_prep::combat::Activation::Cast { ms }) => {
                format!("cast {:.1} s", ms as f32 / 1000.0)
            }
            Some(swtor_prep::combat::Activation::Channel {
                interval,
                ticks,
                ms,
                at_once,
            }) => {
                let first = if at_once {
                    "first at once"
                } else {
                    "first one interval in"
                };
                format!("channel {ms} ms, {ticks} x {interval} ms, {first}")
            }
        };
        println!(
            "  level {:>2}  priority {:>4}  chance {:>3}%  {}  range {} m, cooldown {} s, {activation}, {} damage action(s){}{}",
            e.level.unwrap_or(-1),
            e.priority.unwrap_or(0),
            e.chance_percent(),
            a.name,
            a.numbers
                .max_range_metres
                .map_or("-".into(), |m| format!("{m:.0}")),
            a.cooldown_ms()
                .map_or("0".into(), |ms| format!("{:.1}", ms as f32 / 1000.0)),
            a.damage.len(),
            if loadout::strikes(a) {
                ""
            } else {
                "  (does not strike)"
            },
            {
                let mut extra = String::new();
                if let Some(ms) = a.controls.stun_ms {
                    extra.push_str(&format!(", stuns {:.1} s", ms as f32 / 1000.0));
                }
                if let Some((percent, ms)) = a.controls.slow {
                    extra.push_str(&format!(
                        ", slows to {percent}% for {:.1} s",
                        ms as f32 / 1000.0
                    ));
                }
                if let Some((what, amount)) = a.cost() {
                    extra.push_str(&format!(", costs {amount} {what}"));
                }
                if a.controls.to_target {
                    extra.push_str(", goes to its target");
                }
                if let Some(g) = a.controls.guard {
                    extra.push_str(&format!(
                        ", guards {:.1} s (defence +{}, weapon damage -{}, Force and tech damage -{}, absorb {})",
                        g.ms as f32 / 1000.0,
                        g.defence,
                        g.weapon_reduction,
                        g.force_reduction,
                        g.absorb
                    ));
                }
                if let Some(threshold) = e.health_threshold.filter(|t| *t > 0) {
                    extra.push_str(&format!(", from {threshold}% health"));
                }
                if e.learn_path {
                    extra.push_str(", learned by levelling");
                } else if e.auto_acquire {
                    extra.push_str(", auto acquired");
                }
                extra
            },
        );
    }
    for (id, why) in unread {
        println!("  not read: {id:016x}: {why}");
    }
}

/// `tor ability <abl.…|short name|id>`: one ability's numbers as the install
/// holds them, so the catalog behind the sim can be checked on a real game
/// before anything is built on it. Nothing is printed from a table in the
/// repo: every number here comes from the object it names.
fn ability(install: &Install, spec: &str, as_json: bool, print_actions: bool, with_fields: bool) {
    // The one walk that also indexes ability names; nothing else wants them.
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(install);
    let a = match swtor_combat_data::abilities::find(install, &catalog, spec) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    };
    let vocabulary = vocabulary();
    // A motion is bound to an animation, so that is what decides it: the
    // install's groups are never read here, only the animation its own record
    // carries.
    let motion = a
        .numbers
        .animation
        .as_deref()
        .and_then(|animation| vocabulary.of_animation(animation))
        .or_else(|| vocabulary.of_ability(a.id));
    let number = |v: Option<f32>| v.map_or_else(|| "null".to_string(), |x| format!("{x}"));
    if as_json {
        let damage: Vec<String> = a
            .damage
            .iter()
            .map(|d| {
                format!(
                    "{{\"coefficient\":{},\"standard_health_min\":{},\"standard_health_max\":{},\"amount_modifier\":{}}}",
                    d.coefficient, d.standard_health_min, d.standard_health_max, d.amount_modifier
                )
            })
            .collect();
        println!(
            "{{\"name\":{},\"id\":\"{:016x}\",\"cooldown_seconds\":{},\"force_cost\":{},\"action_point_cost\":{},\"max_range_metres\":{},\"animation\":{},\"damage\":[{}],\"motion\":{}}}",
            json::str(&a.name),
            a.id.0,
            number(a.numbers.cooldown_seconds),
            number(a.numbers.force_cost),
            number(a.numbers.action_point_cost),
            number(a.numbers.max_range_metres),
            a.numbers
                .animation
                .as_deref()
                .map_or_else(|| "null".to_string(), json::str),
            damage.join(","),
            motion.map_or_else(|| "null".to_string(), |m| json::str(&m.id)),
        );
        return;
    }
    if !a.name.starts_with("abl.") {
        // An id names any record kind: an `eff.` row, a table, a spawner. Say
        // what it is instead of reporting the ability facts it cannot have.
        println!("{}: not an ability record", a.name);
        if print_actions || with_fields {
            record_fields(install, &catalog, &a.name, print_actions, with_fields);
        }
        return;
    }
    let mut facts: Vec<String> = Vec::new();
    match a.cooldown_ms() {
        Some(ms) => facts.push(format!("cooldown {} s", ms as f32 / 1000.0)),
        None => facts.push("no cooldown".to_string()),
    }
    if let Some(secs) = a.numbers.channeling_seconds
        && secs > 0.0
    {
        facts.push(format!("channel {secs} s"));
    } else if let Some(secs) = a.numbers.casting_seconds
        && secs > 0.0
    {
        facts.push(format!("cast {secs} s"));
    } else {
        facts.push("instant".to_string());
    }
    if let Some(gcd) = a.numbers.global_cooldown_seconds {
        facts.push(format!("gcd {gcd} s"));
    }
    if let Some((what, amount)) = a.cost() {
        facts.push(format!("{amount} {what}"));
    }
    if a.meta.action_point_gain > 0.0 {
        facts.push(format!("builds {}", a.meta.action_point_gain));
    }
    match (a.numbers.min_range_metres, a.numbers.max_range_metres) {
        (Some(min), Some(max)) if min > 0.0 => facts.push(format!("range {min}..{max} m")),
        (_, Some(metres)) => facts.push(format!("range {metres} m")),
        _ => facts.push("no range limit".to_string()),
    }
    if let Some(rule) = a.numbers.target_rule {
        facts.push(format!("target_rule {rule}"));
    }
    if a.meta.spell_type != fmt_swtor::gom::known::SpellType::None {
        facts.push(format!("spell {:?}", a.meta.spell_type));
    }
    if let Some(animation) = &a.numbers.animation {
        facts.push(format!("animation {animation:?}"));
    }
    facts.push(match a.damage.len() {
        0 => "no direct-damage action".to_string(),
        1 => "1 direct-damage action".to_string(),
        n => format!("{n} direct-damage actions"),
    });
    if !a.heal.is_empty() {
        facts.push(format!("{} heal action(s)", a.heal.len()));
    }
    if !a.numbers.effect_ids.is_empty() {
        facts.push(format!("{} effect(s)", a.numbers.effect_ids.len()));
    }
    println!("{} ({:#018x}): {}", a.name, a.id.0, facts.join(", "));
    for d in &a.damage {
        println!(
            "  damage: coefficient {}, standard health {}..{}, amount modifier {}",
            d.coefficient, d.standard_health_min, d.standard_health_max, d.amount_modifier
        );
    }
    for h in &a.heal {
        println!(
            "  heal: coefficient {}, standard health {}..{}",
            h.coefficient, h.standard_health_min, h.standard_health_max
        );
    }
    for area in &a.meta.areas {
        println!("  area: {area:?}");
    }
    match motion {
        Some(m) => match &m.clip {
            Some(clip) => println!("  motion {}: {} (clip {clip})", m.id, m.about),
            None => println!("  motion {}: {}", m.id, m.about),
        },
        None => match &a.numbers.animation {
            Some(animation) => println!(
                "  no motion bound: bind its animation {animation:?} in your motions file (tor motions groups them)"
            ),
            None => println!("  no motion: its record names no animation"),
        },
    }
    if print_actions || with_fields {
        record_fields(install, &catalog, &a.name, print_actions, with_fields);
    }
    if print_actions {
        // The effect records hold most of an ability's actions.
        use swtor_world::catalog::PrototypeSource;
        let source = swtor_world::catalog::InstallSource {
            install,
            catalog: &catalog,
        };
        for id in &a.numbers.effect_ids {
            let Ok((name, fields)) = source.fields_and_name_by_id(*id) else {
                continue;
            };
            let meta = fmt_swtor::gom::known::effect_meta(&fields.fields);
            println!(
                "  effect {name} ({id:016x}), duration {:?} ms",
                meta.duration_ms
            );
            // As the HUD and the sim read it: its initializers, then each
            // sub-effect's conditions, triggers and target filters.
            let r = fmt_swtor::gom::effect::record(&fields.fields);
            println!(
                "    initializers: name {:?} (string {:?}), icon {:?}, buff type {:?}, hidden {}, passive {}, duration {:?}, tick {:?}, stacks {:?}, charges {:?}",
                r.name,
                r.name_id,
                r.icon,
                r.buff_type,
                r.hidden,
                r.passive,
                r.duration_ms,
                r.tick_ms,
                r.max_stacks,
                r.charges
            );
            for (i, s) in r.subs.iter().enumerate() {
                let kinds: Vec<i64> = s.actions.iter().map(|a| a.kind).collect();
                println!(
                    "    sub {i}: conditions {:?} triggers {:?} filters {:?} actions {:?}",
                    s.conditions, s.triggers, s.filters, kinds
                );
            }
            for action in fmt_swtor::gom::known::actions(&fields.fields) {
                let ints: Vec<String> = action
                    .ints
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect();
                let floats: Vec<String> = action
                    .floats
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect();
                println!(
                    "    type {}: ints [{}] floats [{}]",
                    action.kind,
                    ints.join(" "),
                    floats.join(" ")
                );
            }
        }
    }
}

/// What an aura does beyond its numbers: its charges, speed, immunity,
/// proc glows, changes to abilities' numbers and its reactions, one line
/// each.
fn print_aura_extras(a: &sim::aura::AuraDef, indent: &str) {
    if let Some(c) = a.charges {
        println!("{indent}charges {c:?}");
    }
    if let Some(p) = a.speed {
        println!("{indent}speed {p}%");
    }
    if a.immune != sim::aura::Immunity::default() {
        println!("{indent}immune {:?}", a.immune);
    }
    if !a.procs.is_empty() {
        println!("{indent}lights {:?}", a.procs);
    }
    if !a.meta.is_empty() && !a.permanent() {
        println!("{indent}meta {:?}", a.meta);
    }
    for r in &a.reactions {
        let deeds: Vec<String> = r
            .deeds
            .iter()
            .map(|d| match d {
                sim::aura::Deed::Apply(inner) => format!(
                    "apply {:016x} ({:.1} s{})",
                    inner.id.0,
                    inner.duration as f32 / 1000.0,
                    if inner.stats.is_empty() {
                        String::new()
                    } else {
                        format!(", stats {:?}", inner.stats)
                    }
                ),
                other => format!("{other:?}"),
            })
            .collect();
        println!(
            "{indent}on {:?}{} if {:?} -> {:?}: {}",
            r.on,
            if r.every > 0 {
                format!(" (every {} ms)", r.every)
            } else {
                String::new()
            },
            r.checks,
            r.to,
            deeds.join("; ")
        );
    }
}

/// The shipped [`Keys`](swtor_combat_data::combat::Keys) setting, unless
/// `$OPENHERO_STANDARD_KEYS` names another file: a broken one is reported and
/// the shipped one used, as a broken settings file is elsewhere.
fn standard_keys() -> swtor_combat_data::combat::Keys {
    const SHIPPED: &str = include_str!("../../../data/combat/standard_keys.txt");
    let shipped = || swtor_combat_data::combat::Keys::parse(SHIPPED).unwrap_or_default();
    let Some(path) = std::env::var_os("OPENHERO_STANDARD_KEYS").map(std::path::PathBuf::from)
    else {
        return shipped();
    };
    swtor_combat_data::combat::Keys::load(&path).unwrap_or_else(|error| {
        eprintln!("{error}; using the shipped standard-damage keys");
        shipped()
    })
}

/// `tor combat <ability> --definition`: the `sim::AbilityDef`
/// `swtor_combat_data::combat::definition` makes of the record, so the builder is
/// checked against a real ability before the sim runs it. Every number is the
/// record's and the tables'; the shape (instant, on the GCD, not
/// interruptible) is the builder's default, since no field names it yet
/// ([verify]), and the delivery and damage type are the definition's.
fn print_definition(name: &str, def: &sim::AbilityDef, as_json: bool) {
    use swtor_prep::combat::Activation;
    let (activation, activation_json) = match def.activation {
        None => ("instant".to_string(), "null".to_string()),
        Some(Activation::Cast { ms }) => (format!("cast {ms} ms"), format!("{{\"cast_ms\":{ms}}}")),
        Some(Activation::Channel {
            interval,
            ticks,
            ms,
            at_once,
        }) => (
            format!("channel {ms} ms, every {interval} ms, {ticks} ticks, first at once {at_once}"),
            format!(
                "{{\"channel_ms\":{interval},\"ticks\":{ticks},\"length_ms\":{ms},\"first_at_once\":{at_once}}}"
            ),
        ),
    };
    if as_json {
        let heal = def.heal.map_or_else(
            || "null".to_string(),
            |h| {
                format!(
                    "{{\"coefficient\":{},\"standard_health\":{},\"share\":[{},{}]}}",
                    h.coefficient, h.standard_health, h.share.0, h.share.1
                )
            },
        );
        println!(
            "{{\"name\":{},\"id\":\"{:016x}\",\"cooldown_ms\":{},\"cost\":{},\"range_cm\":{},\"damage\":{},\"heal\":{heal},\"on_gcd\":{},\"activation\":{activation_json},\"interruptible\":{}}}",
            json::str(name),
            def.id.0,
            def.cooldown,
            def.cost,
            def.range,
            def.damage,
            def.on_gcd,
            def.interruptible
        );
        return;
    }
    println!("{} ({:#018x}): sim::AbilityDef", name, def.id.0);
    println!(
        "  cooldown {} ms, cost {} hundredths, range {} cm ({:.1} m)",
        def.cooldown,
        def.cost,
        def.range,
        def.range as f32 / 100.0
    );
    match def.heal {
        Some(h) => println!(
            "  heal: coefficient {}, standard health {}, share {}..{}",
            h.coefficient, h.standard_health, h.share.0, h.share.1
        ),
        None => println!("  damage {} hundredths, before the roll", def.damage),
    }
    if !def.follow_ups.is_empty() {
        println!(
            "  then follow-up strikes of {:?} hundredths",
            def.follow_ups
        );
    }
    println!(
        "  {activation}, {}, {}",
        if def.on_gcd {
            "on the GCD"
        } else {
            "off the GCD"
        },
        if def.interruptible {
            "interruptible"
        } else {
            "not interruptible"
        }
    );
    println!(
        "  delivery, damage type, debuff and interrupt are the definition's defaults ([verify])"
    );
}

/// `tor combat [<ability>]`: the install's own standard damage and healing
/// tables, the key each kind of attacker reads them with, and where the
/// alacrity tiers fall; with an ability named, the range its own numbers come
/// to at the level it is trainable at. With `--definition`, the sim ability
/// `swtor_combat_data::combat::definition` builds from the record. Every number is
/// the install's; the one setting that is ours says which key is whose, and
/// the report prints every key so that can be settled by eye.
fn combat(install: &Install, spec: Option<&str>, as_json: bool, as_definition: bool) {
    use swtor_combat_data::combat as numbers;
    use swtor_combat_data::combat::{Attacker, Kind};
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(install);
    let (tables, problems) = numbers::read_tables(install, &catalog);
    for problem in &problems {
        eprintln!("{problem}");
    }
    let keys = standard_keys();
    let levels = tables.damage.levels();
    let (first, last) = (
        levels.first().copied().unwrap_or(0),
        levels.last().copied().unwrap_or(0),
    );
    let value = |name: &str| {
        std::env::args()
            .skip_while(|a| a != name)
            .nth(1)
            .and_then(|v| v.parse::<f32>().ok())
    };
    let bonus = value("--bonus").unwrap_or(0.0);
    let level = value("--level").unwrap_or(75.0).clamp(1.0, 100.0) as u8;
    if as_definition && spec.is_none() {
        eprintln!("name an ability to build its definition: tor combat <ability> --definition");
        std::process::exit(2);
    }
    let ranks = [
        swtor_prep::stats::NpcRank::Weak,
        swtor_prep::stats::NpcRank::Standard,
        swtor_prep::stats::NpcRank::Strong,
        swtor_prep::stats::NpcRank::Elite,
        swtor_prep::stats::NpcRank::Champion,
        swtor_prep::stats::NpcRank::Boss,
    ];

    if let Some(spec) = spec {
        let a = match swtor_combat_data::abilities::find(install, &catalog, spec) {
            Ok(a) => a,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1)
            }
        };
        if as_definition {
            let caster = numbers::Caster {
                off_hand: None,
                attacker: Attacker::Player,
                level,
                bonus_damage: bonus,
                weapon: None,
            };
            match numbers::definition(&a, &tables, &keys, caster, numbers::Shape::default()) {
                Ok(def) => print_definition(&a.name, &def, as_json),
                Err(error) => {
                    eprintln!("{}: {error}", a.name);
                    std::process::exit(1)
                }
            }
            return;
        }
        let damage = numbers::damage(&a, &tables, &keys, Attacker::Player, level, bonus);
        let healing = numbers::healing(&a, &tables, &keys, Attacker::Player, level, bonus);
        if as_json {
            let row = |worked: &Result<numbers::Worked, String>| match worked {
                Ok(w) => format!(
                    "{{\"level\":{},\"key\":{},\"standard_health\":{},\"min\":{},\"max\":{}}}",
                    w.level, w.key, w.standard_health, w.min, w.max
                ),
                Err(_) => "null".to_string(),
            };
            println!(
                "{{\"name\":{},\"bonus\":{bonus},\"damage\":{},\"healing\":{}}}",
                json::str(&a.name),
                row(&damage),
                row(&healing)
            );
            return;
        }
        println!(
            "{}: trainable level {}",
            a.name,
            numbers::ability_level(&a.name).map_or_else(
                || format!("unknown (reads the attacker's level {level})"),
                |level| level.to_string()
            )
        );
        for (what, worked) in [("damage", &damage), ("healing", &healing)] {
            match worked {
                Ok(w) => println!(
                    "  {what}: key {} at level {} is {} standard health; with bonus {bonus}: {}..{} ({:.2}..{:.2} per tick over 4)",
                    w.key,
                    w.level,
                    w.standard_health,
                    w.min as f32 / 100.0,
                    w.max as f32 / 100.0,
                    w.per_tick(4).0 as f32 / 100.0,
                    w.per_tick(4).1 as f32 / 100.0
                ),
                Err(error) => println!("  {what}: {error}"),
            }
        }
        // Every key at the level the ability trains at, so one tooltip can
        // say which key the game reads.
        let trainable = numbers::ability_level(&a.name).unwrap_or(i64::from(level));
        for kind in [Kind::Damage, Kind::Healing] {
            let what = match kind {
                Kind::Damage => "damage",
                Kind::Healing => "healing",
            };
            let rows: Vec<(i64, numbers::Worked)> = tables
                .keys()
                .iter()
                .filter_map(|key| {
                    numbers::worked(&a, &tables, kind, *key, trainable, bonus)
                        .ok()
                        .map(|w| (*key, w))
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            println!(
                "  {what} at level {trainable}, key by key (the line a tooltip matches is the key it reads):"
            );
            for (key, worked) in rows {
                let mark = if key == keys.key(Attacker::Player) {
                    "*"
                } else {
                    " "
                };
                println!(
                    "   {mark}key {key:>2}: standard health {:>7}, with bonus {bonus}: {:.2}..{:.2}",
                    worked.standard_health,
                    worked.min as f32 / 100.0,
                    worked.max as f32 / 100.0
                );
            }
        }
        return;
    }

    if as_json {
        let table = |kind: Kind| {
            let rows: Vec<String> = tables
                .keys()
                .iter()
                .map(|key| {
                    let at = |level| tables.at(kind, *key, level);
                    format!(
                        "{{\"key\":{key},\"first\":{},\"mid\":{},\"last\":{}}}",
                        at(first).map_or("null".into(), |v| v.to_string()),
                        at((first + last) / 2).map_or("null".into(), |v| v.to_string()),
                        at(last).map_or("null".into(), |v| v.to_string())
                    )
                })
                .collect();
            format!("[{}]", rows.join(","))
        };
        let by = |attacker: Attacker| keys.key(attacker);
        println!(
            "{{\"levels\":[{first},{last}],\"damage\":{},\"healing\":{},\"keys\":{{\"player\":{},\"weak\":{},\"standard\":{},\"strong\":{},\"elite\":{},\"champion\":{},\"boss\":{}}}}}",
            table(Kind::Damage),
            table(Kind::Healing),
            by(Attacker::Player),
            by(Attacker::Rank(ranks[0])),
            by(Attacker::Rank(ranks[1])),
            by(Attacker::Rank(ranks[2])),
            by(Attacker::Rank(ranks[3])),
            by(Attacker::Rank(ranks[4])),
            by(Attacker::Rank(ranks[5]))
        );
        return;
    }

    for kind in [Kind::Damage, Kind::Healing] {
        let what = if kind == Kind::Damage {
            "standard damage"
        } else {
            "standard healing"
        };
        println!(
            "{what} ({}): {} keys, levels {first}..{last}",
            kind.object(),
            tables.keys().len()
        );
        for key in tables.keys() {
            let at = |level| tables.at(kind, key, level);
            println!(
                "  key {key}: level {first} = {}, {} = {}, {last} = {}",
                at(first).map_or("-".into(), |v| v.to_string()),
                (first + last) / 2,
                at((first + last) / 2).map_or("-".into(), |v| v.to_string()),
                at(last).map_or("-".into(), |v| v.to_string())
            );
        }
    }
    // The install's shields: how often a hit is avoided, and how much of a
    // shielded hit each tier absorbs.
    match tables.shield.first() {
        Some(row) => {
            let tiers: Vec<String> = tables
                .shield
                .tiers
                .iter()
                .map(|(tier, row)| format!("tier {tier} {:.0}%", row.melee_absorb * 100.0))
                .collect();
            println!(
                "shields ({}): a hit is avoided {:.0}% of the time against melee and ranged and {:.0}% against tech and Force; a shielded hit absorbs {} (tier: share)",
                fmt_swtor::gom::known::SHIELD_TABLE,
                row.melee_chance * 100.0,
                row.tech_chance * 100.0,
                tiers.join(", ")
            );
        }
        None => println!(
            "shields ({}): not read",
            fmt_swtor::gom::known::SHIELD_TABLE
        ),
    }
    // The install's rating curves: what a rating buys in a stat, in bonus
    // damage and in bonus healing.
    match (tables.rating.at(100), tables.rating.max()) {
        (Some(hundred), Some(last)) => println!(
            "ratings ({}): {} steps, an item rating each; rating 100 buys {:.0} in a stat, {:.0} in bonus damage and {:.0} in bonus healing, and the last step buys {:.0}, {:.0} and {:.0}",
            fmt_swtor::gom::known::RATING_TABLE,
            tables.rating.steps.len(),
            hundred.stat,
            hundred.damage,
            hundred.healing,
            last.stat,
            last.damage,
            last.healing
        ),
        _ => println!(
            "ratings ({}): not read",
            fmt_swtor::gom::known::RATING_TABLE
        ),
    }
    // The client's own rating-to-stat rules, which is how a rating becomes a
    // percentage.
    {
        let derived = &tables.derived;
        let name = |id: i64| {
            tables
                .names
                .short(id)
                .map(str::to_string)
                .or_else(|| fmt_swtor::gom::known::DerivedStats::stat_name(id).map(str::to_string))
                .unwrap_or_else(|| format!("stat {id}"))
        };
        let sources: std::collections::BTreeSet<i64> =
            derived.links.iter().map(|link| link.source).collect();
        let classes: std::collections::BTreeSet<u64> =
            derived.links.iter().map(|link| link.class).collect();
        let targets: std::collections::BTreeSet<i64> =
            derived.links.iter().map(|link| link.target).collect();
        match derived.links.iter().find(|link| {
            derived
                .row(link.rule, 80)
                .is_some_and(|row| row.cap.is_some())
        }) {
            Some(link) => {
                let row = derived.row(link.rule, 80).unwrap_or_default();
                let value = derived.value(link.rule, 80, 431.0).unwrap_or_default();
                println!(
                    "derived ({} + {}): {} links from {} rating stats to {} stats over {} classes and {} rules; at level 80 a rating of 431 of {} reads {:.1}% as {} under a {:.0}% cap",
                    fmt_swtor::gom::known::DERIVED_MAPPING,
                    fmt_swtor::gom::known::DERIVED_MODIFIERS,
                    derived.links.len(),
                    sources.len(),
                    targets.len(),
                    classes.len(),
                    derived.rules.len(),
                    name(link.source),
                    value * 100.0,
                    name(link.target),
                    row.cap.unwrap_or_default() * 100.0
                );
            }
            None => println!(
                "derived ({}): not read",
                fmt_swtor::gom::known::DERIVED_MAPPING
            ),
        }
        // The character sheet's curves and its percentages: the install's
        // own caps and coefficients, for a class it names, with no gear on.
        if let Some(class) = derived
            .links
            .iter()
            .find(|link| link.source == 255)
            .or_else(|| derived.links.first())
            .map(|link| link.class)
        {
            let level = 80u8;
            let curves = swtor_prep::stats::Curves::from_derived(derived, class, level);
            let show = |curve: swtor_prep::stats::Curve| {
                format!("{:.0}% at {:.2}", curve.cap * 100.0, curve.divisor)
            };
            println!(
                "curves ({} + {}, level {level}, class {class:016x}): accuracy {}, crit {}, alacrity {}, defence {}, shield {}, absorb {} (cap: share, then the divisor the level's rating is divided by)",
                fmt_swtor::gom::known::DERIVED_MAPPING,
                fmt_swtor::gom::known::DERIVED_MODIFIERS,
                show(curves.accuracy),
                show(curves.crit),
                show(curves.alacrity),
                show(curves.defence),
                show(curves.shield),
                show(curves.absorb),
            );
            let alacrity = curves.percent(curves.alacrity, 2_173.0, level);
            println!(
                "the alacrity curve reads {alacrity:.1}% at 2,173 rating, against the 7.5% the community's level-80 notes give"
            );
            // The worn gear, from the shipped start of a loadout. The item
            // names are read straight from the install, because the catalog
            // does not index them.
            let shipped: &str = include_str!("../../../data/combat/loadout.txt");
            let (loadout, gear_problems) =
                swtor_combat_data::combat::read_loadout_from_install(install, shipped, level);
            for problem in gear_problems {
                eprintln!("loadout: {problem}");
            }
            let worn = &loadout.ratings;
            println!(
                "gear ({} items, data/combat/loadout.txt): endurance {:.0}, mastery {:.0}, power {:.0}, crit {:.0}, accuracy {:.0}, alacrity {:.0}, defence {:.0}, shield {:.0}, absorb {:.0}",
                loadout.items.len(),
                worn.endurance,
                worn.mastery,
                worn.power,
                worn.crit,
                worn.accuracy,
                worn.alacrity,
                worn.defence,
                worn.shield,
                worn.absorb,
            );
            let sheet = swtor_prep::stats::sheet(worn, &curves);
            println!(
                "sheet (level {level}, that gear): accuracy {:.1}%, crit {:.1}%, alacrity {:.1}%, defence {:.1}%, shield {:.1}%, absorb {:.1}%",
                sheet.accuracy_percent,
                sheet.crit_percent,
                sheet.alacrity_percent,
                sheet.defence_percent,
                sheet.shield_percent,
                sheet.absorb_percent,
            );
        }
    }
    println!(
        "attacker keys: player {}, {} (a [verify] setting: data/combat/standard_keys.txt, or $OPENHERO_STANDARD_KEYS)",
        keys.key(Attacker::Player),
        ranks
            .iter()
            .map(|rank| format!("{rank:?} {}", keys.key(Attacker::Rank(*rank))))
            .collect::<Vec<String>>()
            .join(", ")
    );
    println!(
        "alacrity tiers: 1.5 s at 0%, 1.4 s at {:.3}%, 1.3 s at {:.3}%, 1.2 s at {:.3}%",
        swtor_prep::combat::alacrity_for_gcd(1_400),
        swtor_prep::combat::alacrity_for_gcd(1_300),
        swtor_prep::combat::alacrity_for_gcd(1_200)
    );
    println!(
        "bonus damage from a sheet: Mastery x {}, Power x {}, Force/tech power x {}; healing: x {}, x {}, x {}",
        swtor_prep::stats::DAMAGE_PER_MASTERY,
        swtor_prep::stats::DAMAGE_PER_POWER,
        swtor_prep::stats::DAMAGE_PER_POWER,
        swtor_prep::stats::HEALING_PER_MASTERY,
        swtor_prep::stats::HEALING_PER_POWER,
        swtor_prep::stats::HEALING_PER_POWER
    );
    println!(
        "name an ability to see the range its own numbers come to: tor combat <abl.…|short name|id> (--definition prints the sim's own ability)"
    );
}

/// The motion vocabulary: the compiled one, with the player's own file laid
/// over it motion by motion, so a binding works without a rebuild. That file
/// is `$OPENHERO_MOTIONS` if set, else `motions.txt` in OpenHero's settings
/// folder (`input::settings_dir`). A missing file leaves the compiled
/// vocabulary alone; a broken one is reported and the compiled vocabulary is
/// used for this run, as a broken settings file is elsewhere.
fn vocabulary() -> play::motion::Motions {
    let mut vocabulary =
        play::motion::Motions::parse(play::motion::MOTIONS_TEXT).unwrap_or_default();
    let explicit = std::env::var_os("OPENHERO_MOTIONS").map(std::path::PathBuf::from);
    let path = explicit
        .clone()
        .or_else(|| input::settings_dir().map(|dir| dir.join("motions.txt")));
    let Some(path) = path else {
        return vocabulary;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            if explicit.is_some() {
                eprintln!("{}: {error}; using the compiled motions", path.display());
            }
            return vocabulary;
        }
    };
    match play::motion::Motions::parse(&text) {
        Ok(player) => {
            vocabulary.overlay(player);
            vocabulary
        }
        Err(e) => {
            eprintln!(
                "{}: line {}: {}; using the compiled motions",
                path.display(),
                e.line,
                e.message
            );
            vocabulary
        }
    }
}

/// `tor grep <text>`: every file in the install that holds `text`, as plain
/// bytes or as UTF-16 (the encoding of the effect files). Each match prints
/// its hash, its size and its first bytes. The sweep reads every file, so it
/// takes minutes; files over 64 MiB are skipped.
fn grep(install: &Install, text: &str) {
    let plain = text.as_bytes().to_vec();
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for hash in install.sweep_order() {
        let Some(Ok(bytes)) = install.read_hash(hash) else {
            continue;
        };
        if bytes.len() > 64 << 20 {
            continue;
        }
        let holds = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        if holds(&plain) || holds(&wide) {
            let head: String = bytes
                .iter()
                .take(8)
                .map(|&b| if b.is_ascii_graphic() { b as char } else { '.' })
                .collect();
            println!("{hash:016x} {} {head}", bytes.len());
        }
    }
}

/// `tor clips`: which of one animation folder's clips plays each movement
/// and combat role, stance by stance, and which roles have no clip.
fn clip_survey(install: &Install, folder: &str, weapon: Option<&str>, list: Option<&str>) {
    use swtor_world::clipset::{self, Stance, Weapon};
    let names = swtor_world::clips::game_clip_names(install);
    let clips = clipset::folder_clips(&names, folder);
    if clips.is_empty() {
        eprintln!("{folder}: the install's animation lists name no clip there");
        std::process::exit(1);
    }
    println!("{folder}: {} clips", clips.len());
    // `--list <text>`: every clip whose name holds the text, and nothing else.
    if let Some(text) = list {
        let text = text.to_ascii_lowercase();
        let mut found: Vec<&String> = clips.iter().filter(|c| c.contains(&text)).collect();
        found.sort();
        for name in found {
            println!("  {name}");
        }
        return;
    }
    let weapons: Vec<Weapon> = Weapon::ALL
        .into_iter()
        .filter(|w| weapon.is_none_or(|name| w.token().eq_ignore_ascii_case(name)))
        .collect();
    let mut stances = vec![Stance::Normal];
    for w in &weapons {
        if *w != Weapon::Unarmed {
            stances.push(Stance::Ready(*w));
        }
        stances.push(Stance::Combat(*w));
    }
    for stance in stances {
        let set = clipset::clip_set(&clips, stance);
        println!(
            "\n{stance:?}: {} found, {} missing",
            set.found.len(),
            set.missing.len()
        );
        for (role, clip) in &set.found {
            println!("  {role:?}: {clip}");
        }
        if !set.missing.is_empty() {
            let missing: Vec<String> = set.missing.iter().map(|r| format!("{r:?}")).collect();
            println!("  missing: {}", missing.join(", "));
        }
    }
    let deaths = clipset::deaths(&clips);
    println!("\ndeaths ({}): {}", deaths.len(), deaths.join(", "));
    for on_back in [true, false] {
        let side = if on_back { "back" } else { "front" };
        match clipset::death_pose(&clips, on_back) {
            Some(pose) => println!("pose after dying on the {side}: {pose}"),
            None => println!("pose after dying on the {side}: none"),
        }
    }
}

/// `tor plays`: what an ability's effect scripts ask the caster and the
/// target to play, joined to the humanoid action table, so the chain from an
/// ability to its clips is checked on the install before the viewer uses it.
fn plays(install: &Install, spec: &str, weapon: Option<&str>) {
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(install);
    let a = match swtor_combat_data::abilities::find(install, &catalog, spec) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    };
    let path = swtor_combat_data::actions::HUMANOID_ACTIONS;
    let table = match swtor_combat_data::actions::table(install, path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    };
    println!("{} ({:016x})", a.name, a.id.0);
    if a.scripts.is_empty() {
        println!("  its record names no effect script");
    }
    for s in swtor_combat_data::actions::plays(install, &catalog, &a.scripts, &table, weapon) {
        println!("  {}", s.script);
        if let Some(e) = &s.error {
            println!("    not read: {e}");
            continue;
        }
        if s.played.is_empty() {
            println!("    plays no action");
        }
        for (step, conds) in &s.step_conditions {
            for c in conds {
                println!(
                    "    step {step} condition {} ints {:?} lists {:?} var {:?} values {:?}",
                    c.kind, c.ints, c.int_lists, c.var_name, c.values
                );
            }
        }
        for r in &s.rolls {
            println!("    roll {r:?}");
        }
        for fx in &s.effects {
            let when = match fx.trigger {
                None => "at the start".to_string(),
                Some(t) => format!("on script trigger {t}"),
            };
            match fx.sound() {
                Some(event) => println!("    sound {event} {when} (step {})", fx.step),
                None => println!("    effect {} {when} (step {})", fx.fx, fx.step),
            }
        }
        for p in &s.played {
            let who = match p.who {
                fmt_swtor::gom::epp::Who::Caster => "caster",
                fmt_swtor::gom::epp::Who::Target => "target",
            };
            let when = match p.trigger {
                None | Some(0) => "at the start".to_string(),
                Some(n) => format!("on script trigger {n}"),
            };
            let kind = if p.overlay { "overlay " } else { "" };
            let what = match &p.entry {
                None => "not in the action table".to_string(),
                Some(e) => {
                    let mut flags = vec![];
                    if e.full_body {
                        flags.push("full body");
                    }
                    if e.locked {
                        flags.push("locked");
                    }
                    if e.ambient {
                        flags.push("loops");
                    }
                    let inputs: Vec<String> =
                        e.inputs.iter().map(|(k, v)| format!("{k}={v}")).collect();
                    let target = match (&e.clip, &e.state, &e.request) {
                        (Some(c), _, _) => format!("clip {c}"),
                        (None, Some(st), _) => format!("network state {st}"),
                        (None, None, Some(rq)) => format!("request {rq}"),
                        (None, None, None) => "nothing".into(),
                    };
                    let target = if inputs.is_empty() || e.clip.is_some() {
                        target
                    } else {
                        format!("{target} with {}", inputs.join(", "))
                    };
                    if flags.is_empty() {
                        target
                    } else {
                        format!("{target} [{}]", flags.join(", "))
                    }
                }
            };
            println!("    {who} plays {kind}{} {when}: {what}", p.action);
        }
    }
}

/// `tor motions`: every animation your install's ability records name, the
/// abilities that play it, and the motion it is bound to. The grouping is
/// what makes one binding per animation enough: every ability with that
/// animation follows from the install, so the vocabulary's ability ids are
/// never written by hand.
fn motions(install: &Install, as_json: bool, all: bool) {
    // Abilities are named here, so this is the walk that indexes them.
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(install);
    let records = catalog.fields_starting_with(install, "abl.");
    let animations = swtor_combat_data::abilities::Animations::from_records(&records);
    let mut vocabulary = vocabulary();
    animations.fill(&mut vocabulary);
    let abilities: usize = animations.groups.iter().map(|g| g.abilities.len()).sum();
    if as_json {
        let rows: Vec<String> = animations
            .groups
            .iter()
            .map(|g| {
                let abilities: Vec<String> = g
                    .abilities
                    .iter()
                    .map(|(id, name)| {
                        format!("{{\"name\":{},\"id\":\"{:016x}\"}}", json::str(name), id.0)
                    })
                    .collect();
                format!(
                    "{{\"animation\":{},\"abilities\":[{}],\"motion\":{}}}",
                    json::str(&g.animation),
                    abilities.join(","),
                    vocabulary
                        .of_animation(&g.animation)
                        .map_or_else(|| "null".to_string(), |m| json::str(&m.id)),
                )
            })
            .collect();
        println!("[{}]", rows.join(","));
        return;
    }
    for group in &animations.groups {
        let motion = vocabulary
            .of_animation(&group.animation)
            .map_or("-", |m| m.id.as_str());
        println!("{} ({}): {motion}", group.animation, group.abilities.len());
        if all {
            for (_, name) in &group.abilities {
                println!("  {name}");
            }
        }
    }
    let bound = vocabulary
        .motions
        .iter()
        .filter(|m| !m.abilities.is_empty())
        .count();
    println!(
        "{} animations over {abilities} abilities, {} with no animation, {bound} motions bound; --all lists each animation's abilities",
        animations.groups.len(),
        animations.unanimated.len(),
    );
}

fn load_saved_companions(save: &str) -> Result<sim::companions::CompanionRoster, String> {
    let direct = std::path::PathBuf::from(save);
    let path = if direct.is_file() {
        direct
    } else if let Some(dir) = input::settings_dir() {
        let char_quests = dir.join("characters").join(format!("{save}.quests"));
        if char_quests.is_file() {
            char_quests
        } else {
            dir.join(save)
        }
    } else {
        direct
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read character save {}: {e}", path.display()))?;
    let (log, bad) = sim::quests::Log::from_text(&text);
    for line in bad {
        eprintln!("warning: {}: could not parse line: {line}", path.display());
    }
    Ok(log.companions().clone())
}

/// `tor companions`: every companion row in `chrCompanionInfo_Prototype`, the
/// origin class that lists it in `chrCompanionTable_Prototype`, the contact it
/// appears under, and its on-screen name. `--check` reports what did not
/// resolve instead of the list. `--character <save>` prints saved companion
/// state beside the roster.
fn companions(
    install: &Install,
    language: &str,
    as_json: bool,
    check: bool,
    character: Option<&str>,
) {
    let saved = character.map(|save| match load_saved_companions(save) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    });
    let catalog = swtor_world::catalog::PrototypeCatalog::new(install);
    let roster = swtor_story::companions::read(install, &catalog, language);
    for warning in &roster.warnings {
        eprintln!("warning: {warning}");
    }
    if check {
        companions_check(&roster);
        return;
    }
    if as_json {
        let rows: Vec<String> = roster
            .companions
            .iter()
            .map(|c| {
                let source = match c.class_source {
                    swtor_story::companions::ClassSource::Table => "table",
                    swtor_story::companions::ClassSource::FromName => "name",
                    swtor_story::companions::ClassSource::None => "none",
                };
                let classes: Vec<String> = c.classes.iter().map(|x| json::str(x)).collect();
                let saved_field = match saved.as_ref() {
                    Some(s) => match s.get(c.spec) {
                        Some(st) => {
                            let gear: Vec<String> =
                                st.gear.iter().map(|g| format!("\"{g:016x}\"")).collect();
                            format!(
                                ",\"saved\":{{\"unlocked\":{},\"influence\":{},\"role\":{},\"summoned\":{},\"gear\":[{}]}}",
                                st.unlocked,
                                st.influence,
                                json::str(st.role.as_str()),
                                st.summoned,
                                gear.join(",")
                            )
                        }
                        None => ",\"saved\":null".to_string(),
                    },
                    None => String::new(),
                };
                format!(
                    "{{\"spec\":\"{:016x}\",\"record\":{},\"classes\":[{}],\"class_source\":{},\"display\":{},\"short\":{},\"contact\":{}{}}}",
                    c.spec,
                    json::str(&c.record),
                    classes.join(","),
                    json::str(source),
                    c.display
                        .as_deref()
                        .map_or_else(|| "null".to_string(), json::str),
                    c.short
                        .as_deref()
                        .map_or_else(|| "null".to_string(), json::str),
                    c.contact
                        .as_deref()
                        .map_or_else(|| "null".to_string(), json::str),
                    saved_field,
                )
            })
            .collect();
        println!("[{}]", rows.join(","));
        return;
    }
    for c in &roster.companions {
        let base = format!(
            "{} | {} | {} | {}",
            c.record,
            c.display.as_deref().unwrap_or("-"),
            if c.classes.is_empty() {
                "-".to_string()
            } else {
                c.classes.join(",")
            },
            c.contact.as_deref().unwrap_or("-"),
        );
        if let Some(s) = saved.as_ref() {
            match s.get(c.spec) {
                Some(st) => {
                    let status = if !st.unlocked {
                        "locked"
                    } else if st.summoned {
                        "summoned"
                    } else {
                        "unlocked"
                    };
                    println!(
                        "{base} | {status} | inf={} | {} | gear={}",
                        st.influence,
                        st.role.as_str(),
                        st.gear.len()
                    );
                }
                None => println!("{base} | locked"),
            }
        } else {
            println!("{base}");
        }
    }
    if let Some(s) = saved.as_ref() {
        let unlocked = s.iter().filter(|c| c.unlocked).count();
        let active = s
            .summoned_id()
            .and_then(|id| roster.companions.iter().find(|c| c.spec == id))
            .and_then(|c| c.display.as_deref())
            .unwrap_or("none");
        println!(
            "{} companion rows, {} listed by an origin class, {} unlocked in save (active: {})",
            roster.companions.len(),
            roster.companions.iter().filter(|c| c.listed()).count(),
            unlocked,
            active
        );
    } else {
        println!(
            "{} companion rows, {} listed by an origin class",
            roster.companions.len(),
            roster.companions.iter().filter(|c| c.listed()).count()
        );
    }
}

/// What `tor companions --check` reports: how much of the roster resolved, and
/// one line for each row that did not.
fn companions_check(roster: &swtor_story::companions::Roster) {
    let total = roster.companions.len();
    let count = |f: &dyn Fn(&swtor_story::companions::Companion) -> bool| {
        roster.companions.iter().filter(|c| f(c)).count()
    };
    println!("{total} rows in chrCompanionInfo_Prototype");
    println!("{} rows in chrCompanionTable_Prototype", roster.class_rows);
    println!(
        "  {} have an NPC record name",
        count(&|c| !c.record.starts_with("0x"))
    );
    println!(
        "  {} have an on-screen name, each from its NPC record's own string table",
        count(&|c| c.display.is_some())
    );
    println!(
        "  {} have a short name from the companion name tables",
        count(&|c| c.short.is_some())
    );
    println!(
        "  {} have a contact record",
        count(&|c| c.contact.is_some())
    );
    println!("  {} are listed by an origin class", count(&|c| c.listed()));
    // A companion that rejoined in a later expansion has a second NPC record
    // under `npc.companion.alliance.*`, so one on-screen name can sit on more
    // than one row. Report those rather than hiding them.
    let mut by_name: std::collections::BTreeMap<String, Vec<&str>> =
        std::collections::BTreeMap::new();
    for c in &roster.companions {
        if let Some(name) = c.display.as_deref() {
            by_name.entry(name.to_string()).or_default().push(&c.record);
        }
    }
    let shared: Vec<(&String, &Vec<&str>)> =
        by_name.iter().filter(|(_, rows)| rows.len() > 1).collect();
    for (name, rows) in &shared {
        println!("same name  {name}: {}", rows.join(", "));
    }
    println!("{} names appear on more than one row", shared.len());
    let mut problems = 0;
    for c in &roster.companions {
        if c.record.starts_with("0x") {
            println!("no record  {:#018x}", c.spec);
            problems += 1;
        }
        if c.display.is_none() {
            println!("no name    {}", c.record);
            problems += 1;
        }
        if c.classes.is_empty() {
            println!("no class   {}", c.record);
            problems += 1;
        }
    }
    println!("{problems} unresolved values");
}

/// The install when there is one, for a command that can also work from loose
/// files: no message and no exit when it is absent.
fn maybe_install(names: Option<&str>) -> Option<Install> {
    let root = Install::find()?;
    let mut i = Install::open(&root).ok()?;
    if let Some(d) = names {
        let n = i.load_names(&std::fs::read_to_string(d).ok()?);
        eprintln!("{n} names loaded");
    }
    Some(i)
}

/// Whether the install holds a blend by this name.
fn holds_blend(i: &Install, name: &str) -> bool {
    let path = fmt_swtor::envmat::path(name);
    i.content_key(hash::file_hash(&hash::game_path(&path)))
        .is_some()
}

/// The environment blends an area names, in the order its settings count
/// them, with the two textures and the numbers of each.
fn envmats(i: &Install, id: &str) {
    use fmt_swtor::envmat;
    let Some(Ok(bytes)) = i.read(&format!("/resources/world/areas/{id}/area.dat")) else {
        println!("/resources/world/areas/{id}/area.dat is not in the install");
        return;
    };
    let names = envmat::names(&bytes, |n| holds_blend(i, n));
    println!(
        "{id}: {} environment blends, counted from zero",
        names.len()
    );
    for (index, name) in names.iter().enumerate() {
        match i.read(&envmat::path(name)) {
            Some(Ok(blend)) => match envmat::Environment::read(&blend) {
                Ok(e) => {
                    let p1 = e.params1.as_ref().map(|p| p.join(", ")).unwrap_or_default();
                    let p2 = e.params2.as_ref().map(|p| p.join(", ")).unwrap_or_default();
                    println!("  {index:>2}  {name}");
                    println!(
                        "      diffuse {}",
                        e.blend_diffuse.as_deref().unwrap_or("-")
                    );
                    println!("      normal  {}", e.blend_normal.as_deref().unwrap_or("-"));
                    println!(
                        "      params1 {p1}  params2 {p2}  crevice {}",
                        e.crevice_map
                    );
                }
                Err(err) => println!("  {index:>2}  {name}: {err}"),
            },
            _ => println!(
                "  {index:>2}  {name}: {} is not in the install",
                envmat::path(name)
            ),
        }
    }
}

/// Every named area and the blends it lists.
fn envmats_areas(i: &Install) {
    let text = std::fs::read_to_string("data/areas.txt").unwrap_or_default();
    for line in text.lines() {
        let mut parts = line.split('\t');
        let (Some(id), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some(Ok(bytes)) = i.read(&format!("/resources/world/areas/{id}/area.dat")) else {
            continue;
        };
        let names = fmt_swtor::envmat::names(&bytes, |n| holds_blend(i, n));
        if names.is_empty() {
            continue;
        }
        let listed: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(n, name)| format!("{n}={name}"))
            .collect();
        println!("{name}: {}", listed.join(", "));
    }
}

fn open(names: Option<&str>) -> Install {
    let root = Install::find().unwrap_or_else(|| {
        eprintln!("no game install found; set OPENHERO_GAME_DIR");
        std::process::exit(1)
    });
    let mut i = Install::open(&root).unwrap_or_else(|e| {
        eprintln!("{}: {e}", root.display());
        std::process::exit(1)
    });
    if let Some(d) = names {
        let n = i.load_names(&std::fs::read_to_string(d).expect("hash dictionary"));
        eprintln!("{n} names loaded");
    }
    i
}

/// `tor addon`: lists the addons in the override folder, or turns one on or
/// off. It reads only that folder and the saved profile, not the game.
fn addon(args: &[String]) -> Result<String, String> {
    let dir = tor_vfs::overrides::default_dir().ok_or("there is no override folder here")?;
    let path = tor_vfs::profile::default_path().ok_or("there is no settings folder here")?;
    addon_in(&dir, &path, args)
}

fn addon_in(
    dir: &std::path::Path,
    path: &std::path::Path,
    args: &[String],
) -> Result<String, String> {
    use tor_vfs::{package, profile::Profile};
    let (mut profile, problems) = Profile::load(path);
    let found = package::scan(dir, &profile);
    match args {
        [] => {
            let mut out = String::new();
            for p in &problems {
                out += &format!(
                    "notice: {}: line {}: {}\n",
                    path.display(),
                    p.line,
                    p.message
                );
            }
            for n in &found.notices {
                let kind = if n.is_warning() { "notice" } else { "note" };
                out += &format!("{kind}: {}\n", n.describe());
            }
            for (state, list) in [("on", &found.packages), ("off", &found.off)] {
                for p in list {
                    out += &format!("{state:>3}  {}  {}\n", p.id(), p.manifest.name);
                }
            }
            if found.packages.is_empty() && found.off.is_empty() {
                out += &format!("no addons to play with in {}\n", dir.display());
            }
            Ok(out)
        }
        [state, id] if state == "on" || state == "off" => {
            let on = state == "on";
            // One that is on but left out (something it needs is missing) is
            // there too, so ask with everything on.
            let there = package::scan(dir, &{
                let mut only = Profile::default();
                only.set(id, false);
                only
            });
            if !there.off.iter().any(|p| p.id() == id) {
                return Err(format!("no addon {id} in {}", dir.display()));
            }
            profile.set(id, on);
            profile
                .save(path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let mut out = format!("{id} is now {state}\n");
            // Turning one off can take others with it, and one turned on may
            // still not load.
            for n in package::scan(dir, &profile).notices {
                if n.is_warning() {
                    out += &format!("notice: {}\n", n.describe());
                }
            }
            Ok(out)
        }
        _ => usage(),
    }
}

/// What `tor check` says the addons carry: how many record overlays and look
/// files were read, or nothing at all when they carry neither.
fn mod_files(overlays: usize, looks: usize) -> Option<String> {
    if overlays == 0 && looks == 0 {
        return None;
    }
    Some(format!("{overlays} record overlays, {looks} look files"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `tor <command> --help`: that command's own line, rather than reading the
    // flag as the id the command takes.
    if let Some(command) = args.first()
        && args.iter().skip(1).any(|a| a == "--help" || a == "-h")
    {
        let lines = command_usage(command);
        if !lines.is_empty() {
            for line in &lines {
                println!("{line}");
            }
            std::process::exit(0);
        }
    }
    let flag = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .map(|s| s.as_str())
    };
    match args.first().map(|s| s.as_str()) {
        Some("--help" | "-h") => help(),
        Some("--version" | "-V") => version(),
        Some("hash") => {
            let p = args.get(1).unwrap_or_else(|| usage());
            println!("{:016x}  {p}", hash::file_hash(p));
        }
        Some("ls") => {
            let filter = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .map(|s| s.to_ascii_lowercase());
            let i = open(flag("--names"));
            let mut rows: Vec<_> = i
                .iter()
                .map(|(h, l)| (i.name(*h).map(str::to_string), *h, l.clone()))
                .collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            for (name, h, l) in rows {
                let shown = name.clone().unwrap_or_else(|| format!("{h:016x}"));
                if filter
                    .as_ref()
                    .is_some_and(|f| !shown.to_ascii_lowercase().contains(f))
                {
                    continue;
                }
                println!(
                    "{:>10}  {:?}  {}  [{}]",
                    l.entry.size,
                    l.entry.compression,
                    shown,
                    i.archive_path(l.archive)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                );
            }
            for (h, o) in i.overridden() {
                let shown = i
                    .name(h)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{h:016x}"));
                if filter
                    .as_ref()
                    .is_some_and(|f| !shown.to_ascii_lowercase().contains(f))
                {
                    continue;
                }
                println!(
                    "{:>10}  Loose  {}  [override: {}]",
                    o.size,
                    shown,
                    o.display_path()
                );
            }
            eprintln!("{} entries", i.len());
        }
        Some("extract") => {
            let p = args.get(1).unwrap_or_else(|| usage());
            let i = open(None);
            // A path, or a file's 16-hex-digit hash when it has no known name.
            let by_hash = (p.len() == 16)
                .then(|| u64::from_str_radix(p, 16).ok())
                .flatten();
            let data = by_hash
                .map_or_else(|| i.read(p), |h| i.read_hash(h))
                .unwrap_or_else(|| {
                    eprintln!("{p}: not in any archive");
                    std::process::exit(1)
                })
                .unwrap_or_else(|e| {
                    eprintln!("{p}: {e}");
                    std::process::exit(1)
                });
            let out = PathBuf::from(flag("--out").unwrap_or("tor-artifacts/extract"))
                .join(p.trim_start_matches('/'));
            std::fs::create_dir_all(out.parent().unwrap()).unwrap();
            std::fs::write(&out, &data).unwrap();
            println!("{} bytes -> {}", data.len(), out.display());
        }
        Some("scpt") => {
            let what = args.get(1).unwrap_or_else(|| usage());
            let show_strings = args.iter().any(|a| a == "--strings");
            let show_gom = args.iter().any(|a| a == "--gom");
            let i = open(None);
            let data = if let Ok(bytes) = std::fs::read(what) {
                bytes
            } else {
                let hex = what.strip_prefix("0x").or_else(|| what.strip_prefix("0X"));
                let by_hash = if hex.is_none() && what.len() == 16 {
                    u64::from_str_radix(what, 16).ok()
                } else {
                    None
                };
                if let Some(h) = by_hash {
                    i.read_hash(h)
                        .unwrap_or_else(|| {
                            eprintln!("{what}: not in any archive");
                            std::process::exit(1)
                        })
                        .unwrap_or_else(|e| {
                            eprintln!("{what}: {e}");
                            std::process::exit(1)
                        })
                } else if let Some(h) = hex.and_then(|s| u64::from_str_radix(s, 16).ok()) {
                    // Compiled scripts are stored under their id in decimal, with no extension.
                    let path = format!("/resources/systemgenerated/compilednative/{h}");
                    i.read(&path)
                        .or_else(|| i.read_hash(h))
                        .unwrap_or_else(|| {
                            eprintln!("{what}: not found as {path} or archive hash");
                            std::process::exit(1)
                        })
                        .unwrap_or_else(|e| {
                            eprintln!("{what}: {e}");
                            std::process::exit(1)
                        })
                } else {
                    i.read(what)
                        .unwrap_or_else(|| {
                            eprintln!("{what}: not in any archive");
                            std::process::exit(1)
                        })
                        .unwrap_or_else(|e| {
                            eprintln!("{what}: {e}");
                            std::process::exit(1)
                        })
                }
                .into_owned()
            };
            let dec = fmt_swtor::scpt::decode(&data).unwrap_or_else(|e| {
                eprintln!("{what}: {e}");
                std::process::exit(1)
            });
            println!(
                "SCPT v{}.{} id=0x{:016x} scripts={} encrypted={} payload={}B strings={} fn_hashes={} gom_ids={} code_offset={:?} code_len={} relocations={}",
                dec.version_major,
                dec.version_minor,
                dec.script_id,
                dec.script_count,
                dec.encrypted,
                dec.payload_len,
                dec.strings.len(),
                dec.function_hashes.len(),
                dec.gom_ids.len(),
                dec.code_offset,
                dec.code_len,
                dec.relocation_sites,
            );
            if show_strings {
                for (idx, s) in dec.strings.iter().enumerate() {
                    println!("  str[{idx}]: {s:?}");
                }
            }
            if show_gom {
                for id in &dec.gom_ids {
                    println!("  gom: 0x{id:016x}");
                }
            }
        }
        Some("gom") => {
            let prefix = args.get(1).filter(|a| !a.starts_with("--")).cloned();
            let all = args.iter().any(|a| a == "--all");
            let find = flag("--find").and_then(|v| v.parse::<i64>().ok());
            gom(
                &open(flag("--names")),
                prefix.as_deref(),
                flag("--show"),
                all,
                find,
            );
        }
        Some("quest") => {
            let spec = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .map(String::as_str);
            let lang = flag("--lang").unwrap_or("en-us");
            if args.iter().any(|a| a == "--check") {
                reachability::show(
                    &open(flag("--names")),
                    lang,
                    args.iter().any(|a| a == "--json"),
                    row_limit(flag("--limit")),
                );
                return;
            }
            missions(
                &open(flag("--names")),
                spec,
                args.iter().any(|a| a == "--list"),
                flag("--list"),
                flag("--tick"),
                lang,
                flag("--limit").and_then(|v| v.parse().ok()).unwrap_or(200),
                args.iter().any(|a| a == "--walk"),
                args.windows(2)
                    .filter(|w| w[0] == "--kill")
                    .map(|w| w[1].as_str())
                    .collect(),
                flag("--at").and_then(|v| v.parse().ok()),
            );
        }
        Some("planet") => {
            let name = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .unwrap_or_else(|| usage());
            let areas: Vec<u64> = args
                .windows(2)
                .filter(|w| w[0] == "--area")
                .map(|w| w[1].parse().unwrap_or_else(|_| usage()))
                .collect();
            planet::show(
                &open(flag("--names")),
                name,
                &areas,
                flag("--lang").unwrap_or("en-us"),
                args.iter().any(|a| a == "--json"),
                row_limit(flag("--limit")),
            );
        }
        Some("diff") => {
            let (Some(old), Some(new)) = (args.get(1), args.get(2)) else {
                usage()
            };
            report_diff::show(
                old,
                new,
                args.iter().any(|a| a == "--fail-on-regression"),
                row_limit(flag("--limit")),
            );
        }
        Some("story") => {
            let class = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .map_or("jedi_knight", String::as_str);
            story::show(
                &open(flag("--names")),
                class,
                flag("--lang").unwrap_or("en-us"),
                args.iter().any(|a| a == "--steps"),
            );
        }
        Some("phase-trace") => {
            let which = args
                .iter()
                .skip(1)
                .find(|a| !a.starts_with("--"))
                .and_then(|s| s.parse::<u8>().ok());
            phase_trace::run(
                &open(flag("--names")),
                which,
                flag("--lang").unwrap_or("en-us"),
            );
        }
        Some("faction-trace") => {
            let which = args
                .iter()
                .skip(1)
                .find(|a| !a.starts_with("--"))
                .and_then(|s| s.parse::<u8>().ok());
            faction_trace::run(
                &open(flag("--names")),
                which,
                flag("--lang").unwrap_or("en-us"),
            );
        }
        Some("cnv") => {
            let what = args.get(1).unwrap_or_else(|| usage());
            let text = args.iter().any(|a| a == "--text");
            conversation(
                &open(flag("--names")),
                what,
                text,
                flag("--lang").unwrap_or("en-us"),
            );
        }
        Some("str") => {
            let what = args.get(1).unwrap_or_else(|| usage());
            let lang = flag("--lang").unwrap_or("en-us");
            strings(&open(flag("--names")), what, lang);
        }
        Some("area") => {
            let id = args.get(1).unwrap_or_else(|| usage());
            area(&open(flag("--names")), id);
        }
        Some("areas") => {
            let install = open(flag("--names"));
            if args.iter().any(|a| a == "--levels") {
                areas::levels(&install);
            } else {
                areas::show(&install, args.iter().any(|a| a == "--all"));
            }
        }
        Some("lights") => {
            let install = open(flag("--names"));
            let as_json = args.iter().any(|a| a == "--json");
            if args.iter().any(|a| a == "--areas") {
                lights::areas(&install, as_json);
            } else {
                let id = args
                    .get(1)
                    .filter(|a| !a.starts_with("--"))
                    .unwrap_or_else(|| usage());
                lights::show(&install, id, as_json);
            }
        }
        Some("water") => {
            let id = args.get(1).unwrap_or_else(|| usage());
            water::show(&open(flag("--names")), id);
        }
        Some("lamps") => {
            let id = args.get(1).unwrap_or_else(|| usage());
            lamps::show(&open(flag("--names")), id);
        }
        Some("materials") => {
            let id = args.get(1).unwrap_or_else(|| usage());
            let as_json = args.iter().any(|a| a == "--json");
            let budget = flag("--budget")
                .and_then(|v| v.parse::<f64>().ok())
                .map(|mtexels| (mtexels * 1_000_000.0) as usize);
            coverage::show(&open(flag("--names")), id, as_json, budget);
        }
        Some("occlusion") => {
            let id = args.get(1).unwrap_or_else(|| usage());
            occlusion::show(
                &open(flag("--names")),
                id,
                occlusion::Ask {
                    eye: flag("--eye"),
                    look: flag("--look"),
                    fov: flag("--fov"),
                    sweep: args.iter().any(|a| a == "--sweep"),
                    step: flag("--step"),
                    json: args.iter().any(|a| a == "--json"),
                },
            );
        }
        Some("spawners") => {
            let id = args.get(1).unwrap_or_else(|| usage());
            spawners::show(
                &open(flag("--names")),
                id,
                args.iter().any(|a| a == "--json"),
            );
        }
        Some("arena") => {
            let id = args.get(1).unwrap_or_else(|| usage());
            arena::show(
                &open(flag("--names")),
                id,
                args.iter().any(|a| a == "--json"),
            );
        }
        Some("walk") => {
            let id = args.get(1).filter(|a| !a.starts_with("--"));
            let ask = walk::Ask {
                id: id.unwrap_or_else(|| usage()).clone(),
                steps: flag("--steps").and_then(|v| v.parse().ok()).unwrap_or(40),
                heading: flag("--heading").and_then(|v| v.parse().ok()),
                stride: flag("--stride").and_then(|v| v.parse().ok()).unwrap_or(0.1),
                json: args.iter().any(|a| a == "--json"),
            };
            walk::show(&open(flag("--names")), &ask);
        }
        Some("terrain") => {
            let id = args.get(1).filter(|a| !a.starts_with("--"));
            terrain::show(
                &open(flag("--names")),
                &terrain::Ask {
                    id: id.unwrap_or_else(|| usage()).clone(),
                    json: args.iter().any(|a| a == "--json"),
                    tiles: args.iter().any(|a| a == "--tiles"),
                },
            );
        }
        Some("classes") => {
            let install = open(flag("--names"));
            let lang = flag("--lang").unwrap_or("en-us");
            let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
            let roster = swtor_combat_data::classes::ClassRoster::load(&install, &catalog, lang);
            println!(
                "{} base classes, {} advanced classes, {} disciplines:",
                roster.base_classes.len(),
                roster.advanced_classes.len(),
                roster.disciplines.len()
            );
            for c in &roster.base_classes {
                println!("  class {:<15} {}", c.key, c.display_name);
                for a in roster
                    .advanced_classes
                    .iter()
                    .filter(|a| a.story_class_id == c.id)
                {
                    println!("    adv {:<13} {}", a.key, a.display_name);
                }
            }
        }
        Some("species") => {
            let install = open(flag("--names"));
            let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
            match swtor_world::creator::species_table(&install, &catalog) {
                Some(table) => {
                    println!("{} species:", table.entries.len());
                    for s in &table.entries {
                        println!("  {:<22} scale {:.2}", s.name, s.scale);
                    }
                }
                None => eprintln!("chrSpeciesScalePrototype not found in install"),
            }
        }
        Some("coverage") => {
            let id = args.get(1).unwrap_or_else(|| usage());
            content::show(
                &open(flag("--names")),
                id,
                args.iter().any(|a| a == "--json"),
            );
        }
        Some("clip") => {
            let what = args.get(1).unwrap_or_else(|| usage());
            let mut install = open(flag("--names"));
            clip(
                &mut install,
                what,
                flag("--skeleton").unwrap_or(swtor_world::clips::SKELETON),
                args.iter().any(|a| a == "--json"),
                flag("--names"),
            );
        }
        Some("outfit") => {
            let what = args.get(1).unwrap_or_else(|| usage());
            outfit::show(
                &open(flag("--names")),
                what,
                args.iter().any(|a| a == "--json"),
            );
        }
        Some("creator") => creator(&open(flag("--names")), flag("--body"), flag("--species")),
        Some("probe") => {
            let preset = flag("--preset")
                .map(PathBuf::from)
                .or_else(|| std::env::var("OPENHERO_PRESET").ok().map(PathBuf::from))
                .unwrap_or_else(|| swtor_world::preset::path(swtor_world::preset::SHIP));
            let code = probe::run(probe::Ask {
                preset,
                out: PathBuf::from(flag("--out").unwrap_or("tor-artifacts/demo")),
                area: args.get(1).filter(|a| !a.starts_with("--")).cloned(),
                conversation: flag("--cnv").map(str::to_string),
                names: flag("--names").map(str::to_string),
            });
            if code != 0 {
                std::process::exit(code);
            }
        }
        Some("face") => {
            let what = args.get(1).unwrap_or_else(|| usage());
            face::show(
                maybe_install(flag("--names")).as_ref(),
                &face::Ask {
                    what: what.clone(),
                    actor: flag("--actor").map(str::to_string),
                    json: args.iter().any(|a| a == "--json"),
                },
            );
        }
        Some("cloth") => {
            let what = args.get(1).unwrap_or_else(|| usage());
            let install = open(flag("--names"));
            cloth::show(
                &install,
                &cloth::Ask {
                    what: what.clone(),
                    skeleton: flag("--skeleton")
                        .unwrap_or(swtor_world::clips::SKELETON)
                        .to_string(),
                    seconds: flag("--seconds")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(2.0),
                },
            );
        }
        Some("skin") => {
            let what = args.get(1).unwrap_or_else(|| usage());
            skin::show(
                maybe_install(flag("--names")).as_ref(),
                &skin::Ask {
                    what: what.clone(),
                    json: args.iter().any(|a| a == "--json"),
                },
            );
        }
        Some("palette") => {
            let install = open(flag("--names"));
            let all = args.iter().any(|a| a == "--all");
            match (flag("--area"), args.iter().any(|a| a == "--areas")) {
                (Some(id), _) => palette::area(&install, id, all),
                (None, true) => palette::areas(&install, all),
                (None, false) => {
                    let name = args.get(1).unwrap_or_else(|| usage());
                    palette::show(&install, name);
                }
            }
        }
        Some("envmats") => {
            let install = open(flag("--names"));
            if args.iter().any(|a| a == "--areas") {
                envmats_areas(&install);
            } else {
                let id = args.get(1).unwrap_or_else(|| usage());
                envmats(&install, id);
            }
        }
        Some("dds") => {
            let path = args.get(1).unwrap_or_else(|| usage());
            dds(&open(flag("--names")), path);
        }
        Some("ui") => {
            // With --profile the first word names an element, not a picture.
            let profiles = args.iter().any(|a| a == "--profile");
            let only = if profiles {
                None
            } else {
                args.get(1).filter(|a| !a.starts_with("--")).map(|a| {
                    u64::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or_else(|_| {
                        eprintln!("{a}: a picture is named by its 16 hex digits");
                        std::process::exit(2)
                    })
                })
            };
            ui(
                &open(flag("--names")),
                UiOptions {
                    only,
                    json: args.iter().any(|a| a == "--json"),
                    sheet: flag("--sheet").map(str::to_string),
                    tile: flag("--tile").and_then(|v| v.parse().ok()),
                    columns: flag("--columns").and_then(|v| v.parse().ok()),
                    skip: flag("--skip").and_then(|v| v.parse().ok()),
                    limit: flag("--limit").and_then(|v| v.parse().ok()),
                    check: args.iter().any(|a| a == "--check"),
                    numbered: args.iter().any(|a| a == "--numbered"),
                    profile: args.iter().any(|a| a == "--profile"),
                    // The first word that is not a flag names the element.
                    element: if profiles {
                        args.iter()
                            .skip(1)
                            .find(|word| !word.starts_with("--"))
                            .cloned()
                    } else {
                        None
                    },
                },
            );
        }
        Some("gfx") => {
            gfx(
                &open(flag("--names")),
                args.get(1)
                    .filter(|a| !a.starts_with("--"))
                    .map(String::as_str),
                args.iter().any(|a| a == "--json"),
                args.iter().any(|a| a == "--images"),
                args.iter().any(|a| a == "--layout"),
                args.iter().any(|a| a == "--link"),
                args.iter().any(|a| a == "--imports"),
                args.iter().any(|a| a == "--check"),
            );
        }
        Some("ability") => {
            let spec = args.get(1).unwrap_or_else(|| usage());
            ability(
                &open(flag("--names")),
                spec,
                args.iter().any(|a| a == "--json"),
                args.iter().any(|a| a == "--actions"),
                args.iter().any(|a| a == "--fields"),
            );
        }
        Some("loadout") => {
            let spec = args.get(1).unwrap_or_else(|| usage());
            loadout(
                &open(flag("--names")),
                spec,
                args.iter().any(|a| a == "--all"),
                args.iter().any(|a| a == "--sim"),
                flag("--discipline"),
            );
        }
        Some("combat") => {
            let spec = args.get(1).filter(|a| !a.starts_with("--"));
            combat(
                &open(flag("--names")),
                spec.map(String::as_str),
                args.iter().any(|a| a == "--json"),
                args.iter().any(|a| a == "--definition"),
            );
        }
        Some("companions") => {
            companions(
                &open(flag("--names")),
                flag("--lang").unwrap_or("en-us"),
                args.iter().any(|a| a == "--json"),
                args.iter().any(|a| a == "--check"),
                flag("--character"),
            );
        }
        Some("companion") => {
            if args.iter().any(|a| a == "--sim") {
                let role = flag("--role").unwrap_or("dps");
                let stance = flag("--stance").unwrap_or("follow");
                let rank = flag("--rank")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(1);
                let ticks = flag("--ticks")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(20);
                companion_sim::run_sim(role, stance, rank, ticks);
            } else if let Some(spec) = flag("--outfit") {
                let equip: Vec<String> = args
                    .windows(2)
                    .filter(|&w| w[0] == "--equip")
                    .map(|w| w[1].clone())
                    .collect();
                companion_outfit::run_outfit(
                    &open(flag("--names")),
                    spec,
                    &equip,
                    flag("--lang").unwrap_or("en-us"),
                    args.iter().any(|a| a == "--json"),
                );
            } else {
                usage();
            }
        }
        Some("plays") => {
            let spec = args.get(1).unwrap_or_else(|| usage());
            plays(&open(flag("--names")), spec, flag("--weapon"));
        }
        Some("motions") => {
            motions(
                &open(flag("--names")),
                args.iter().any(|a| a == "--json"),
                args.iter().any(|a| a == "--all"),
            );
        }
        Some("clips") => {
            let install = open(flag("--names"));
            clip_survey(
                &install,
                flag("--folder").unwrap_or("humanoid/bmanew"),
                flag("--weapon"),
                flag("--list"),
            );
        }
        Some("sounds") => {
            // An ability's sounds: each effect's events, what they resolve
            // to, and, with --out <dir>, the sounds written as .ogg files.
            let spec = args.get(1).unwrap_or_else(|| usage());
            let install = open(flag("--names"));
            let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
            let started = std::time::Instant::now();
            let banks = match swtor_world::sfx::SoundBanks::load(&install.root) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1)
                }
            };
            println!(
                "{} events read in {:.1} s",
                banks.event_count(),
                started.elapsed().as_secs_f32()
            );
            let a = match swtor_combat_data::abilities::find(&install, &catalog, spec) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1)
                }
            };
            let out = flag("--out").map(std::path::PathBuf::from);
            for script in &a.scripts {
                let Ok(fields) = catalog.fields_by_name(&install, script) else {
                    continue;
                };
                println!("  {script}");
                for fx in fmt_swtor::gom::epp::read(&fields.fields).effects {
                    for event in swtor_world::sfx::all_effect_events(&install, &fx) {
                        let sets = banks.event(&event);
                        println!(
                            "    {event} (step {}): {} sounds, choices {:?}",
                            fx.step,
                            sets.len(),
                            sets.iter().map(Vec::len).collect::<Vec<_>>()
                        );
                        for (i, set) in sets.iter().enumerate() {
                            for (j, s) in set.iter().enumerate() {
                                match banks.ogg(&install, *s) {
                                    Ok(ogg) => {
                                        if let Some(dir) = &out {
                                            let _ = std::fs::create_dir_all(dir);
                                            let _ = std::fs::write(
                                                dir.join(format!("{event}_{i}_{j}.ogg")),
                                                &ogg,
                                            );
                                        }
                                        if j == 0 {
                                            println!(
                                                "      {} bytes of Ogg (source {}, bank {}, stream {})",
                                                ogg.len(),
                                                s.source,
                                                s.media_bank,
                                                s.stream_type
                                            );
                                        }
                                    }
                                    Err(e) => println!(
                                        "      source {} (bank {}, stream {}): {e}",
                                        s.source, s.media_bank, s.stream_type
                                    ),
                                }
                            }
                        }
                    }
                }
            }
        }
        Some("sound-events") => {
            // Looks Wwise events up in the sound banks: each one's layers
            // and variants, and with --decode whether the first variant of
            // every layer decodes to Ogg. Names come from the arguments or
            // from --file <path> (one per line).
            let install = open(None);
            let mut names: Vec<String> = args
                .iter()
                .skip(1)
                .filter(|a| !a.starts_with("--"))
                .filter(|a| flag("--file") != Some(a.as_str()))
                .cloned()
                .collect();
            if let Some(path) = flag("--file") {
                let text = std::fs::read_to_string(path).expect("event list");
                names.extend(
                    text.lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .map(String::from),
                );
            }
            let decode = args.iter().any(|a| a == "--decode");
            let banks = match swtor_world::sfx::SoundBanks::load(&install.root) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1)
                }
            };
            println!("{} events read", banks.event_count());
            for name in names {
                let layers = banks.event(&name);
                let stops = banks.event_stops(&name);
                if layers.is_empty() {
                    if stops.is_empty() {
                        println!("{name}\tNONE");
                    } else {
                        println!("{name}\tstops {stops:?}");
                    }
                    continue;
                }
                if args.iter().any(|a| a == "--detail") {
                    for l in banks.event_layers(&name) {
                        println!(
                            "  layer path {:08x?} choices {} repeat {:?} delay {} ms fade-in {} ms",
                            l.path,
                            l.choices.len(),
                            l.repeat,
                            l.delay_ms,
                            l.fade_in_ms
                        );
                    }
                }
                let sizes: Vec<usize> = layers.iter().map(Vec::len).collect();
                let status = if decode {
                    let ok = layers
                        .iter()
                        .all(|l| l.first().is_some_and(|s| banks.ogg(&install, *s).is_ok()));
                    if ok { "decodes" } else { "DECODE-FAILS" }
                } else {
                    "-"
                };
                println!(
                    "{name}\t{} layers\tchoices {sizes:?}\t{status}",
                    layers.len()
                );
            }
        }
        Some("sound-dump") => {
            // Raw bytes of each named event in the logic banks: the bank's
            // version, the event, each action, and the objects the actions
            // name, down three levels. For reading the bank layout.
            let install = open(None);
            let names: Vec<String> = args
                .iter()
                .skip(1)
                .filter(|a| !a.starts_with("--"))
                .cloned()
                .collect();
            let wanted: Vec<(u32, String)> = names
                .iter()
                .map(|n| (swtor_world::music::fnv1_32(n), n.clone()))
                .collect();
            let hex = |b: &[u8]| {
                b.iter()
                    .take(96)
                    .map(|x| format!("{x:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let assets = install.root.join("Assets");
            let mut archives: Vec<_> = std::fs::read_dir(&assets)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| {
                    n.contains("_bnk_") && !n.contains("_streamed_") && !n.contains("_audio_")
                })
                .collect();
            archives.sort();
            for name in archives {
                let Ok(bytes) = tor_vfs::myp::map(&assets.join(&name)) else {
                    continue;
                };
                let Ok(entries) = tor_vfs::myp::entries(&bytes) else {
                    continue;
                };
                for e in &entries {
                    if !tor_vfs::myp::read_prefix(&bytes, e, 4).is_ok_and(|h| &h[..] == b"BKHD") {
                        continue;
                    }
                    let Ok(data) = tor_vfs::myp::read(&bytes, e) else {
                        continue;
                    };
                    let Ok(bank) = fmt_swtor::wwise::read_bank(&data) else {
                        continue;
                    };
                    let by_id: std::collections::HashMap<u32, &fmt_swtor::wwise::Object> =
                        bank.objects.iter().map(|o| (o.id, o)).collect();
                    for (hash, ev_name) in &wanted {
                        let Some(ev) = by_id.get(hash) else { continue };
                        if ev.kind != 4 {
                            continue;
                        }
                        let body = &data[ev.offset..ev.offset + ev.len];
                        println!(
                            "{ev_name}: {name} bank {:08x} version {} layout {:?}",
                            bank.id, bank.version, bank.hirc_layout
                        );
                        println!("  event {:08x} kind 4: {}", ev.id, hex(body));
                        let count = body
                            .get(0..4)
                            .map_or(0, |w| u32::from_le_bytes(w.try_into().unwrap()))
                            as usize;
                        let mut frontier: Vec<(u32, usize)> = (0..count)
                            .filter_map(|i| body.get(4 + i * 4..8 + i * 4))
                            .map(|w| (u32::from_le_bytes(w.try_into().unwrap()), 1))
                            .collect();
                        let mut seen = std::collections::HashSet::new();
                        while let Some((id, depth)) = frontier.pop() {
                            if depth > 4 || !seen.insert(id) {
                                continue;
                            }
                            let Some(o) = by_id.get(&id) else {
                                println!(
                                    "{:width$}{id:08x}: not in this bank",
                                    "",
                                    width = depth * 2
                                );
                                continue;
                            };
                            let b = &data[o.offset..o.offset + o.len];
                            println!(
                                "{:width$}{id:08x} kind {} len {}: {}",
                                "",
                                o.kind,
                                o.len,
                                hex(b),
                                width = depth * 2
                            );
                            if o.kind == 3 && b.len() >= 6 {
                                frontier.push((
                                    u32::from_le_bytes(b[2..6].try_into().unwrap()),
                                    depth + 1,
                                ));
                            } else if matches!(o.kind, 5 | 6 | 9) {
                                for pos in 0..b.len().saturating_sub(3) {
                                    let v = u32::from_le_bytes(b[pos..pos + 4].try_into().unwrap());
                                    if v != o.id
                                        && by_id
                                            .get(&v)
                                            .is_some_and(|c| matches!(c.kind, 2 | 5 | 6 | 9))
                                    {
                                        frontier.push((v, depth + 1));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Some("weapons") => {
            // The weapon meshes each named NPC record carries.
            let install = open(flag("--names"));
            let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
            for name in args.iter().skip(1).filter(|a| !a.starts_with("--")) {
                match catalog.fields_by_name(&install, name) {
                    Ok(record) => {
                        let w = swtor_world::appearance::weapon_meshes_for_record(
                            &install, &catalog, &record, "bmf",
                        );
                        println!("{name}: melee {:?}, ranged {:?}", w.melee, w.ranged);
                    }
                    Err(error) => println!("{name}: {error}"),
                }
            }
        }
        Some("grep") => {
            let text = args.get(1).unwrap_or_else(|| usage());
            grep(&open(flag("--names")), text);
        }
        Some("scan") => {
            scan(&open(flag("--names")));
        }
        Some("addon") => match addon(&args[1..]) {
            Ok(said) => print!("{said}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        Some("saber") => match saber::run(&args[1..]) {
            Ok(said) => print!("{said}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        Some("check") => {
            let i = open(None);
            let notices = i.all_notices();
            for n in &notices {
                let kind = if n.is_warning() { "notice" } else { "note" };
                println!("{kind}: {}", n.describe());
            }
            if !i.addons().is_empty() {
                let shown: Vec<String> = i
                    .addons()
                    .iter()
                    .map(|(id, fp)| format!("{id} ({fp:016x})"))
                    .collect();
                println!(
                    "{} addons on, in load order: {}",
                    shown.len(),
                    shown.join(", ")
                );
            }
            let off = i.packages_off();
            if !off.is_empty() {
                let shown: Vec<&str> = off.iter().map(|p| p.id()).collect();
                println!("{} addons off: {}", shown.len(), shown.join(", "));
            }
            let look_files = i.looks().iter().map(|(_, files)| files.len()).sum();
            if let Some(line) = mod_files(i.overlays().len(), look_files) {
                println!("{line}");
            }
            // The last run's manifest, beside the cache, says what a patch changed.
            let saved = std::path::Path::new("tor-artifacts/manifest.txt");
            match std::fs::read_to_string(saved) {
                Ok(old) => {
                    let ch = i.changes_since(&old);
                    if ch.is_empty() {
                        println!("no archive changed since the last check");
                    }
                    for c in ch {
                        println!("{c}");
                    }
                }
                Err(_) => println!("first check: manifest saved"),
            }
            std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
            std::fs::write(saved, i.manifest()).unwrap();
            // Known files: a sample per kind of file, to catch format changes.
            let known_path = std::path::Path::new("tor-artifacts/known.txt");
            let mut warned = false;
            match std::fs::read_to_string(known_path) {
                Ok(old) => {
                    let findings = tor_vfs::known::check(&i, &tor_vfs::known::parse(&old));
                    let (warn, info): (Vec<_>, Vec<_>) =
                        findings.iter().partition(|f| f.is_warning());
                    for f in &warn {
                        println!("{}", f.describe(&i));
                    }
                    if !info.is_empty() {
                        println!(
                            "{} sampled files patched or gone (normal after an update)",
                            info.len()
                        );
                    }
                    warned = !warn.is_empty();
                    // Keep comparing against the last good sample until warnings are dealt with.
                    if !warned {
                        std::fs::write(
                            known_path,
                            tor_vfs::known::to_text(&tor_vfs::known::sample(&i)),
                        )
                        .unwrap();
                    }
                }
                Err(_) => {
                    let s = tor_vfs::known::sample(&i);
                    std::fs::write(known_path, tor_vfs::known::to_text(&s)).unwrap();
                    println!("known files recorded: {} samples", s.len());
                }
            }
            println!("{} archives, {} entries", i.archives.len(), i.len());
            if notices.iter().any(|n| n.is_warning()) || warned {
                std::process::exit(1);
            }
        }
        _ => usage(),
    }
}

/// A file's first four bytes as a label: text if printable, else hex.
fn magic_label(p: &[u8]) -> String {
    if p.len() >= 4 && p[..4].iter().all(|b| b.is_ascii_graphic()) {
        String::from_utf8_lossy(&p[..4]).into_owned()
    } else {
        p.iter().take(4).map(|b| format!("{b:02x}")).collect()
    }
}

/// Every entry's kind, by magic, and how the format readers do on them: a
/// check of the readers against a real install.
fn scan(i: &tor_vfs::Install) {
    use std::collections::BTreeMap;
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut unreadable: BTreeMap<String, usize> = BTreeMap::new();
    let (mut gr2_ok, mut gr2_bad, mut shown) = (0, 0, 0);
    let mut skeleton_shown = false;
    let mut gr2_suspect = 0;
    let (mut jba_ok, mut jba_odd, mut jba_shown) = (0, 0, 0);
    let (mut fxa_ok, mut fxe_ok, mut face_odd, mut face_bad, mut face_shown) = (0, 0, 0, 0, 0);
    let hashes = i.sweep_order();
    let name = |h: u64| {
        i.name(h)
            .map_or_else(|| format!("{h:016x}"), str::to_string)
    };
    for h in hashes {
        let prefix = match i.read_hash_prefix(h, 4) {
            Some(Ok(p)) => p,
            Some(Err(e)) => {
                let kind = format!("{e}")
                    .split(['(', ' ', '{'])
                    .next()
                    .unwrap_or("?")
                    .to_string();
                *unreadable.entry(kind).or_default() += 1;
                continue;
            }
            None => continue,
        };
        let label = magic_label(&prefix);
        *kinds.entry(label.clone()).or_default() += 1;
        // `.jba` clips have no magic: they start with a zero word.
        if label == "00000000"
            && let Some(Ok(bytes)) = i.read_hash(h)
            && bytes.iter().any(|b| *b != 0)
            && let Ok(clip) = fmt_swtor::jba::read(&bytes)
        {
            let pose = clip.pose_at(clip.length / 2.0);
            let unit = pose.iter().all(|(q, _)| {
                ((q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt() - 1.0).abs() < 0.01
            });
            let sane = (clip.fps == 15.0 || clip.fps == 30.0)
                && clip.length > 0.0
                && !clip.bones.is_empty();
            if sane && unit {
                jba_ok += 1;
            } else {
                jba_odd += 1;
            }
            if jba_shown < 4 {
                jba_shown += 1;
                println!(
                    "  jba {}: {:.2} s at {} fps, {} frames, {} bones, rotations unit length: {unit}",
                    name(h),
                    clip.length,
                    clip.fps,
                    clip.frames,
                    clip.bones.len()
                );
            }
        }
        if label == "GAWB" {
            match i
                .read_hash(h)
                .unwrap()
                .map_err(|e| e.to_string())
                .and_then(|b| fmt_swtor::gr2::read(&b).map_err(|e| e.to_string()))
            {
                Ok(m) => {
                    gr2_ok += 1;
                    let mut problems = m.problems();
                    if !m.skeleton.is_empty() && m.skeleton_mismatch() > 1e-3 {
                        problems.push(format!("bind matrices off by {:.3}", m.skeleton_mismatch()));
                    }
                    if !problems.is_empty() {
                        gr2_suspect += 1;
                        if gr2_suspect <= 5 {
                            println!("  gr2 {} SUSPECT: {}", name(h), problems.join("; "));
                        }
                    }
                    if !skeleton_shown && !m.skeleton.is_empty() {
                        skeleton_shown = true;
                        let bones: Vec<String> = m
                            .skeleton
                            .iter()
                            .map(|b| match b.parent {
                                Some(p) => format!("{} <- {}", b.name, m.skeleton[p as usize].name),
                                None => format!("{} (root)", b.name),
                            })
                            .collect();
                        println!("  skeleton {}: {}", name(h), bones.join(", "));
                    }
                    if shown < 5 {
                        shown += 1;
                        let v: usize = m.meshes.iter().map(|m| m.vertices.len()).sum();
                        let t: usize = m.meshes.iter().map(|m| m.indices.len() / 3).sum();
                        println!(
                            "  gr2 {}: {:?}, {} meshes, {v} vertices, {t} triangles, materials {:?}, {} bones",
                            name(h),
                            m.kind,
                            m.meshes.len(),
                            m.materials,
                            m.skeleton.len()
                                + m.meshes.iter().map(|m| m.bones.len()).sum::<usize>()
                        );
                    }
                }
                Err(e) => {
                    gr2_bad += 1;
                    println!("  gr2 {} NOT READ: {e}", name(h));
                }
            }
        }
        // A FaceFX archive is an actor or a conversation's anim set, and the
        // two layouts are told apart by which reader takes it.
        if label == "FACE" {
            let Some(Ok(bytes)) = i.read_hash(h) else {
                continue;
            };
            let actor = fmt_swtor::facefx::read_actor(&bytes);
            let set = fmt_swtor::facefx::read_anim_set(&bytes);
            match (actor, set) {
                (Ok(a), Err(_)) => {
                    fxa_ok += 1;
                    if a.bones.is_empty() {
                        face_odd += 1;
                    }
                    if face_shown < 4 {
                        face_shown += 1;
                        println!(
                            "  fxa {}: actor {:?}, {} bones, {} nodes, {} phonemes",
                            name(h),
                            a.name,
                            a.bones.len(),
                            a.nodes.len(),
                            a.phonemes.len()
                        );
                    }
                }
                (Err(_), Ok(s)) => {
                    fxe_ok += 1;
                    let anims: Vec<_> = s.anims().collect();
                    let curves: usize = anims.iter().map(|a| a.curves.len()).sum();
                    if anims.is_empty() {
                        face_odd += 1;
                    }
                    if face_shown < 4 {
                        face_shown += 1;
                        println!(
                            "  fxe {}: set {:?}, {} animations, {curves} curves",
                            name(h),
                            s.name,
                            anims.len()
                        );
                    }
                }
                (Ok(_), Ok(_)) => {
                    face_odd += 1;
                    println!("  face {}: reads as both an actor and an anim set", name(h));
                }
                (Err(actor_err), Err(set_err)) => {
                    face_bad += 1;
                    if face_bad <= 5 {
                        println!(
                            "  face {} NOT READ: actor: {actor_err}; anim set: {set_err}",
                            name(h)
                        );
                    }
                }
            }
        }
    }
    println!("kinds of file (by their first four bytes):");
    let mut by_count: Vec<_> = kinds.into_iter().collect();
    by_count.sort_by_key(|k| std::cmp::Reverse(k.1));
    for (k, n) in by_count.iter().take(25) {
        println!("  {n:>8}  {k}");
    }
    for (k, n) in &unreadable {
        println!("  {n:>8}  unreadable: {k}");
    }
    if jba_ok + jba_odd > 0 {
        println!(".jba: {jba_ok} read and sane, {jba_odd} read but odd");
    }
    if gr2_ok + gr2_bad > 0 {
        println!(".gr2: {gr2_ok} read ({gr2_suspect} with problems), {gr2_bad} not");
    }
    if fxa_ok + fxe_ok + face_bad > 0 {
        println!(
            ".face: {fxa_ok} actors and {fxe_ok} anim sets read ({face_odd} odd), {face_bad} not"
        );
    }
}

/// The install's game objects: schema check, counts by kind, and names
/// under a prefix.
/// Where one game object file sits: the index names it by path and the
/// sweep can only offer its hash.
enum Source {
    Path(String),
    Hash(u64),
}

impl Source {
    fn read<'a>(
        &self,
        i: &'a Install,
    ) -> Option<Result<std::borrow::Cow<'a, [u8]>, tor_vfs::myp::Error>> {
        match self {
            Source::Path(p) => i.read(p),
            Source::Hash(h) => i.read_hash(*h),
        }
    }
}

/// Every bucket file and every prototype file, found through the object
/// index when the install has one and by probing each entry's first bytes
/// when it does not.
///
/// The index is `PINF` and `PBCK`, which name every object and its kind and
/// every bucket file. Both sit in the archive `swtor_main_global_1.tor`, so
/// finding them reads the first bytes of that archive's 12,951 entries
/// rather than all 812,754.
fn gom_sources(i: &Install) -> (Vec<Source>, String) {
    use fmt_swtor::gom::pack;
    let (mut pinf, mut pbck) = (None, None);
    for (h, l) in i.iter() {
        let name = i
            .archive_path(l.archive)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !name.starts_with("swtor_main_global") {
            continue;
        }
        match i.read_hash_prefix(*h, 4) {
            Some(Ok(p)) if p.starts_with(b"PINF") => pinf = Some(*h),
            Some(Ok(p)) if p.starts_with(b"PBCK") => pbck = Some(*h),
            _ => {}
        }
    }
    if let (Some(p), Some(b)) = (pinf, pbck)
        && let Some(Ok(objects_bytes)) = i.read_hash(p)
        && let Some(Ok(buckets_bytes)) = i.read_hash(b)
        && let Ok(objects) = pack::objects(&objects_bytes)
        && let Ok(buckets) = pack::buckets(&buckets_bytes)
    {
        let mut sources: Vec<Source> = buckets
            .iter()
            .map(|name| Source::Path(pack::bucket_path(name)))
            .collect();
        let mut prototypes = 0usize;
        for o in objects.iter().filter(|o| o.is_prototype()) {
            prototypes += 1;
            sources.push(Source::Path(pack::prototype_path(o.id)));
        }
        return (
            sources,
            format!(
                "index: {} objects, {} buckets, {prototypes} prototype files",
                objects.len(),
                buckets.len()
            ),
        );
    }
    let mut sources = vec![];
    for h in i.sweep_order() {
        if let Some(Ok(p)) = i.read_hash_prefix(h, 4)
            && (p.starts_with(b"PBUK") || p.starts_with(b"PROT"))
        {
            sources.push(Source::Hash(h));
        }
    }
    (
        sources,
        String::from("sweep: the first bytes of every entry"),
    )
}

fn gom(
    i: &tor_vfs::Install,
    prefix: Option<&str>,
    show: Option<&str>,
    all: bool,
    find: Option<i64>,
) {
    let cap = if all { usize::MAX } else { 200 };
    use fmt_swtor::gom::{bucket, prototype, schema};
    use std::collections::{BTreeMap, HashMap};
    // Field id -> the schema's type byte, to check decoded fields against.
    let mut field_types: HashMap<u64, u8> = HashMap::new();
    let schema_bytes = i.read("/resources/systemgenerated/client.gom");
    if let Some(Ok(bytes)) = schema_bytes {
        match schema::read(&bytes) {
            Ok(recs) => {
                for r in &recs {
                    if let Some(t) = schema::field_type(r) {
                        field_types.insert(r.id, t);
                    }
                }
                let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
                let (mut enums_ok, mut enums_bad) = (0, 0);
                for r in &recs {
                    let k = schema::kind(r);
                    *kinds.entry(format!("{k:?}")).or_default() += 1;
                    if k == schema::Kind::Enum {
                        match schema::enum_values(r) {
                            Ok(_) => enums_ok += 1,
                            Err(_) => enums_bad += 1,
                        }
                    }
                }
                println!(
                    "schema: {} records {kinds:?}; enums read {enums_ok}, not {enums_bad}",
                    recs.len()
                );
            }
            Err(e) => println!("schema: not read: {e}"),
        }
    }
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let (mut buckets, mut prototypes, mut listed) = (0, 0, 0);
    let (mut decoded, mut undecoded, mut agree, mut disagree, mut unknown) = (0, 0, 0, 0, 0);
    let mut first_failure: Option<String> = None;
    let (sources, route) = gom_sources(i);
    println!("{route}");
    let mut tally = |kinds: &mut BTreeMap<String, usize>, n: &fmt_swtor::gom::Node| {
        *kinds.entry(n.kind().to_string()).or_default() += 1;
        if prefix.is_some_and(|p| n.name.starts_with(p)) {
            listed += 1;
            if listed <= cap {
                println!("  {:016x}  {}", n.id, n.name);
            }
        }
    };
    let mut check = |n: &fmt_swtor::gom::Node| match n.decode() {
        Ok(f) => {
            decoded += 1;
            for field in &f.fields {
                match field_types.get(&field.id) {
                    Some(t) if *t == field.kind => agree += 1,
                    Some(_) => disagree += 1,
                    None => unknown += 1,
                }
            }
            if show_name(show, n.name, n.id) {
                print_fields(n.name, Some(n.id), &f);
            }
            if let Some(want) = find {
                let mut path = vec![];
                find_int(&f.fields, want, &mut path, &mut |p| {
                    println!("  found in {} ({:016x}) at {p}", n.name, n.id)
                });
            }
        }
        Err(e) => {
            undecoded += 1;
            first_failure.get_or_insert_with(|| format!("{}: {e}", n.name));
        }
    };
    for source in sources {
        let Some(Ok(bytes)) = source.read(i) else {
            continue;
        };
        let Some(head) = bytes.get(..4) else {
            continue;
        };
        match head {
            b"PBUK" => {
                if let Ok(nodes) = bucket::read(&bytes) {
                    buckets += 1;
                    for n in &nodes {
                        tally(&mut kinds, n);
                        check(n);
                    }
                }
            }
            b"PROT" => {
                if let Ok(n) = prototype::read(&bytes) {
                    prototypes += 1;
                    tally(&mut kinds, &n);
                    check(&n);
                }
            }
            _ => {}
        }
    }
    if listed > cap {
        println!("  ... and {} more (--all lists them)", listed - cap);
    }
    let mut by: Vec<_> = kinds.into_iter().collect();
    by.sort_by_key(|k| std::cmp::Reverse(k.1));
    println!("{buckets} buckets, {prototypes} prototypes; objects by kind: {by:?}");
    println!(
        "fields: {decoded} objects decoded, {undecoded} not; field types: {agree} agree with the schema, \
         {disagree} disagree, {unknown} not in it"
    );
    if let Some(f) = first_failure {
        println!("  first not decoded: {f}");
    }
}

/// Reports each place `want` stands in `fields` (as an int, enum, or ref),
/// as a path of field ids.
fn find_int(
    fields: &[fmt_swtor::gom::fields::Field],
    want: i64,
    path: &mut Vec<String>,
    hit: &mut dyn FnMut(&str),
) {
    use fmt_swtor::gom::fields::Value;
    fn walk(v: &Value, want: i64, path: &mut Vec<String>, hit: &mut dyn FnMut(&str)) {
        match v {
            Value::Int(x) | Value::Enum(x) if *x == want => hit(&path.join(" > ")),
            Value::Ref(x) | Value::Ref2(x) if *x as i64 == want => hit(&path.join(" > ")),
            Value::List(items) => items.iter().for_each(|x| walk(x, want, path, hit)),
            Value::Map(m) => {
                for (k, x) in m {
                    path.push("(key)".into());
                    walk(k, want, path, hit);
                    path.pop();
                    walk(x, want, path, hit);
                }
            }
            Value::Object(f) => find_int(f, want, path, hit),
            _ => {}
        }
    }
    for f in fields {
        path.push(format!("{:016x}", f.id));
        walk(&f.value, want, path, hit);
        path.pop();
    }
}

/// Whether `--show` picks this object: by exact name, by name without its
/// `/n/n` suffix, or by id (decimal, as Jedipedia gives it, or 16 hex digits).
fn show_name(show: Option<&str>, name: &str, id: u64) -> bool {
    show.is_some_and(|s| {
        name == s
            || s.parse::<u64>() == Ok(id)
            || (s.len() == 16 && u64::from_str_radix(s, 16) == Ok(id))
            || (!s.contains('/') && name == s)
    })
}

/// A dump limit from the environment (`GOM_DEPTH`, `GOM_ITEMS`), else
/// `default`.
fn limit(var: &str, default: usize) -> usize {
    std::env::var(var)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// A record's own fields and actions, by name: what `--fields` and `--actions`
/// print, for an ability or for any other record an id named.
fn record_fields(
    install: &Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    name: &str,
    print_actions: bool,
    with_fields: bool,
) {
    match catalog.fields_by_name(install, name) {
        Ok(fields) => {
            if with_fields {
                // The record as stored: every id beside its type and value, so
                // a guessed field is checked on one record, not on a walk of
                // the whole GOM.
                for line in field_lines(name, None, &fields) {
                    println!("{line}");
                }
            }
            if print_actions {
                // Every action the rank holds, whatever it does, with its type
                // and parameters: a healing or over-time action's type is found
                // by reading an ability that does that, then named in
                // `ActionKinds`.
                for (kind, count) in fmt_swtor::gom::known::action_types(&fields.fields) {
                    println!("  action type {kind}: {count}");
                }
                for action in fmt_swtor::gom::known::actions(&fields.fields) {
                    let params: Vec<String> = action
                        .floats
                        .iter()
                        .map(|(key, value)| format!("{key}={value}"))
                        .collect();
                    println!("    type {}: {}", action.kind, params.join(" "));
                }
            }
        }
        Err(error) => eprintln!("{error}"),
    }
}

/// A record's fields, one line each: the header, then every field with its id,
/// type and value, indented by depth. An id `known::name` has worked out gets
/// its name beside it; one that has not prints bare, which is how a field is
/// named in the first place.
fn field_lines(name: &str, id: Option<u64>, f: &fmt_swtor::gom::fields::Fields) -> Vec<String> {
    use fmt_swtor::gom::fields::{Field, Value};
    fn line(v: &Value) -> String {
        match v {
            Value::Str(s) if s.len() > 60 => format!("{:?}...", &s[..s.floor_char_boundary(60)]),
            Value::List(items) => format!("list of {}", items.len()),
            Value::Map(entries) => format!("map of {}", entries.len()),
            Value::Object(fields) => format!("object of {} fields", fields.len()),
            Value::Ref(x) | Value::Ref2(x) => format!("ref {x:016x}"),
            other => format!("{other:?}"),
        }
    }
    fn walk(fields: &[Field], depth: usize, out: &mut Vec<String>) {
        for f in fields {
            let named =
                fmt_swtor::gom::known::name(f.id).map_or(String::new(), |n| format!(" ({n})"));
            out.push(format!(
                "  {:indent$}{:016x}{named} type {:#04x}: {}",
                "",
                f.id,
                f.kind,
                line(&f.value),
                indent = depth * 2
            ));
            match &f.value {
                Value::Object(inner) if depth < limit("GOM_DEPTH", 3) => {
                    walk(inner, depth + 1, out);
                }
                Value::List(items) if depth < limit("GOM_DEPTH", 3) => {
                    for item in items.iter().take(limit("GOM_ITEMS", 8)) {
                        match item {
                            Value::Object(inner) => walk(inner, depth + 1, out),
                            other => out.push(format!(
                                "  {:indent$}- {}",
                                "",
                                line(other),
                                indent = depth * 2 + 2
                            )),
                        }
                    }
                }
                Value::Map(entries) if depth < limit("GOM_DEPTH", 3) => {
                    for (k, v) in entries.iter().take(limit("GOM_ITEMS", 8)) {
                        out.push(format!(
                            "  {:indent$}{} =>  {}",
                            "",
                            line(k),
                            line(v),
                            indent = depth * 2 + 2
                        ));
                        match v {
                            Value::Object(inner) => walk(inner, depth + 2, out),
                            Value::List(items) => {
                                for item in items.iter().take(limit("GOM_ITEMS", 8)) {
                                    match item {
                                        Value::Object(inner) => walk(inner, depth + 2, out),
                                        other => out.push(format!(
                                            "  {:indent$}- {}",
                                            "",
                                            line(other),
                                            indent = depth * 2 + 4
                                        )),
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    let at = id.map_or(String::new(), |id| format!(" ({id:016x})"));
    out.push(format!("{name}{at}, class value {}:", f.class));
    walk(&f.fields, 0, &mut out);
    out
}

/// `field_lines`, then what a whole record means to the readers: a standard
/// table's levels, or an ability's numbers and damage actions.
fn print_fields(name: &str, id: Option<u64>, f: &fmt_swtor::gom::fields::Fields) {
    for line in field_lines(name, id, f) {
        println!("{line}");
    }
    if name == fmt_swtor::gom::known::STANDARD_DAMAGE
        || name == fmt_swtor::gom::known::STANDARD_HEALING
    {
        for (k, rows) in fmt_swtor::gom::known::StandardTable::from_fields(f).by_key {
            let first = rows.first().copied().unwrap_or_default();
            let last = rows.last().copied().unwrap_or_default();
            println!(
                "  table key {k}: {} levels, level {} = {} .. level {} = {}",
                rows.len(),
                first.0,
                first.1,
                last.0,
                last.1
            );
        }
    }
    if name.starts_with("abl.") {
        println!(
            "  as an ability: {:?}",
            fmt_swtor::gom::known::Ability::from_fields(f)
        );
        for d in fmt_swtor::gom::known::damage_actions(&f.fields) {
            println!("  damage action: {d:?}");
        }
    }
}

/// An area from the install: its rooms, assets and instances, read and
/// checked (every instance's asset should be in the area's list).
/// Every game object's id and name, from buckets and prototypes.
fn object_names(i: &tor_vfs::Install) -> std::collections::HashMap<u64, String> {
    use fmt_swtor::gom::{bucket, prototype};
    let mut out = std::collections::HashMap::new();
    for h in &i.sweep_order() {
        let Some(Ok(head)) = i.read_hash_prefix(*h, 4) else {
            continue;
        };
        if &head[..] != bucket::MAGIC && &head[..] != prototype::MAGIC {
            continue;
        }
        let Some(Ok(bytes)) = i.read_hash(*h) else {
            continue;
        };
        if &head[..] == bucket::MAGIC {
            for n in bucket::read(&bytes).unwrap_or_default() {
                out.insert(n.id, n.name.to_string());
            }
        } else if let Ok(n) = prototype::read(&bytes) {
            out.insert(n.id, n.name.to_string());
        }
    }
    out
}

/// Every quest in the install's buckets, decoded, by id.
fn quests(i: &tor_vfs::Install) -> std::collections::HashMap<u64, fmt_swtor::qst::Quest> {
    use fmt_swtor::gom::bucket;
    let mut out = std::collections::HashMap::new();
    for h in &i.sweep_order() {
        let Some(Ok(head)) = i.read_hash_prefix(*h, 4) else {
            continue;
        };
        if &head[..] != bucket::MAGIC {
            continue;
        }
        let Some(Ok(bytes)) = i.read_hash(*h) else {
            continue;
        };
        for n in bucket::read(&bytes).unwrap_or_default() {
            if n.kind() != "qst" {
                continue;
            }
            if let Some(q) = n.decode().ok().and_then(|f| fmt_swtor::qst::read(&f)) {
                out.insert(n.id, q);
            }
        }
    }
    out
}

/// Every conversation prototype in the install, decoded.
fn conversations(i: &tor_vfs::Install) -> Vec<(String, fmt_swtor::cnv::Conversation)> {
    use fmt_swtor::gom::prototype;
    let mut out = vec![];
    for h in &i.sweep_order() {
        let Some(Ok(head)) = i.read_hash_prefix(*h, 4) else {
            continue;
        };
        if &head[..] != prototype::MAGIC {
            continue;
        }
        let Some(Ok(bytes)) = i.read_hash(*h) else {
            continue;
        };
        let Ok(node) = prototype::read(&bytes) else {
            continue;
        };
        if node.kind() != "cnv" {
            continue;
        }
        if let Some(c) = node.decode().ok().and_then(|f| fmt_swtor::cnv::read(&f)) {
            out.push((node.name.to_string(), c));
        }
    }
    out
}

/// `tor quest <spec>`: a mission's steps and tasks; `--list [text]` the
/// missions whose name or title holds it; `--tick <record>` the tasks a
/// kill or an interaction with that record advances. No window, and no
/// game running.
#[allow(clippy::too_many_arguments)]
fn missions(
    i: &tor_vfs::Install,
    spec: Option<&str>,
    list: bool,
    text: Option<&str>,
    tick: Option<&str>,
    lang: &str,
    limit: usize,
    walk: bool,
    kills: Vec<&str>,
    at: Option<i64>,
) {
    use swtor_story::quests::Missions;
    use swtor_story::talk::PrototypeCatalog;
    let catalog = PrototypeCatalog::new(i);
    let all = Missions::load(i, &catalog, lang);
    let name_of = |id: u64| {
        catalog
            .name_by_id(i, id)
            .unwrap_or_else(|| format!("{id:016x}"))
    };
    if walk {
        let Some(spec) = spec else { usage() };
        let Some(found) = all.find(spec) else {
            eprintln!("no mission named {spec}; {} read", all.len());
            std::process::exit(1);
        };
        let Some(index) = all.iter().position(|m| m.id == found.id) else {
            return;
        };
        let label = |mission| all.by_index(mission).map_or("?", |m| m.label());
        let mut log = sim::quests::Log::default();
        all.take(&mut log, index);
        println!(
            "took {} ({})",
            label(index),
            all.by_index(index).unwrap().name
        );
        if let Some(step) = at
            && log.set_step(all.by_index(index).unwrap().id, step)
        {
            println!("set to step {step}");
        }
        for record in &kills {
            for change in all.record_kill(&mut log, record) {
                match change {
                    swtor_story::quests::Change::Tick {
                        mission,
                        step,
                        key,
                        count,
                        needed,
                    } => {
                        let task = all.task_text(mission, step, key).unwrap_or("(no line)");
                        println!(
                            "kill {record}: step {step} task {task} ({count}/{needed}){}",
                            if count >= needed { " done" } else { "" }
                        );
                    }
                    swtor_story::quests::Change::Advanced { mission, from, to } => {
                        println!("{} step {from} done, now at step {to}", label(mission));
                    }
                    swtor_story::quests::Change::Completed { mission } => {
                        println!("{} complete", label(mission));
                    }
                }
            }
        }
        print!("log: {}", log.to_text());
        return;
    }
    if let Some(record) = tick {
        let mut printed = 0;
        for (kind, objectives) in [("kill", all.kills(record)), ("interact", all.talks(record))] {
            for objective in objectives {
                let Some(mission) = all.by_index(objective.mission) else {
                    continue;
                };
                let line = mission
                    .step(objective.step)
                    .and_then(|s| s.tasks.iter().find(|t| t.key == objective.key))
                    .and_then(|t| t.text.as_deref())
                    .unwrap_or("(no line)");
                println!(
                    "{kind} {record}: {} ({}) step {} task {line} (needs {})",
                    mission.label(),
                    mission.name,
                    objective.step,
                    objective.count
                );
                printed += 1;
            }
        }
        if printed == 0 {
            println!("{record}: no mission task a kill or an interaction ticks");
        }
        return;
    }
    if list {
        let found: Vec<_> = match text {
            Some(t) if !t.starts_with("--") => all.search(t),
            _ => all.iter().collect(),
        };
        for mission in found.iter().take(limit) {
            let level = mission
                .level
                .map_or_else(|| "-".to_string(), |l| l.to_string());
            println!("{level:>4}  {}  {}", mission.label(), mission.name);
        }
        if found.len() > limit {
            println!("  ... and {} more (--limit n)", found.len() - limit);
        }
        return;
    }
    let Some(spec) = spec else { usage() };
    let Some(mission) = all.find(spec) else {
        eprintln!(
            "no mission named {spec}; {} read (tor quest --list text)",
            all.len()
        );
        std::process::exit(1);
    };
    println!(
        "{} ({}, {:016x})",
        mission.label(),
        mission.name,
        mission.id
    );
    let mut facts = vec![];
    if let Some(level) = mission.level {
        facts.push(format!("level {level}"));
    }
    if let Some(min) = mission.min_level {
        facts.push(format!("needs level {min}"));
    }
    if mission.class_quest {
        facts.push("class quest".into());
    }
    if mission.bonus {
        facts.push("bonus".into());
    }
    if mission.repeatable {
        facts.push("repeatable".into());
    }
    if !facts.is_empty() {
        println!("  {}", facts.join(", "));
    }
    let task_count: usize = mission.steps.iter().map(|s| s.tasks.len()).sum();
    println!("  {} steps, {task_count} tasks", mission.steps.len());
    for step in &mission.steps {
        println!("  branch {} step {}", step.branch, step.number);
        for task in &step.tasks {
            let line = task.text.as_deref().unwrap_or("(no line)");
            let state = task
                .state
                .map_or_else(String::new, |s| format!(", state {s:016x}"));
            println!(
                "    [{}] {line}  count {}{state}, key {:#010x}",
                task.number, task.count, task.key
            );
            if !task.kills.is_empty() {
                let names: Vec<String> = task.kills.iter().map(|r| name_of(*r)).collect();
                println!("        dies: {}", names.join(", "));
            }
            if !task.talks.is_empty() {
                let names: Vec<String> = task.talks.iter().map(|r| name_of(*r)).collect();
                println!("        use: {}", names.join(", "));
            }
            if let Some(item) = task.item {
                println!("        holds: {} (their bodies drop it)", name_of(item));
            }
        }
        for (what, list) in [("gives", &step.items_given), ("takes", &step.items_taken)] {
            let names: Vec<String> = list
                .iter()
                .filter_map(|v| mission.items.iter().find(|i| i.variable == *v))
                .map(|i| name_of(i.item))
                .collect();
            if !names.is_empty() {
                println!("      reached, {what}: {}", names.join(", "));
            }
        }
    }
}

/// `tor cnv <name>`: a conversation's nodes, links, speakers and line
/// references (`--text`: the lines too, from the install's string
/// tables). `tor cnv --check`: every conversation, counted.
fn conversation(i: &tor_vfs::Install, what: &str, text: bool, lang: &str) {
    let all = conversations(i);
    if what == "--check" {
        let nodes: usize = all.iter().map(|(_, c)| c.nodes.len()).sum();
        let links: usize = all
            .iter()
            .flat_map(|(_, c)| &c.nodes)
            .map(|n| n.next.len())
            .sum();
        let dangling: usize = all.iter().map(|(_, c)| c.dangling().len()).sum();
        if std::env::var("CNV_MISSES").is_ok() {
            for (name, c) in &all {
                for (from, to) in c.dangling() {
                    println!(
                        "  dangling: {name} node {from} -> {to} (nodes {}..{}, links {})",
                        c.nodes.first().map_or(0, |n| n.id),
                        c.nodes.last().map_or(0, |n| n.id),
                        c.links.len()
                    );
                }
            }
        }
        let lines = all
            .iter()
            .flat_map(|(_, c)| &c.nodes)
            .filter(|n| n.line.is_some())
            .count();
        let no_start = all
            .iter()
            .filter(|(_, c)| !c.nodes.is_empty() && c.starts().is_empty())
            .count();
        let link_nodes: usize = all.iter().map(|(_, c)| c.links.len()).sum();
        let names = object_names(i);
        let refs: Vec<u64> = all
            .iter()
            .flat_map(|(_, c)| &c.nodes)
            .filter_map(|n| n.speaker)
            .collect();
        let named = refs.iter().filter(|r| names.contains_key(r)).count();
        println!(
            "speakers: {named} of {} speaker references name a game object",
            refs.len()
        );
        let (mut cond, mut plain, mut both, mut neither, mut rootless) = (0, 0, 0, 0, 0);
        let (mut other, mut sole) = (0, 0);
        let mut shape = [[0usize; 2]; 3];
        for (_, c) in &all {
            if c.root.is_empty() {
                rootless += 1;
            }
            for n in c.root.iter().filter_map(|id| c.node(*id)) {
                // One-liners: a line and nothing after it.
                let one_liner = n.line.is_some() && n.next.is_empty();
                let kind = match (!n.quests.is_empty(), n.plain_start) {
                    (false, true) => 0,
                    (true, false) => 1,
                    _ => 2,
                };
                shape[kind][one_liner as usize] += 1;
                match (!n.quests.is_empty(), n.plain_start) {
                    (true, false) => cond += 1,
                    (false, true) => plain += 1,
                    (true, true) => both += 1,
                    (false, false) if n.other_conditions > 0 => other += 1,
                    (false, false) => {
                        neither += 1;
                        if c.root.len() == 1 {
                            sole += 1;
                        }
                    }
                }
            }
        }
        println!(
            "start nodes: {cond} with quest conditions only, {plain} flagged plain only, \
             {both} both, {other} other conditions only, {neither} none at all \
             ({sole} of them a conversation's only start); \
             {rootless} conversations without a root"
        );
        println!(
            "one-liner starts (a line, nothing after): flagged plain {} of {}, \
             quest-conditioned {} of {}, the rest {} of {}",
            shape[0][1],
            shape[0][0] + shape[0][1],
            shape[1][1],
            shape[1][0] + shape[1][1],
            shape[2][1],
            shape[2][0] + shape[2][1]
        );
        let quests = quests(i);
        let (mut found, mut missing_quest, mut missing_state) = (0, 0, 0);
        for q in all
            .iter()
            .flat_map(|(_, c)| &c.nodes)
            .flat_map(|n| &n.quests)
        {
            for state in &q.steps {
                match quests.get(&q.quest) {
                    None => missing_quest += 1,
                    Some(quest) if quest.has_state(*state) => found += 1,
                    Some(_) => {
                        missing_state += 1;
                        if missing_state <= 3 && std::env::var("CNV_MISSES").is_ok() {
                            println!("  unmatched: quest {:016x} value {state}", q.quest);
                        }
                    }
                }
            }
        }
        let steps: usize = quests.values().map(|q| q.steps().count()).sum();
        println!(
            "quests: {} read, {steps} steps; conversation quest conditions: {found} name a state \
             their quest has, {missing_state} one it lacks, {missing_quest} a quest not read",
            quests.len()
        );
        let camera_nodes = all
            .iter()
            .flat_map(|(_, c)| &c.nodes)
            .filter(|n| !n.camera.is_empty())
            .count();
        let actions: Vec<&fmt_swtor::cnv::CameraAction> = all
            .iter()
            .flat_map(|(_, c)| c.camera_actions())
            .map(|(_, action)| action)
            .collect();
        let moves = actions
            .iter()
            .filter(|a| a.kind == fmt_swtor::cnv::CameraActionKind::Move)
            .count();
        let named = actions.iter().filter(|a| a.mark.is_some()).count();
        let staged = all.iter().filter(|(_, c)| c.stage.is_some()).count();
        println!(
            "camera: {camera_nodes} nodes carry {} instructions ({moves} with a pan's seconds, \
             {named} naming a mark); {staged} of {} conversations name a stage",
            actions.len(),
            all.len()
        );
        println!(
            "{} conversations, {nodes} nodes and {link_nodes} link nodes, {links} links \
             ({dangling} reach no node, even through link nodes), {lines} nodes with a line, \
             {no_start} with no node that nothing leads to",
            all.len()
        );
        return;
    }
    let Some((name, c)) = all.iter().find(|(n, _)| n == what) else {
        return println!("{what}: no such conversation");
    };
    let mut tables: std::collections::HashMap<String, Option<Vec<u8>>> = Default::default();
    let mut names: Vec<&str> = c
        .nodes
        .iter()
        .filter_map(|n| Some(n.line.as_ref()?.0.as_str()))
        .collect();
    names.sort_unstable();
    names.dedup();
    println!(
        "{name}: {} nodes, starts in order {:?}, lines from {names:?}",
        c.nodes.len(),
        c.root
    );
    let names = object_names(i);
    let mut speakers: Vec<u64> = c.nodes.iter().filter_map(|n| n.speaker).collect();
    speakers.sort_unstable();
    speakers.dedup();
    for s in &speakers {
        println!(
            "  speaker {s:016x} = {}",
            names.get(s).map_or("(not found)", String::as_str)
        );
    }
    for (from, to) in &c.links {
        println!("  {from:>4} => {to} (link)");
    }
    // `--groups`: each stage group's marks and holocall roles.
    if std::env::args().any(|a| a == "--groups") {
        let who = |id: u64| {
            names.get(&id).map_or_else(
                || format!("{id:016x}"),
                |n| n.rsplit('.').next().unwrap_or(n).to_string(),
            )
        };
        for g in &c.stage_groups {
            println!(
                "  group {}: player {:?}",
                g.id,
                g.player.as_ref().map(|m| format!("{}:{}", m.stage, m.mark))
            );
            for (npc, m) in &g.npcs {
                println!("    npc {} on {}:{}", who(*npc), m.stage, m.mark);
            }
            for (npc, role) in &g.holocalls {
                println!("    holocall {} = {role}", who(*npc));
            }
        }
    }
    // `--step <n>`: every quest the conversation checks is at its step n
    // (`--at <value>`: at a step carrying that state value); without
    // either, the player has none of them.
    let arg = |name: &str| {
        std::env::args()
            .skip_while(|a| a != name)
            .nth(1)
            .and_then(|v| v.parse::<i64>().ok())
    };
    let (step, value) = (arg("--step"), arg("--at"));
    let quests = if step.is_some() {
        quests(i)
    } else {
        Default::default()
    };
    let chosen = c
        .start(&|q| match (step, value) {
            (Some(n), _) => quests.get(&q).map(|quest| quest.states_at(n)),
            (None, Some(v)) => Some(vec![v]),
            (None, None) => None,
        })
        .map(|n| n.id);
    println!(
        "  starts at {} ({})",
        chosen.map_or("nothing".into(), |id| id.to_string()),
        match (step, value) {
            (Some(n), _) => format!("quests at step {n}"),
            (None, Some(v)) => format!("quests at state {v}"),
            (None, None) => "no quests".into(),
        }
    );
    for n in &c.nodes {
        let line = match &n.line {
            None => "no line".to_string(),
            Some((table, id)) => {
                let t = table.strip_prefix("str.").unwrap_or(table);
                let bytes = tables.entry(t.to_string()).or_insert_with(|| {
                    i.read(&fmt_swtor::stb::path(lang, t))
                        .and_then(|b| b.ok())
                        .map(|b| b.to_vec())
                });
                match bytes.as_deref().map(fmt_swtor::stb::read) {
                    None => format!("line {id} (table not in the install)"),
                    Some(Err(e)) => format!("line {id} (table unreadable: {e})"),
                    Some(Ok(entries)) => match fmt_swtor::stb::lookup(&entries, *id).first() {
                        None => format!("line {id} (not in its table)"),
                        Some(e) if text => format!("{:?}", e.text),
                        Some(e) => format!("line {id} ({} characters)", e.text.chars().count()),
                    },
                }
            }
        };
        let mut when = String::new();
        for q in &n.quests {
            let quest = names
                .get(&q.quest)
                .map_or_else(|| format!("{:016x}", q.quest), String::clone);
            when += &format!("  [when {quest} at steps {:?}]", q.steps);
        }
        if n.plain_start {
            when += "  [plain start]";
        }
        if let Some(g) = n
            .stage_group
            .filter(|_| std::env::args().any(|a| a == "--groups"))
        {
            when += &format!("  [group {g}]");
        }
        let mut camera = String::new();
        for action in &n.camera {
            camera += &format!(
                "  [camera {} {}{}]",
                match action.kind {
                    fmt_swtor::cnv::CameraActionKind::Set => "set",
                    fmt_swtor::cnv::CameraActionKind::Move => "move",
                },
                action.mark.as_deref().map_or_else(
                    || action
                        .mark_ref
                        .map_or("-".to_string(), |r| format!("{r:016x}")),
                    String::from
                ),
                action
                    .seconds
                    .map_or(String::new(), |s| format!(" over {s:.2}s"))
            );
        }
        println!(
            "  {:>4} -> {:?}  speaker {}  {line}{when}{camera}",
            n.id,
            n.next,
            n.speaker
                .map_or("-".to_string(), |s| names.get(&s).map_or_else(
                    || format!("{s:016x}"),
                    |n| n.rsplit('.').next().unwrap_or(n).to_string()
                ))
        );
        if std::env::args().any(|a| a == "--timelines") {
            let class = std::env::args()
                .skip_while(|a| a != "--class")
                .nth(1)
                .unwrap_or_else(|| "jedi_knight".to_string());
            if let Some(tl) = n.timeline_for(&class, true) {
                println!(
                    "       stage_group={:?} classes={:?} duration={:.3}s",
                    n.stage_group,
                    n.classes,
                    tl.duration()
                );
                for kf in &tl.keyframes {
                    for act in &kf.actions {
                        println!(
                            "       t={:.3}s  {}  arg={:?}  actor={}  params={:?}  flag={:?}",
                            kf.time, act.kind, act.arg, act.actor, act.params, act.flag
                        );
                    }
                }
            }
        }
    }
}

/// `tor str str.<table>#<id>` prints that string from the install;
/// `tor str <table>` reads the whole table and reports what it holds.
fn strings(i: &tor_vfs::Install, what: &str, lang: &str) {
    use fmt_swtor::stb;
    let (table, id) = match stb::parse_ref(what) {
        Some((t, id)) => (t, Some(id)),
        None => (what.strip_prefix("str.").unwrap_or(what), None),
    };
    let path = stb::path(lang, table);
    let bytes = match i.read(&path) {
        Some(Ok(b)) => b,
        Some(Err(e)) => return println!("{path}: {e}"),
        None => return println!("{path}: not in the install"),
    };
    let entries = match stb::read(&bytes) {
        Ok(e) => e,
        Err(e) => return println!("{path}: {e}"),
    };
    match id {
        Some(id) => {
            let found = stb::lookup(&entries, id);
            if found.is_empty() {
                println!("{path}: no string {id} among {}", entries.len());
            }
            for e in found {
                println!("[{}] {}", e.id & 0xffff_ffff, e.text);
            }
        }
        None => {
            let empty = entries.iter().filter(|e| e.text.is_empty()).count();
            let chars: usize = entries.iter().map(|e| e.text.chars().count()).sum();
            println!(
                "{path}: {} strings ({empty} empty), {chars} characters, all read",
                entries.len()
            );
        }
    }
}

fn area(i: &tor_vfs::Install, id: &str) {
    use fmt_swtor::area::{read_area, read_room};
    use std::collections::BTreeMap;
    let base = format!("/resources/world/areas/{id}");
    let Some(Ok(bytes)) = i.read(&format!("{base}/area.dat")) else {
        eprintln!("{base}/area.dat: not in the install");
        std::process::exit(1)
    };
    let a = match read_area(&bytes) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("area.dat: {e}");
            std::process::exit(1)
        }
    };
    println!(
        "{} ({}): {} rooms, {} assets",
        a.name,
        a.id,
        a.rooms.len(),
        a.assets.len()
    );
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let (mut total, mut missing) = (0, 0);
    for room in &a.rooms {
        let Some(Ok(bytes)) = i.read(&format!("{base}/{room}.dat")) else {
            println!("  {room}: no .dat");
            continue;
        };
        match read_room(&bytes) {
            Ok(inst) => {
                for x in &inst {
                    total += 1;
                    match a.asset(x.asset) {
                        Some(p) => {
                            *kinds
                                .entry(p.rsplit('.').next().unwrap_or("").to_string())
                                .or_default() += 1
                        }
                        None => missing += 1,
                    }
                }
                println!("  {room}: {} instances", inst.len());
            }
            Err(e) => println!("  {room}: NOT READ: {e}"),
        }
    }
    let mut by: Vec<_> = kinds.into_iter().collect();
    by.sort_by_key(|k| std::cmp::Reverse(k.1));
    println!("{total} instances; assets by kind {by:?}; {missing} not in the area's list");
}

/// `tor creator`: the creator's lists for every body type and species, or
/// one of each with `--body` and `--species`, which also prints every
/// option's name and a sample saved look.
fn creator(install: &tor_vfs::Install, body: Option<&str>, species: Option<&str>) {
    use swtor_world::creator::{self, BODY_TYPES, PARTS, SPECIES};
    let (catalog, problems) = creator::Catalog::read(install);
    for problem in &problems {
        println!("problem: {problem}");
    }
    for (part, assets) in PARTS.iter().zip(&catalog.parts) {
        println!("{:<12} {} assets in its index", part.label(), assets.len());
    }
    let names = swtor_world::catalog::PrototypeCatalog::new(install);
    let undersuit = names
        .fields_by_name(install, "appdefaultparts")
        .map(|fields| creator::read_undersuit(&fields));
    match &undersuit {
        Ok(rows) => {
            for row in rows {
                println!(
                    "undersuit {:<6} male {:?}  female {:?}",
                    row.slot, row.male, row.female
                );
            }
        }
        Err(e) => println!("undersuit: {e}"),
    }
    let bodies: Vec<_> = BODY_TYPES
        .iter()
        .filter(|b| body.is_none_or(|want| b.code == want))
        .collect();
    let kinds: Vec<_> = SPECIES
        .iter()
        .filter(|s| species.is_none_or(|want| s.label.eq_ignore_ascii_case(want)))
        .collect();
    let detail = body.is_some() && species.is_some();
    for b in &bodies {
        for s in &kinds {
            let counts: Vec<String> = PARTS
                .iter()
                .map(|part| {
                    let (options, own) = catalog.options(*part, b.code, s);
                    format!("{}{}", options.len(), if own { "" } else { "*" })
                })
                .collect();
            println!("{} {:<15} {}", b.code, s.label, counts.join(" "));
            if detail {
                for (at, part) in PARTS.iter().enumerate() {
                    let (options, _) = catalog.options(*part, b.code, s);
                    let list: Vec<String> = options
                        .iter()
                        .map(|i| {
                            let a = &catalog.parts[at][*i];
                            format!("{} {}", a.id, a.name)
                        })
                        .collect();
                    println!("  {}: {}", part.label(), list.join(", "));
                }
            }
        }
    }
    println!(
        "(counts per part: {}; * = the species names none, so the whole body type is offered)",
        PARTS
            .iter()
            .map(|p| p.label())
            .collect::<Vec<_>>()
            .join(", ")
    );
    if detail {
        let mut outfits = vec![];
        if let Ok(rows) = &undersuit
            && let Some(o) = creator::Outfit::undersuit(rows)
        {
            outfits.push(o);
        }
        let mut c = creator::Creator::new(catalog, outfits);
        c.body = BODY_TYPES
            .iter()
            .position(|x| Some(x.code) == body)
            .unwrap_or(1);
        c.species = SPECIES
            .iter()
            .position(|x| species.is_some_and(|w| x.label.eq_ignore_ascii_case(w)))
            .unwrap_or(0);
        c.nav(creator::Move::Left);
        c.nav(creator::Move::Right);
        println!("sample look:\n{}", c.record().write());
    }
}

#[cfg(test)]
mod tests {
    use super::mod_files;

    #[test]
    fn addons_are_listed_and_turned_on_and_off() {
        let root = std::env::temp_dir().join(format!("tor_addon_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, profile) = (
            root.join("override"),
            root.join("settings/addons/default.txt"),
        );
        for (id, more) in [("base", "name The Base"), ("needy", "requires base")] {
            std::fs::create_dir_all(dir.join(id)).unwrap();
            std::fs::write(dir.join(id).join("addon.txt"), format!("id {id}\n{more}\n")).unwrap();
        }
        let run = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            super::addon_in(&dir, &profile, &args)
        };
        assert_eq!(
            run(&[]).unwrap(),
            " on  base  The Base\n on  needy  needy\n"
        );
        let said = run(&["off", "base"]).unwrap();
        assert!(said.starts_with("base is now off\n"), "{said}");
        assert!(said.contains("needy: needs base"), "{said}");
        assert!(run(&[]).unwrap().ends_with("off  base  The Base\n"));
        // One left out for want of another is still there to turn off.
        run(&["off", "needy"]).unwrap();
        run(&["on", "needy"]).unwrap();
        assert_eq!(run(&["on", "base"]).unwrap(), "base is now on\n");
        assert!(run(&["off", "nothing"]).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_mod_summary_counts_look_files_and_is_quiet_when_there_are_none() {
        assert_eq!(mod_files(0, 0), None);
        assert_eq!(
            mod_files(2, 0).as_deref(),
            Some("2 record overlays, 0 look files")
        );
        assert_eq!(
            mod_files(0, 3).as_deref(),
            Some("0 record overlays, 3 look files"),
            "a look-only mod is reported too"
        );
    }

    #[test]
    fn a_non_ability_record_prints_its_fields_too() {
        use fmt_swtor::gom::fields::{Field, Fields, Value};
        // An effect record read by its id: `--fields` prints it the same way,
        // with no ability summary invented for it.
        let fields = Fields {
            header_ids: vec![],
            class: 64,
            fields: vec![Field {
                id: 0x4000_0006_f87f_166a,
                kind: 2,
                value: Value::Int(1500),
            }],
        };
        let lines = super::field_lines("eff.test.gcd", None, &fields);
        assert_eq!(lines[0], "eff.test.gcd, class value 64:");
        assert!(
            lines[1].contains("40000006f87f166a type 0x02: Int(1500)"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_command_shows_its_own_usage_lines() {
        // `palette` is the one command with three shapes.
        let palette = super::command_usage("palette");
        assert_eq!(palette.len(), 3, "{palette:?}");
        assert!(
            palette.iter().all(|line| line.starts_with("tor palette ")),
            "{palette:?}"
        );
        let single = super::command_usage("str");
        assert_eq!(single.len(), 1, "{single:?}");
        assert!(single[0].contains("str.table#id"), "{}", single[0]);
        assert!(
            super::command_usage("--help").is_empty(),
            "a flag is not a command"
        );
    }

    #[test]
    fn a_records_fields_print_with_their_ids_types_and_values() {
        use fmt_swtor::gom::fields::{Field, Fields, Value};
        fn field(id: u64, kind: u8, value: Value) -> Field {
            Field { id, kind, value }
        }
        let fields = Fields {
            header_ids: vec![],
            class: 64,
            fields: vec![
                // The cast and channel ids a real install would be checked for,
                // unnamed until one is confirmed.
                field(0x4000_0000_3d2e_4219, 4, Value::Float(1.5)),
                field(0x4000_0000_3d2e_421a, 4, Value::Float(3.0)),
                // A per-effect GCD, nested one list deep.
                field(
                    0x4000_0004_e251_d1b2,
                    7,
                    Value::List(vec![Value::Object(vec![field(
                        0x4000_0006_f87f_166a,
                        2,
                        Value::Int(1500),
                    )])]),
                ),
                // One we have worked out: the name goes beside its id.
                field(0x4000_0000_3d2e_41ff, 4, Value::Float(12.0)),
            ],
        };
        let lines = super::field_lines("abl.test.cast", Some(0x4000_0000_0000_0001), &fields);
        assert!(
            lines[0].starts_with("abl.test.cast (4000000000000001), class value 64:"),
            "{}",
            lines[0]
        );
        let cast = lines
            .iter()
            .find(|l| l.contains("400000003d2e4219"))
            .expect("the cast time prints");
        assert!(cast.contains("type 0x04: Float(1.5)"), "{cast}");
        assert!(
            !cast.contains(" (cooldown)"),
            "an unnamed id prints bare: {cast}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("400000003d2e421a") && l.contains("Float(3.0)")),
            "the channel time prints too"
        );
        let named = lines
            .iter()
            .find(|l| l.contains("400000003d2e41ff"))
            .expect("the cooldown prints");
        assert!(named.contains(" (cooldown)"), "{named}");
        let gcd = lines
            .iter()
            .find(|l| l.contains("40000006f87f166a"))
            .expect("the nested GCD prints");
        assert!(gcd.contains("type 0x02: Int(1500)"), "{gcd}");
        assert!(
            gcd.len() - gcd.trim_start().len() > 2,
            "a field inside a list is indented past it: {gcd:?}"
        );
    }
}
