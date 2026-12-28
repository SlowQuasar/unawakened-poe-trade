//! The item data, carried inside the program so that an update is a single file.
//! Made by `tools/data-generator`.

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
        (Game::Poe1, false) => embedded!("data/poe1/ko"),
        (Game::Poe1, true) => embedded!("data/poe1/en"),
        (Game::Poe2, false) => embedded!("data/poe2/ko"),
        (Game::Poe2, true) => embedded!("data/poe2/en"),
    }
}
