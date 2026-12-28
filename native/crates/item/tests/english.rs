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

#[test]
fn an_unidentified_unique_gets_its_choices() {
    let names = GameData::load(Path::new("../../../renderer/public/data/ko")).unwrap();
    let choices = names.uniques_of("Vaal Hatchet");
    assert!(choices.iter().any(|unique| &*unique.ref_name == "Jack, the Axe"));
    let text = "아이템 종류: 한손 도끼\n아이템 희귀도: 고유\n바알 손도끼\n--------\n아이템 레벨: 69\n--------\n미확인\n";
    let mut item = parse(text, Poe1, &names).unwrap();
    assert_eq!((item.unidentified, item.ref_name.as_str(), item.unique_base.as_deref()), (true, "Vaal Hatchet", None));
    item.name_unique(choices.iter().find(|unique| &*unique.ref_name == "Jack, the Axe").unwrap());
    assert_eq!((item.ref_name.as_str(), item.unique_base.as_deref()), ("Jack, the Axe", Some("Vaal Hatchet")));
    assert!(names.uniques_of("No Such Base").is_empty());
}

#[test]
fn maps_have_modifiers_to_mark() {
    let list = item::DataSet::folder(Path::new("../../../renderer/public/data/ko")).map_modifiers().unwrap();
    assert!(list.len() > 200 && list.iter().any(|text| text == "지역에 고유 보스 #마리 등장" || text.contains("고유 보스")));
    assert!(list.is_sorted());
    if let Ok(folder) = std::env::var("POE2_DATA_DIR_KO") {
        let list = item::DataSet::folder(Path::new(&folder)).map_modifiers().unwrap();
        assert!(list.len() > 50 && list.iter().any(|text| text == "몬스터의 원소 저항 #%"), "{}", list.len());
    }
}

#[test]
fn data_inside_the_program_reads_the_same() {
    let folder = Path::new("../../../renderer/public/data/ko");
    let read = |name| &*fs::read(folder.join(name)).unwrap().leak();
    let set = item::DataSet::embedded(read("items.ndjson"), read("stats.ndjson"), read("client_strings.js"));
    let (names, stats) = (GameData::open(&set).unwrap(), StatData::open(&set).unwrap());
    let text = fs::read_to_string("../../../renderer/test/fixtures/ko/3.30-rare-map-atlas-drops.txt").unwrap();
    let item = parse(&text, Poe1, &names).unwrap();
    let expected = match_stats(&item, &StatData::load(folder).unwrap());
    assert!(!expected.is_empty());
    assert_eq!(match_stats(&item, &stats), expected);
}
