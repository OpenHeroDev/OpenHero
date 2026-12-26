//! Which places are rest areas, where rested experience builds up faster.
//!
//! SWTOR counts a character's ship, a stronghold, the fleets and most
//! cantinas. The game's data has no known mark for one (the server keeps
//! it), so areas go by their id here and cantinas by their map page's name.
//! A cantina without a map page of its own is missed.

use crate::minimap::Page;

/// The fleets and the strongholds (`data/areas.txt`). Player ships are with
/// their classes.
const REST_AREAS: [&str; 15] = [
    "4611686198204660000", // Republic Fleet
    "4611686142106770000", // Imperial Fleet
    "4611686284488750081", // Imperial Fleet, a second copy
    "4611686301284054000", // Kaas City Apartment
    "4611686300770584000", // Coruscant Apartment
    "4611686301174784000", // Nar Shaddaa Sky Palace
    "4611686351475197004", // Tatooine Homestead
    "4611686357802307000", // Manaan Retreat
    "4611686303445284115", // Yavin 4 Temple
    "4611686358155127000", // Umbaran Mobile Base
    "4611686308968934000", // Rishi Hideout
    "4611686359654927000", // Alderaan Noble Estate
    "4611686311133891703", // Carrick Station Penthouse
    "4611686315702344000", // Copero Villa
    "4611690224814280000", // Dantooine Farmstead
];

/// Whether the whole area `id` is a rest area.
pub fn is_rest_area(id: &str) -> bool {
    REST_AREAS.contains(&id)
}

/// Whether a map page is a cantina's, by its name, its tags or the name the
/// map shows.
pub fn is_rest_page(page: &Page) -> bool {
    let cantina = |name: &str| name.to_ascii_lowercase().contains("cantina");
    cantina(&page.name)
        || page.tags.iter().any(|t| cantina(t))
        || page.display_name.as_deref().is_some_and(cantina)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(name: &str, tag: &str, shown: Option<&str>) -> Page {
        Page {
            name: name.into(),
            tags: vec![tag.into()],
            min_xz: [0.0; 2],
            max_xz: [1.0; 2],
            texture: String::new(),
            trigger_names: vec![],
            has_parent: true,
            parent: None,
            display_name: shown.map(str::to_string),
            mini: None,
        }
    }

    #[test]
    fn cantinas_are_known_by_any_of_their_names() {
        assert!(is_rest_page(&page("NutekkCantina", "", None)));
        assert!(is_rest_page(&page("a", "map_hutta_cantina", None)));
        assert!(is_rest_page(&page(
            "a",
            "b",
            Some("Slippery Slopes Cantina")
        )));
        assert!(!is_rest_page(&page("a", "b", Some("Jedi Temple"))));
    }

    #[test]
    fn every_rest_area_is_a_listed_area() {
        let known = include_str!("../../../data/areas.txt");
        for id in REST_AREAS {
            assert!(known.lines().any(|l| l.starts_with(id)), "{id}");
        }
        assert!(is_rest_area("4611686198204660000"));
        assert!(!is_rest_area("4611686019869492753"), "Tython");
    }
}
