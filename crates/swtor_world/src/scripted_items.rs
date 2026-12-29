//! Which item records the mission scripts name.
//!
//! A script names an item by its record name and gives no id. The catalog
//! indexes few item names, because the install has far more items than the
//! game looks up by name. These are the groups the scripts' `Give Items` and
//! `Take Items` commands use, about 7,500 records.

/// The groups, each the start of a record name up to a dot.
const GROUPS: &[&str] = &[
    "itm.alliance.alerts",
    "itm.alliance.masters_enigma",
    "itm.alliance.old_wounds",
    "itm.cash_drop",
    "itm.daily_area.ord_mantell",
    "itm.daily_area.ossus",
    "itm.daily_area.ruhnuk",
    "itm.dynamic_events.coruscant",
    "itm.dynamic_events.dantooine",
    "itm.dynamic_events.dromund_kaas",
    "itm.dynamic_events.hoth",
    "itm.dynamic_events.ryloth",
    "itm.event.bounty_hunting",
    "itm.event.nar_nightlife",
    "itm.event.spring_festival",
    "itm.exp.03",
    "itm.exp.04",
    "itm.flashpoint.corellia",
    "itm.galactic_seasons",
    "itm.gen.command",
    "itm.loot.global.tier01",
    "itm.loot.lockbox",
    "itm.loot.token",
    "itm.mat.blueprint",
    "itm.mat.craft",
    "itm.mount.creature",
    "itm.mtx.bundle",
    "itm.mtx.jawa_vendor",
    "itm.mtx.upsell",
    "itm.pet.vanity",
    "itm.potion.food",
    "itm.reputation.trophy",
    "itm.reusable.social",
    "itm.ventures.basilisk_prototype",
    "itm.ventures.challenge_mode",
];

/// Whether item record `name` is in a group the scripts name.
pub fn named_by_scripts(name: &str) -> bool {
    GROUPS.iter().any(|group| {
        name.strip_prefix(group)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_end_at_a_dot() {
        assert!(named_by_scripts("itm.loot.token.event.badge"));
        assert!(named_by_scripts("itm.cash_drop"));
        assert!(!named_by_scripts("itm.loot.tokens.badge"));
        assert!(!named_by_scripts("itm.eq.random.a"));
    }
}
