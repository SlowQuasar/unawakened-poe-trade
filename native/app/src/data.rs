//! Where the item data comes from. The shipped program carries it, so an update is a single file.

use core_types::Game;
use item::DataSet;

#[cfg(feature = "embed")]
macro_rules! embedded {
    ($game:literal, $lang:literal) => {
        DataSet::embedded(
            include_bytes!(concat!("../../testdata/", $game, "/", $lang, "/items.ndjson")),
            include_bytes!(concat!("../../testdata/", $game, "/", $lang, "/stats.ndjson")),
            include_bytes!(concat!("../../testdata/", $game, "/", $lang, "/client_strings.js")),
        )
    };
}

/// `UNAWAKENED_DATA` names a folder to use instead, for trying new data.
pub fn set(game: Game, english: bool) -> DataSet {
    let folder = std::env::var_os("UNAWAKENED_DATA").map(std::path::PathBuf::from);
    #[cfg(feature = "embed")]
    if folder.is_none() {
        return match (game, english) {
            (Game::Poe1, false) => embedded!("poe1", "ko"),
            (Game::Poe1, true) => embedded!("poe1", "en"),
            (Game::Poe2, false) => embedded!("poe2", "ko"),
            (Game::Poe2, true) => embedded!("poe2", "en"),
        };
    }
    let folder = folder.unwrap_or_else(|| std::env::current_exe().unwrap_or_default().with_file_name("data"));
    let game = match game {
        Game::Poe1 => "poe1",
        Game::Poe2 => "poe2",
    };
    DataSet::folder(&folder.join(game).join(if english { "en" } else { "ko" }))
}
