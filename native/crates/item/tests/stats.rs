use core_types::{Affix, Better, Game::*, Roll, StatKind};
use item::{GameData, ModifierKind, Rarity::*, StatData, match_stats, parse};
use std::{fs, path::Path};

const KO: &str = "../../samples/ko";
const POE2: &str = "../../data/poe2/ko";
const DATA: &str = "../../data/poe1/ko";

#[test]
fn korean_poe2() {
    let data = GameData::load(Path::new(POE2)).unwrap();
    let stats = StatData::load(Path::new(POE2)).unwrap();
    assert!(stats.heap_bytes() < 300_000);
    use ModifierKind::{Explicit as E, Implicit as I};
    // IDs checked against Kakao's Korean trade list, including (특정) local stats.
    let belt = [
        (I, 821241191u32, None, 36., 30., 40.),
        (I, 1416292992, None, 1., 1., 2.),
        (E, 809229260, Some(6), 140., 108., 140.),
        (E, 51994685, Some(6), 9., 5., 10.),
        (E, 4080418644, Some(6), 19., 17., 20.),
        (E, 1570770415, Some(4), -14., -16., -14.),
    ];
    let gloves = [
        (E, 3484657501, Some(6), 34., 28., 56.),
        (E, 3299347043, Some(5), 73., 60., 79.),
        (E, 2797971005, Some(3), 3., 3., 3.),
        (E, 3261801346, Some(9), 6., 5., 8.),
    ];
    let sword = [
        (I, 2427429583, None, 1., 1., 2.),
        (E, 1940865751, None, 14.5, 11., 16.),
        (E, 210067635, None, 15., 10., 15.),
        (E, 3261801346, None, 19., 10., 20.),
        (E, 1811098987, None, 0., 0., 0.),
    ];
    for (file, name, base, reference, rarity, level, stack, expected) in [
        ("currency-divine-orb", "신성한 오브", "신성한 오브", "Divine Orb", Currency, None, Some((1,10)), &[][..]),
        ("currency-gnawed-rib", "갉힌 갈비뼈", "갉힌 갈비뼈", "Gnawed Rib", Currency, None, Some((1,20)), &[]),
        ("gem-war-banner", "전쟁 깃발", "전쟁 깃발", "War Banner", Gem, None, None, &[]),
        ("rare-belt-rawhide", "야수의 버클", "생가죽 허리띠", "Rawhide Belt", Rare, Some(38), None, &belt),
        ("rare-gloves-armour", "불안의 손길", "주조한 미트", "Moulded Mitts", Rare, Some(38), None, &gloves),
        ("unique-sword-cannot-use", "초록엄니", "성역 칼날", "Greentusk", Unique, Some(81), None, &sword),
    ] {
        let raw = fs::read_to_string(format!("{KO}/poe2/{file}.txt")).unwrap();
        let p = parse(&raw, Poe2, &data).unwrap();
        assert_eq!(p.name, name);
        assert_eq!(p.base_type, base);
        assert_eq!(p.ref_name, reference);
        assert_eq!(p.rarity, Some(rarity));
        assert_eq!(p.item_level, level);
        assert_eq!(p.stack_size, stack);
        assert_eq!(p.quality, (rarity == Unique).then_some(7));
        assert_eq!(p.gem_level, (rarity == Gem).then_some(7));
        assert_eq!(p.modifiers.len(), expected.len());
        let lines = match_stats(&p, &stats);
        assert_eq!(lines.len(), expected.len(), "{lines:?}");
        for (i, &(kind, id, tier, value, min, max)) in expected.iter().enumerate() {
            let line = &lines[i];
            assert_eq!(p.modifiers[i].kind, kind);
            let (prefix, k) = if kind == I { ("implicit", StatKind::Implicit) } else { ("explicit", StatKind::Explicit) };
            assert_eq!(line.kind, k);
            assert_eq!(line.trade_ids, [format!("{prefix}.stat_{id}")], "{line:?}");
            assert_eq!(line.tier, tier);
            assert_eq!(line.roll, (value != 0.).then_some(Roll {
                value, range: (min != max).then_some((min,max)),
            }));
            if id == 1570770415 {
                assert!(line.inverted);
                assert_eq!(line.better, Better::Lower);
            }
        }
        if rarity == Unique {
            assert_eq!(p.unique_base.as_deref(), Some("Sanctuary Sword"));
            assert_eq!(lines[4].text.lines().count(), 3);
            assert!(!lines[4].text.contains('—'));
            assert_eq!(lines[1].text, "물리 피해 10~19 추가");
        }
    }
}

#[test]
fn korean_poe1() {
    let data = GameData::load(Path::new(DATA)).unwrap();
    let stats = StatData::load(Path::new(DATA)).unwrap();
    assert!(stats.heap_bytes() < 300_000);
    let mut count = 0;
    let mut missing = Vec::new();
    for dir in [KO, "tests/fixtures/ko"] {
        for file in fs::read_dir(dir).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|e| e != "txt") {
                continue;
            }
            let raw = fs::read_to_string(&path).unwrap();
            let p = parse(&raw, Poe1, &data).unwrap();
            let lines = match_stats(&p, &stats);
            for line in &lines {
                count += 1;
                if line.trade_ids.is_empty() {
                    missing.push(format!("{} | {}", path.display(), line.text));
                }
            }
            assert_eq!(p.modifiers.is_empty(), lines.is_empty());
            if path.to_string_lossy().contains("hunter-citadel") {
                for id in ["implicit.stat_2563183002|3", "explicit.stat_1975119765"] {
                    assert!(lines.iter().any(|l| l.trade_ids == [id]));
                }
                let rare = lines.iter().find(|l| l.text.starts_with("희귀 몬스터 수")).unwrap();
                assert_eq!(rare.roll, Some(Roll { value: 25., range: Some((20.,30.)) }));
            }
            if p.ref_name == "Ravenous Skull" {
                assert_eq!(lines[0].trade_ids, ["implicit.stat_3764198549"]);
                assert_eq!(lines[1].trade_ids, ["implicit.stat_1645957840"]);
            }
        }
    }

    println!("PoE1 | {count} stats | {} missing", missing.len());
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn renderer_fixed_values_and_groups() {
    let data = GameData::load(Path::new(DATA)).unwrap();
    let stats = StatData::load(Path::new(DATA)).unwrap();
    let item = parse("아이템 종류: 목걸이
아이템 희귀도: 희귀
테스트
청록색 목걸이
--------
{ 접두어 속성 부여 }
동결된 적이 받는 피해 20% 증가 — 변경이 불가능한 값
소모한 생명력과 동일한 쓰라린 피 획득
22레벨 단련 부여
--------
연쇄 번개가 1회 추가 연쇄 (enchant)", Poe1, &data).unwrap();
    let lines = match_stats(&item, &stats);
    assert_eq!(lines.len(), 4);
    for (line, (id, value)) in lines.iter().zip([
        ("explicit.stat_849085925", 20.),
        ("explicit.stat_3945412713", 100.),
        ("explicit.effect_599791292", 22.),
        ("enchant.stat_2461552986", 1.),
    ]) {
        assert!(line.trade_ids.iter().any(|s| s == id), "{line:?}");
        assert_eq!(line.roll.unwrap().value, value);
    }
    assert!(!lines[2].trade_ids.iter().any(|s| s == "explicit.stat_2341269061"));
}

#[test]
fn english_ranges_and_sums() {
    let dir = Path::new("../../data/poe1/en");
    let data = GameData::load(dir).unwrap();
    let stats = StatData::load(dir).unwrap();
    let raw = "Item Class: One Hand Swords
Rarity: Rare
You cannot use this item. Its stats will be ignored
--------
Test
Rusted Sword
--------
{ Prefix Modifier (Tier: 6) }
Adds 10(8-12) to 19(14-20) Physical Damage — Unscalable Value
+20(15-25) to maximum Life
{ Prefix Modifier (Tier: 4) }
+12 to maximum Life
Mystery -1.5(-1.2--2.4)%
--------
+8 to maximum Life (crafted)";
    let p = parse(raw, Poe1, &data).unwrap();
    assert_eq!(p.base_type, "Rusted Sword");
    let lines = match_stats(&p, &stats);
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].tier, Some(6));
    assert_eq!(lines[0].text, "Adds 10 to 19 Physical Damage");
    assert_eq!(lines[0].trade_ids, ["explicit.stat_1940865751", "explicit.stat_960081730"]);
    assert_eq!(lines[0].roll, Some(Roll { value: 14.5, range: Some((11.,16.)) }));
    assert_eq!(lines[1].trade_ids, ["explicit.stat_3299347043"]);
    assert_eq!(lines[1].roll, Some(Roll { value: 32., range: Some((27.,37.)) }));
    assert_eq!(lines[1].better, Better::Higher);
    assert_eq!(lines[1].tier, None);
    assert_eq!((lines[0].affix, lines[1].affix), (Some(Affix::Prefix), Some(Affix::Prefix)));
    // The same stat from both kinds is one line.
    let both = parse(&raw.replace("Prefix Modifier (Tier: 4)", "Suffix Modifier (Tier: 4)"), Poe1, &data).unwrap();
    assert_eq!(match_stats(&both, &stats)[1].affix, Some(Affix::Both));
    assert!(lines[2].trade_ids.is_empty());
    assert_eq!(lines[2].text, "Mystery -1.5%");
    assert_eq!(lines[2].roll, Some(Roll { value: -1.5, range: Some((-2.4,-1.2)) }));
    assert_eq!(lines[3].trade_ids, ["crafted.stat_3299347043"]);
    assert_eq!(lines[3].roll.unwrap().value, 8.);
    let global = parse(&raw.replace("One Hand Swords", "Rings").replace("Rusted Sword", "Gold Ring"), Poe1, &data).unwrap();
    assert_eq!(match_stats(&global, &stats)[0].trade_ids, ["explicit.stat_960081730"]);
}

#[test]
fn categories_come_from_the_data() {
    let samples = std::path::Path::new("../../samples/ko");
    let check = |dir: &std::path::Path, game, cases: &[(&str, &str)]| {
        let data = item::GameData::load(dir).unwrap();
        for (file, expected) in cases {
            let text = std::fs::read_to_string(samples.join(file)).unwrap();
            let item = item::parse(&text, game, &data).unwrap();
            assert_eq!(item.trade_category(), Some(*expected), "{file}");
        }
    };
    let poe1 = std::path::Path::new("../../data/poe1/ko");
    check(poe1, core_types::Game::Poe1, &[
        ("3.30-unique-amulet-ignomon.txt", "accessory.amulet"),
        ("rare-amulet-anointed-crafted.txt", "accessory.amulet"),
        ("unique-body-cloak-of-flame.txt", "armour.chest"),
    ]);
    check(POE2.as_ref(), core_types::Game::Poe2, &[
        ("poe2/rare-belt-rawhide.txt", "accessory.belt"),
        ("poe2/rare-gloves-armour.txt", "armour.gloves"),
        ("poe2/unique-sword-cannot-use.txt", "weapon.onesword"),
        ("poe2/gem-war-banner.txt", "gem.activegem"),
    ]);
}

/// Modifiers with choices are searched by the id of the choice, not by a number.
#[test]
fn poe2_choices() {
    let data = GameData::load(Path::new(POE2)).unwrap();
    let stats = StatData::load(Path::new(POE2)).unwrap();
    let ids = |kind: &str, base: &str, text: &str| {
        let raw = format!("아이템 종류: {kind}\n아이템 희귀도: 희귀\n테스트\n{base}\n--------\n아이템 레벨: 80\n--------\n{text}");
        let lines = match_stats(&parse(&raw, Poe2, &data).unwrap(), &stats);
        assert_eq!(lines.len(), 1, "{text}: {lines:?}");
        (lines[0].trade_ids.clone(), lines[0].roll.map(|roll| roll.value))
    };
    assert_eq!(ids("목걸이", "황금 목걸이", "할당 자연 그 자체 (enchant)"), (vec!["enchant.stat_2954116742|58016".into()], None));
    // Two passive skills have this name.
    assert_eq!(ids("목걸이", "황금 목걸이", "할당 파괴 (enchant)").0.len(), 2);
    assert_eq!(ids("주얼", "에메랄드", "{ 접미어 속성 부여 }\n모든 점멸 스킬 레벨 +2"), (vec!["explicit.stat_448592698|3".into()], Some(2.)));
    // Two modifiers share this text; the belt has its own.
    assert_eq!(ids("허리띠", "생가죽 허리띠", "{ 접미어 속성 부여 }\n호신부 슬롯 +1개").0, ["explicit.stat_2582079000"]);
    assert_eq!(ids("반지", "황금 반지", "{ 접미어 속성 부여 }\n호신부 슬롯 +1개").0, ["explicit.stat_554899692"]);
}

#[test]
fn headers_say_prefix_suffix_or_unique() {
    let affix = |header: &str| {
        item::Modifier { header: Some(header.into()), lines: vec![], kind: item::ModifierKind::Explicit }.affix()
    };
    for (header, expected) in [
        ("{ 접두어 속성 부여 \"퉁퉁한\" (등급: 3) — 생명력 }", Some(Affix::Prefix)),
        ("{ 대가의 제작 접미어 속성 부여 \"- 제작\" — 원소 }", Some(Affix::Suffix)),
        ("{ 분열된 접두어 속성 부여 }", Some(Affix::Prefix)),
        ("{ 바알 고유 속성 }", Some(Affix::Unique)),
        ("{ 고정 속성 부여 — 능력치 }", None),
        ("{ Desecrated Suffix Modifier \"of Prefix\" (Tier: 1) }", Some(Affix::Suffix)),
        ("{ Implicit Modifier — Unique }", None),
    ] {
        assert_eq!(affix(header), expected, "{header}");
    }
}
