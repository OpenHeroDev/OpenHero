//! Which areas are an instance of some kind, for the conditions that ask what
//! kind of phase the player is in, and for those that ask about a stronghold,
//! a flashpoint or an operation.
//!
//! The list was read from the game's phase records (`phs.*`). A phase record
//! that takes up a whole area names that area. Its own name says what kind of
//! instance it is, so the kind given here is inferred from that name. A phase
//! inside an open planet is not in the list.

/// What kind of instance an area is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The area is a flashpoint or an uprising.
    Flashpoint,
    /// The area is an operation, or the lair of a single operation boss.
    Operation,
    /// The area is a player's stronghold.
    Stronghold,
    /// The area is a guild's flagship.
    Flagship,
    /// The area is a character's own ship.
    Ship,
    /// The area is a space mission on rails.
    SpaceMission,
    /// The area is a warzone arena, for teams of four.
    Arena,
    /// The area is a warzone, for teams of eight.
    Warzone,
    /// The area is a Galactic Starfighter map.
    Starfighter,
}

impl Place {
    /// The kind of instance the area `id` is. An open planet, a story area
    /// and an unlisted area give `None`.
    pub fn of(id: u64) -> Option<Place> {
        PLACES
            .iter()
            .find(|(_, areas)| areas.contains(&id))
            .map(|(place, _)| *place)
    }
}

const PLACES: &[(Place, &[u64])] = &[
    (
        Place::Flashpoint,
        &[
            4611686309928804006, // Objective Meridian
            4611686348107247000, // Czerka Corporate Labs
            4611686348107247001, // Czerka Core Meltdown
            4611686358022527001, // A Traitor Among the Chiss
            4611686198666960368, // Athiss
            4611686351202427000, // Blood Hunt
            4611686246575650631, // Cademimu
            4611686246575650677, // Colicoid War Games
            4611686359978727001, // Ruins of Nul
            4611686189079993896, // Hammer Station
            4611686051983571021, // The Foundry
            4611686051284472468, // Boarding Party
            4611686358368677004, // The Nathema Conspiracy
            4611686283890770117, // Abandoned Listening Post
            4611686170117610875, // Mandalorian Raiders
            4611686059528731402, // Kaon Under Siege
            4611686059452131744, // Lost Island
            4611686051463571770, // Maelstrom Prison
            4611686051463571693, // Taral V
            4611686312179844000, // Secrets of the Enclave
            4611686056896931332, // Directive 7
            4611686053134231191, // The False Emperor
            4611686053134237022, // Battle of Ilum
            4611686304016374002, // The Star Fortress
            4611686027378771320, // The Black Talon
            4611686033507370314, // The Esseles
            4611686170117610984, // Red Reaper
            4611686305473644000, // The Eternal Championship
            4611686349195367010, // Kuat Drive Yards
            4611686349056137002, // Depths of Manaan
            4611686350943797003, // Battle of Rishi
            4611686350302787022, // Legacy of the Rakata
            4611686298214250068, // Korriban Incursion
            4611686311953834000, // Spirit of Vengeance
            4611686348053967000, // Assault on Tython
            4611686307844944001, // Crisis on Umbara
            4611686306784644000, // Trench Runner (Denova)
            4611686306720406649, // Fractured (Vanguard Station)
            4611686306856564000, // Firefrost (Firefrost Lavaworks)
            4611686356541137002, // Inferno (Volcano Base)
            4611686306929094010, // Destroyer of Worlds (Cult of Gethul)
            4611686306720404000, // Crimson Fang (Port Nowhere)
            4611686306778614000, // Landing Party (Rakata Prime)
            4611686306720409516, // Trial and Error (X7-Cratus)
            4611686356715258910, // Done and Dusted (Dust Viper Den)
            4611686356814727000, // Divided We Fall (The Works)
            4611690221961650000, // Shrine of Silence
        ],
    ),
    (
        Place::Operation,
        &[
            4611686297362070013, // Primary Observatory (Xenoanalyst)
            4611686349453327000, // Lair of the Eyeless
            4611687148589260057, // Terror from Beyond
            4611686344329300029, // Scum and Villainy
            4611686312878824004, // R-4 Anomaly
            4611686255030931318, // Explosive Conflict
            4611686309780404008, // Nature of Progress
            4611686318920004001, // Children of Nul
            4611686096259570491, // The Eternity Vault
            4611686170050760051, // Karagga's Palace
            4611686316702404002, // Buried Space Station (XR-53)
            4611686357334867000, // Gods from the Machine
            4611686347680497015, // Toborro's Courtyard (Golden Fury)
            4611686298054484003, // The Dread Fortress
            4611686298054484002, // The Dread Palace
            4611686309294904008, // Hive of the Mountain Queen
            4611686350943797004, // The Ravagers
            4611686350943797002, // Temple of Sacrifice
            4611686303487294081, // Heart of Ruin (Colossal Monolith)
        ],
    ),
    (
        Place::Stronghold,
        &[
            4611686359654927000, // Alderaan Noble Estate
            4611686315702344000, // Copero Villa
            4611686300770584000, // Coruscant Apartment
            4611690224814280000, // Dantooine Farmstead
            4611686301284054000, // Kaas City Apartment
            4611686308703094000, // Hoth
            4611686311118654000, // Vaiken Spacedock Penthouse
            4611686357802307000, // Manaan Retreat
            4611686314443924000, // Mek-Sha Safehouse
            4611686301174784000, // Nar Shaddaa Sky Palace
            4611686311133891703, // Carrick Station Penthouse
            4611686308968934000, // Rishi Hideout
            4611686351475197004, // Tatooine Homestead
            4611686358155127000, // Umbaran Mobile Base
            4611686303445284115, // Yavin 4 Temple
            4611686357706087000, // Zakuul
        ],
    ),
    (
        Place::Flagship,
        &[
            4611686351279967010, // Harrower-Class Dreadnought
            4611686351279967011, // Valor-Class Cruiser
        ],
    ),
    (
        Place::Ship,
        &[
            4611686051849071023, // D5-Mantis (Bounty Hunter)
            4611686051284476033, // Defender (Jedi Knight)
            4611686051284471420, // Defender (Jedi Consular)
            4611686051284477465, // Fury (Sith Inquisitor)
            4611686051284477081, // Fury (Sith Warrior)
            4611686053487831502, // XS Freighter (Smuggler)
            4611686051849071159, // X-70 Phantom (Imperial Agent)
            4611686053134031672, // BT-7 Thunderclap (Trooper)
        ],
    ),
    (
        Place::SpaceMission,
        &[
            4611686044973070000, // Jabiim Escort Fondor Escort
            4611686044973070932, // Taspan Ambush Syvris Evacuation
            4611686044973071122, // Cartel Listening Station, Ezran Outpost Balosar Outpost, L
            4611686333791170830, // Far Cradle Strike Regnant Station Assault
            4611686046956070020, // Skaross Fortification, Aeten Defense Pakuuni Defense, Kale
            4611686333791171862, // Kabal Station Defense Ardis Outpost Fortification
            4611686047583470023, // Saleucami Fleet Action, Mugaar Ice Field Javaal Fleet Acti
            4611686333791172308, // Kanz Minefield New Cov Ice Field
            4611686058495631191, // Nez Peron Sweep, Sullust Interception Archenar Interceptio
            4611686333791173513, // Duma Strike Baros Ambush
            4611686044972970000, // Sarapin Assault, Clouds of Vondoru Makem Te Assault, Zosha
            4611686333791176416, // Lorta Escort Hypori Escort
            4611686048287570020, // Polith Minefield, Ascendancy Barrier Hydian Way Blockade,
            4611686333791178266, // Cha Raaba Assault Thanium Disruption
        ],
    ),
    (
        Place::Arena,
        &[
            4611686308451564000, // Mandalorian Battle Ring
            4611686348329727003, // Corellia Square
            4611686348324147018, // Makeb Mesa
            4611686359685887000, // Onderon Palatial Ruins
            4611686303418894000, // Rishi Cove
            4611686348392827004, // Orbital Station
            4611686348261847000, // Tatooine Canyon
        ],
    ),
    (
        Place::Warzone,
        &[
            4611686044198570319, // Alderaan Civil War
            4611686073553282778, // Huttball
            4611686255030930011, // Novare Coast
            4611686354954347004, // Odessen Proving Grounds
            4611686343808730000, // Ancient Hypergates
            4611686142577070000, // Voidstar
            4611686349514817006, // Quesh Huttball
            4611686309279494000, // Vandin Huttball
            4611686307922114000, // Yavin Ruins
        ],
    ),
    (
        Place::Starfighter,
        &[
            4611686348149057001, // Lost Shipyards (Domination)
            4611686350406668428, // Tutorial
            4611686350299177000, // SPvP Map 1 Deathmatch
            4611686350406667000, // Lost Shipyards (Team Deathmatch)
            4611686350258187000, // Kuat Mesas (Domination)
            4611686350703857000, // Kuat Mesas (Team Deathmatch)
            4611686350594707000, // Denon Exosphere (Domination)
            4611686351014277000, // Battle over Iokath (Team Deathmatch)
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_an_instance_from_an_open_planet() {
        // The Esseles, the Eternity Vault, the Nar Shaddaa stronghold.
        assert_eq!(Place::of(4611686033507370314), Some(Place::Flashpoint));
        assert_eq!(Place::of(4611686096259570491), Some(Place::Operation));
        assert_eq!(Place::of(4611686301174784000), Some(Place::Stronghold));
        // Nar Shaddaa itself.
        assert_eq!(Place::of(4611686027681070173), None);
    }

    #[test]
    fn lists_each_area_once() {
        let mut all: Vec<u64> = PLACES.iter().flat_map(|(_, a)| a.iter().copied()).collect();
        let listed = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), listed);
    }
}
