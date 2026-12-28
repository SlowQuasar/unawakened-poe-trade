//! Real Kakao listings: the printed numbers and what the trade site made of them.

use core_types::Game::{self, Poe1, Poe2};
use item::{Equipment, ParsedItem};

fn item(game: Game, corrupted: bool, quality: u32, equipment: Equipment) -> ParsedItem {
    let data = item::GameData::load(std::path::Path::new("../../../renderer/public/data/en")).unwrap();
    let mut item = item::parse("Item Class: Rings\nRarity: Rare\nTest\nGold Ring", Poe1, &data).unwrap();
    (item.game, item.corrupted, item.quality, item.equipment) = (game, corrupted, Some(quality), equipment);
    item
}

#[test]
fn dps_matches_the_trade_site() {
    for (game, corrupted, quality, physical, elemental, chaos, attacks, [total, pdps, edps]) in [
        (Poe1, false, 0, (39., 83.), 23.5, 19., 1.30, [150.8, 95.55, 30.55]),
        (Poe1, false, 0, (40., 161.), 0., 87.5, 1.50, [312., 180.75, 0.]),
        (Poe1, false, 11, (29., 84.), 0., 46., 1.68, [179.76, 102.48, 0.]),
        // Corrupted items count as 20% quality in PoE1 only.
        (Poe1, true, 12, (89., 135.), 120., 0., 1.30, [312.65, 156.65, 156.]),
        (Poe1, true, 9, (54., 125.), 3., 0., 1.40, [141.4, 137.2, 4.2]),
        (Poe2, true, 8, (18., 84.), 27., 0., 1.55, [120.9, 79.05, 41.85]),
        (Poe2, true, 7, (20., 58.), 32., 13.5, 1.80, [152.1, 70.2, 57.6]),
        (Poe2, false, 9, (40., 60.), 7., 0., 1.15, [71.3, 63.25, 8.05]),
        (Poe2, false, 11, (24., 41.), 2.5, 13., 1.20, [60.6, 42., 3.]),
    ] {
        let equipment =
            Equipment { physical: Some(physical), elemental, chaos, attacks: Some(attacks), ..Default::default() };
        let dps = item(game, corrupted, quality, equipment).dps().unwrap();
        // The game rounds the printed damage, so either end may be off by one.
        for (ours, site) in [(dps.total, total), (dps.physical, pdps), (dps.elemental, edps)] {
            assert!((ours - site).abs() <= attacks * 0.5 + 0.01, "{game:?} {physical:?}: {ours} instead of {site}");
        }
    }
}

#[test]
fn defences_match_the_trade_site() {
    for (corrupted, quality, shown, site) in [
        (false, 5, 205., 234.),
        (false, 1, 581., 691.),
        (false, 9, 211., 233.),
        (false, 11, 668., 722.),
        (false, 2, 166., 195.),
        (true, 11, 262., 262.),
    ] {
        let equipment = Equipment { armour: Some(shown), ..Default::default() };
        let ours = item(Poe2, corrupted, quality, equipment).defences()[0].unwrap();
        assert!((ours - site).abs() <= 1.0, "{shown}: {ours} instead of {site}");
    }
}

#[test]
fn reads_the_printed_numbers() {
    let data = item::GameData::load(std::path::Path::new("../../../renderer/public/data/ko")).unwrap();
    let text = "아이템 종류: 양손 도끼\n아이템 희귀도: 희귀\n시험\n바알 도끼\n--------\n양손 도끼\n퀄리티: +12% (augmented)\n\
        물리 피해: 106-178 (augmented)\n원소 피해: 33-68 (augmented), 1-3 (augmented)\n카오스 피해: 73-165 (augmented)\n\
        치명타 확률: 5.70% (augmented)\n초당 공격 횟수: 1.15\n무기 범위: 1.3미터\n--------\n아이템 레벨: 80\n--------\n\
        { 접두어 속성 부여 }\n방어도: 999";
    let e = item::parse(text, Poe1, &data).unwrap().equipment;
    let expected = Equipment {
        physical: Some((106., 178.)),
        elemental: 52.5,
        chaos: 119.,
        attacks: Some(1.15),
        crit: Some(5.7),
        ..Default::default()
    };
    assert_eq!(e, expected);

    if let Some(dir) = std::env::var_os("POE2_DATA_DIR_KO") {
        let data = item::GameData::load(dir.as_ref()).unwrap();
        let load = |file| {
            let path = std::path::Path::new("../../../docs/analysis/samples/ko/poe2").join(file);
            item::parse(&std::fs::read_to_string(path).unwrap(), Poe2, &data).unwrap()
        };
        assert_eq!(load("rare-gloves-armour.txt").defences(), [Some(148.), None, None, None]);
        let sword = load("unique-sword-cannot-use.txt").equipment;
        assert_eq!((sword.physical, sword.attacks, sword.crit), (Some((21., 39.)), Some(1.67), Some(5.)));
    }
}
