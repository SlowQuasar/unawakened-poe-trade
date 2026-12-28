mod category;
mod data;
mod details;
mod equipment;
mod parse;
mod source;
pub use source::DataSet;
mod poe1;
mod poe2;

pub use data::{GameData, Record};
pub use details::{AreaValue, Details, Named};
pub use equipment::{Dps, Equipment, Resistances, resistances};
pub use parse::{Modifier, ModifierKind, ParseError, ParsedItem, Rarity, item_language, parse};
mod stats;
pub use stats::{StatData, match_stats};
