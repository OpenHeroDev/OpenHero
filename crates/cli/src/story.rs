//! `tor story <class>`: a class story's missions in order, where each is
//! given and ended, and how the class's intro starts.

use swtor_story::quests::Missions;
use swtor_story::story::{self, Story};
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;

/// The planet part of a mission name: `qst.location.tython.class.…` is
/// Tython; an expansion's `qst.exp.01.bothawui.…` is Bothawui.
pub(crate) fn planet(name: &str) -> String {
    let parts: Vec<&str> = name.split('.').collect();
    let at = match parts.get(1) {
        Some(&"location") => parts.get(2),
        Some(&"exp") => parts.get(3),
        _ => parts.get(1),
    };
    story::words(at.copied().unwrap_or("?"))
}

pub fn show(install: &Install, class: &str, lang: &str, steps: bool) {
    let catalog = PrototypeCatalog::new(install);
    let missions = Missions::load(install, &catalog, lang);
    let story = Story::load(install, &catalog);
    let title = |q: u64| {
        missions
            .get(q)
            .map_or_else(|| format!("{q:016x}"), |m| m.label().to_string())
    };
    match story::class_start(install, &catalog, &missions, class) {
        Ok(start) => {
            println!("{class} intro: {}", start.script);
            println!(
                "  plays {} (speaker {}) with {} at step {}",
                start.conversation,
                start.npc,
                title(start.quest),
                start.step
            );
            println!(
                "  meet: {}  area: {}",
                start.spawner.as_deref().unwrap_or("?"),
                start.area.map_or("?".into(), |a| a.to_string())
            );
        }
        Err(why) => println!("{class} intro: {why}"),
    }
    let chain = story.chain(&missions, class);
    println!("\n{} missions in the {class} story:", chain.len());
    for (i, link) in chain.iter().enumerate() {
        let Some(m) = missions.get(link.quest) else {
            continue;
        };
        println!(
            "{:3}. {}  (level {}, {}){}",
            i + 1,
            m.label(),
            m.level.map_or("-".into(), |l| l.to_string()),
            planet(&m.name),
            if link.gap {
                "  [no conversation hands on to it: next by level]"
            } else {
                ""
            }
        );
        println!("     {}", m.name);
        match link.given_by.first() {
            Some(g) => println!(
                "     given by {} ({}#{}){}",
                g.who(),
                g.conversation,
                g.node,
                if link.given_by.len() > 1 {
                    format!(" and {} more node(s)", link.given_by.len() - 1)
                } else {
                    String::new()
                }
            ),
            None => println!("     given when the character is made"),
        }
        if let Some(e) = link.ended_by.first() {
            println!("     ended by {} ({}#{})", e.who(), e.conversation, e.node);
        }
        if steps {
            for s in &m.steps {
                for t in &s.tasks {
                    if let Some(text) = &t.text {
                        println!("       b{} s{}: {text}", s.branch, s.number);
                    }
                }
            }
        }
        let side: Vec<String> = story
            .next_after(link.quest)
            .iter()
            .filter(|q| !link.next.contains(q))
            .filter_map(|q| missions.get(*q))
            .filter(|m| !story.is_instant(m.id) && m.name.contains(&format!(".class.{class}.")))
            .map(|m| m.label().to_string())
            .collect();
        if !side.is_empty() {
            println!("     also hands on: {}", side.join(", "));
        }
    }
}
