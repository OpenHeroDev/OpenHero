//! Combat numbers that are our estimates rather than the install's data:
//! SWTOR computes them on its servers, so they are tuned here, in one place,
//! to be corrected by measurement. Each says where it comes from.

use swtor_prep::combat::{Centi, Ms};

/// How long after the last enemy lets go before out-of-combat recovery
/// starts. [estimate]
pub const OUT_OF_COMBAT_DELAY_MS: Ms = 5_000;

/// A player's health back each second out of combat, per mille of the
/// maximum. [estimate: 2% a second]
pub const OUT_OF_COMBAT_HEALTH_PER_MILLE: i64 = 20;

/// The armour weight and item quality an enemy's armour is read at in the
/// armour table (`cbtArmorPerLevel`): no NPC record names its armour, so a
/// medium set of premium quality at the enemy's own level. [estimate]
pub const NPC_ARMOUR_WEIGHT: i64 = 589_686_270_506_543_030;
pub const NPC_ARMOUR_QUALITY: i64 = 3;

/// The health a player revived where they fell comes back with, per mille
/// of the maximum. [estimate: half]
pub const REVIVE_HERE_HEALTH_PER_MILLE: i64 = 500;

/// Focus and Rage lost each second out of combat, in hundredths: about one
/// point every 2.5 s. [community]
pub const OUT_OF_COMBAT_FOCUS_DRAIN: Centi = 40;
