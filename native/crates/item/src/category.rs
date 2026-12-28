//! Item categories as named by the data files, and what the trade site calls them.
//! Taken from the data instead of the item text, so it works in every language.

use core_types::Game;
use serde::{Deserialize, Deserializer};

const BOTH: &[(&str, &str)] = &[
    ("Abyss Jewel", "jewel.abyss"),
    ("Amulet", "accessory.amulet"),
    ("Belt", "accessory.belt"),
    ("Body Armour", "armour.chest"),
    ("Boots", "armour.boots"),
    ("Bow", "weapon.bow"),
    ("Claw", "weapon.claw"),
    ("Dagger", "weapon.dagger"),
    ("Fishing Rod", "weapon.rod"),
    ("Flask", "flask"),
    ("Gloves", "armour.gloves"),
    ("Helmet", "armour.helmet"),
    ("Jewel", "jewel"),
    ("Quiver", "armour.quiver"),
    ("Ring", "accessory.ring"),
    ("Rune Dagger", "weapon.runedagger"),
    ("Sceptre", "weapon.sceptre"),
    ("Staff", "weapon.staff"),
    ("Wand", "weapon.wand"),
    ("Warstaff", "weapon.warstaff"),
];
const POE1: &[(&str, &str)] = &[
    ("One-Handed Axe", "weapon.oneaxe"),
    ("One-Handed Mace", "weapon.onemace"),
    ("One-Handed Sword", "weapon.onesword"),
    ("Two-Handed Axe", "weapon.twoaxe"),
    ("Two-Handed Mace", "weapon.twomace"),
    ("Two-Handed Sword", "weapon.twosword"),
    ("Shield", "armour.shield"),
    ("Map", "map"),
    ("Viscera", "viscera"),
    ("Cluster Jewel", "jewel.cluster"),
    ("Heist Blueprint", "heistmission.blueprint"),
    ("Heist Contract", "heistmission.contract"),
    ("Heist Tool", "heistequipment.heisttool"),
    ("Heist Brooch", "heistequipment.heistreward"),
    ("Heist Gear", "heistequipment.heistweapon"),
    ("Heist Cloak", "heistequipment.heistutility"),
    ("Trinket", "accessory.trinket"),
    ("Sanctum Relic", "sanctum.relic"),
    ("Tincture", "tincture"),
    ("Charm", "azmeri.charm"),
    ("Idol", "idol"),
    ("Graft", "graft"),
    ("Chart", "chart"),
];
const POE2: &[(&str, &str)] = &[
    ("One Hand Axe", "weapon.oneaxe"),
    ("One Hand Mace", "weapon.onemace"),
    ("One Hand Sword", "weapon.onesword"),
    ("Two Hand Axe", "weapon.twoaxe"),
    ("Two Hand Mace", "weapon.twomace"),
    ("Two Hand Sword", "weapon.twosword"),
    ("Shield", "armour.towershield"),
    ("Targe", "armour.targe"),
    ("CrestShield", "armour.crestshield"),
    ("Buckler", "armour.buckler"),
    ("Focus", "armour.focus"),
    ("Spear", "weapon.spear"),
    ("Flail", "weapon.flail"),
    ("Crossbow", "weapon.crossbow"),
    ("Talisman", "weapon.talisman"),
    ("TrapTool", "weapon.trap"),
    ("Charm", "flask.charm"),
    ("Relic", "sanctum.relic"),
    ("TowerAugment", "map.tablet"),
    ("MapFragment", "map.fragment"),
    ("Map", "map.waystone"),
    ("Support Skill Gem", "gem.supportgem"),
    ("Active Skill Gem", "gem.activegem"),
    ("MetaSkillGem", "gem.metagem"),
];

pub(crate) fn trade_id(game: Game, category: &str) -> Option<&'static str> {
    let own = match game {
        Game::Poe1 => POE1,
        Game::Poe2 => POE2,
    };
    BOTH.iter().chain(own).find(|(name, _)| *name == category).map(|(_, id)| *id)
}

/// Keeps a shared name instead of one string per record. Categories the trade site lacks become `None`.
pub(crate) fn from_craftable<'de, D: Deserializer<'de>>(input: D) -> Result<Option<&'static str>, D::Error> {
    #[derive(Deserialize)]
    struct Craftable {
        category: Option<String>,
    }
    let category = Option::<Craftable>::deserialize(input)?.and_then(|c| c.category);
    Ok(category.and_then(|c| [BOTH, POE1, POE2].into_iter().flatten().map(|(name, _)| *name).find(|name| *name == c)))
}
