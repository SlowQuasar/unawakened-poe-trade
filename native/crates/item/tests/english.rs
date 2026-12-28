//! English text of PoE1; the PoE2 cases in poe2.json are English already.

use core_types::{Game::Poe1, Lang::En};
use item::{GameData, StatData, item_language, match_stats, parse};
use std::{fs, path::Path};

#[test]
fn english_poe1() {
    let folder = Path::new("../../../renderer/public/data/en");
    let (names, stats) = (GameData::load(folder).unwrap(), StatData::load(folder).unwrap());
    for (file, name, base, lines) in [
        ("synthetic-rare-amulet-anointed-crafted", "Dread Gorget", "Turquoise Amulet", 7),
        ("synthetic-unique-body-cloak-of-flame", "Cloak of Flame", "Scholar's Robe", 4),
    ] {
        let text = fs::read_to_string(format!("../../../renderer/test/fixtures/en/{file}.txt")).unwrap();
        assert_eq!(item_language(&text), Some(En));
        let item = parse(&text, Poe1, &names).unwrap();
        assert_eq!((item.name.as_str(), item.base_type.as_str()), (name, base));
        let matched = match_stats(&item, &stats);
        assert_eq!(matched.len(), lines, "{matched:#?}");
        for line in matched {
            assert!(!line.trade_ids.is_empty(), "{}", line.text);
        }
    }
}
