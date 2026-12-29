//! Types shared by every crate. Keep this small.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Game {
    Poe1,
    Poe2,
}

impl Game {
    /// Both titles share a prefix, so only an exact match counts.
    pub fn from_window_title(title: &str) -> Option<Self> {
        match title {
            "Path of Exile" => Some(Self::Poe1),
            "Path of Exile 2" => Some(Self::Poe2),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Poe1 => "PoE1",
            Self::Poe2 => "PoE2",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Ko,
    En,
}

/// One line of an item, matched to the trade site's stat ids.
#[derive(Clone, Debug, PartialEq)]
pub struct StatLine {
    /// The line as the player sees it, without roll ranges.
    pub text: String,
    pub kind: StatKind,
    pub affix: Option<Affix>,
    /// Modifier tier from the "(Tier: 6)" header.
    pub tier: Option<u32>,
    /// Empty when the line is not known to the trade site. Several ids mean "any of these".
    pub trade_ids: Vec<String>,
    pub roll: Option<Roll>,
    pub better: Better,
    /// The trade site stores this stat with the opposite sign.
    pub inverted: bool,
    /// The text says "14% reduced" while `roll` holds -14. Show the number without its sign.
    pub negated: bool,
}

/// What the header of a modifier calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Affix {
    Prefix,
    Suffix,
    /// The same stat from a prefix and a suffix, added up.
    Both,
    Unique,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roll {
    /// For "Adds 10 to 19" this is the average, as the trade site expects.
    pub value: f64,
    /// Lowest and highest possible roll, always min <= max.
    pub range: Option<(f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Better {
    Higher,
    Lower,
    /// The number has no better direction (a flag or a fixed choice).
    Neither,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatKind {
    Pseudo,
    Explicit,
    Implicit,
    Fractured,
    Enchant,
    Crafted,
    Desecrated,
    Rune,
    Skill,
    Veiled,
    Imbued,
}

/// A stat condition for a trade search. `min` and `max` use the item's sign; the trade crate applies `inverted`.
#[derive(Clone, Debug, PartialEq)]
pub struct StatFilter {
    pub trade_ids: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub inverted: bool,
}

#[cfg(test)]
mod tests {
    use super::Game;

    #[test]
    fn title_must_match_exactly() {
        assert_eq!(Game::from_window_title("Path of Exile"), Some(Game::Poe1));
        assert_eq!(Game::from_window_title("Path of Exile 2"), Some(Game::Poe2));
        assert_eq!(Game::from_window_title("Path of Exile 2 - Wiki"), None);
        assert_eq!(Game::from_window_title("path of exile"), None);
    }
}
