//! The item data, carried inside the program so that an update is a single file.
//! PoE1 shares the files of the Electron version; `tools/data-generator/src/poe2` makes the others.

use core_types::Game;
use item::DataSet;

macro_rules! embedded {
    ($folder:literal) => {
        DataSet::embedded(
            include_bytes!(concat!("../../", $folder, "/items.ndjson")),
            include_bytes!(concat!("../../", $folder, "/stats.ndjson")),
            include_bytes!(concat!("../../", $folder, "/client_strings.js")),
        )
    };
}

pub fn set(game: Game, english: bool) -> DataSet {
    match (game, english) {
        (Game::Poe1, false) => embedded!("../renderer/public/data/ko"),
        (Game::Poe1, true) => embedded!("../renderer/public/data/en"),
        (Game::Poe2, false) => embedded!("data/poe2/ko"),
        (Game::Poe2, true) => embedded!("data/poe2/en"),
    }
}
