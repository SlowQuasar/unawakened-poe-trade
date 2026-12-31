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

/// A stat that comes twice is one line, and its text says the sum as well.
#[test]
fn adds_up_the_text_of_equal_modifiers() {
    let read = |dir: &str, game, raw: &str| {
        let data = GameData::load(Path::new(dir)).unwrap();
        let stats = StatData::load(Path::new(dir)).unwrap();
        match_stats(&parse(raw, game, &data).unwrap(), &stats)
    };
    let armour = read(POE2, Poe2, "아이템 종류: 갑옷
아이템 희귀도: 희귀
엔트로피 상인
혼란의 의복
--------
아이템 레벨: 81
--------
{ 접두어 속성 부여 \"교황의\" (등급: 1) — 생명력, 에너지 보호막 }
에너지 보호막 40(39-42)% 증가
생명력 최대치 +44(42-49)
{ 접두어 속성 부여 \"정력적인\" (등급: 3) — 생명력 }
생명력 최대치 +185(180-199)");
    let life = &armour[1];
    assert_eq!((armour.len(), &*life.text, life.roll.unwrap().value), (2, "생명력 최대치 +229", 229.));

    let ring = |lines: &str| {
        let raw = format!("Item Class: Rings\nRarity: Rare\nTest\nGold Ring\n--------\nItem Level: 80\n--------\n{lines}");
        let lines = read("../../data/poe1/en", Poe1, &raw);
        assert_eq!(lines.len(), 1, "{lines:?}");
        (lines[0].text.clone(), lines[0].roll.unwrap().value, lines[0].negated)
    };
    let sum = |a: &str, b: &str| ring(&format!("{{ Prefix Modifier }}\n{a}\n{{ Suffix Modifier }}\n{b}"));
    assert_eq!(sum("Adds 5 to 5 Physical Damage", "Adds 1 to 3 Physical Damage"), ("Adds 6 to 8 Physical Damage".into(), 7., false));
    assert_eq!(sum("10% increased Rarity of Items found", "12% increased Rarity of Items found"), ("22% increased Rarity of Items found".into(), 22., false));
    assert_eq!(sum("10% reduced Rarity of Items found", "30% increased Rarity of Items found"), ("20% increased Rarity of Items found".into(), 20., false));
    assert_eq!(sum("30% increased Rarity of Items found", "10% reduced Rarity of Items found"), ("20% increased Rarity of Items found".into(), 20., false));
    assert_eq!(sum("10% reduced Rarity of Items found", "5% reduced Rarity of Items found"), ("15% reduced Rarity of Items found".into(), -15., true));
    assert_eq!(sum("Regenerate 1.5 Life per second", "Regenerate 2.1 Life per second").0, "Regenerate 3.6 Life per second");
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

/// Checked against listings on the trade site.
#[test]
fn chooses_between_modifiers_of_the_same_text() {
    let data = GameData::load(Path::new(POE2)).unwrap();
    let stats = StatData::load(Path::new(POE2)).unwrap();
    let ids = |class: &str, name: &str, base: &str, line: &str| {
        let text = format!("아이템 종류: {class}\n아이템 희귀도: 고유\n{name}\n{base}\n--------\n아이템 레벨: 80\n--------\n{{ 고유 속성 부여 }}\n{line}");
        let item = parse(&text, Poe2, &data).unwrap();
        assert!(item.category.is_some(), "{base}");
        let lines = match_stats(&item, &stats);
        assert_eq!(lines.len(), 1, "{lines:?}");
        lines[0].trade_ids.iter().map(|id| id.strip_prefix("explicit.stat_").unwrap().parse().unwrap()).collect::<Vec<u32>>()
    };
    let gloves = |line| ids("장갑", "천공의 죔쇠", "파괴자 미트", line);
    assert_eq!(gloves("막기 확률 10(10-15)% 증가"), [4147897060]);
    assert_eq!(gloves("방어도 180(140-200)% 증가"), [1062208444]);
    assert_eq!(gloves("공격 시 물리 피해 12(12-16)~25(24-30) 추가"), [3032590688]);
    assert_eq!(gloves("방패를 올린 동안 명중을 Block막아낼] 시 방어 상승 획득"), [331546874]);
    assert_eq!(ids("버클러", "둥켈할트", "가죽 버클러", "막기 확률 24% 증가"), [2481353198]);
    assert_eq!(ids("방패", "아르빌의 바퀴", "견목 타지", "막기 확률 24% 증가"), [2481353198]);
    assert_eq!(ids("방패", "아르빌의 바퀴", "견목 타지", "처치 시 마나의 1% 상실"), [1030153674]);
    // Found by comparing all uniques of poe.ninja and 490 listings with what we read.
    assert_eq!(ids("허리띠", "비르나바스", "넓은 허리띠", "스킬의 제한 +1"), [2942704390, 4290456298]);
    assert!(ids("지팡이", "황혼의 불침번", "잿빛 지팡이", "주문 피해 55% 증폭").contains(&586295982));
    assert!(ids("갑옷", "순흑체", "밀랍재질 재킷", "접근해 있는 적들이 실명됨").contains(&2080373320));
    assert_eq!(ids("장갑", "페이스브레이커", "다부진 미트", "물리 피해 5~9 보유, 보스의 부서진 얼굴 하나당 1~2"), [1955786041]);
    assert_eq!(ids("허리띠", "공성분쇄기", "화려한 허리띠", "벙커 파괴자 시전 시 소환수 부활 타이머 -2초"), [153446468]);
    assert!(ids("양손 철퇴", "퀘촐리", "허물어지는 대형 망치", "모든 능력치 +11").contains(&1379411836));
}

#[test]
fn reads_the_modifiers_of_relics() {
    for (game, folder, base, line, id, value) in [
        (Poe2, POE2, "단지 유물", "시련 시작 시 신성한 물 30 획득", "sanctum.stat_2393318075", 30.),
        (Poe2, POE2, "인장 유물", "몬스터가 주는 피해 6(6-8)% 감소", "sanctum.stat_1890519597", -6.),
        (Poe1, DATA, "책 유물", "스컬지의 전령이 금지된 책 2개를 추가로 떨어뜨림", "sanctum.stat_3878191575", 2.),
        (Poe1, DATA, "책 유물", "성역 시작 시 영감 20 획득", "sanctum.stat_3102760194", 20.),
    ] {
        let data = GameData::load(Path::new(folder)).unwrap();
        let stats = StatData::load(Path::new(folder)).unwrap();
        let text = format!("아이템 종류: 유물\n아이템 희귀도: 희귀\n이름\n{base}\n--------\n아이템 레벨: 80\n--------\n{{ 접두어 속성 부여 \"이름\" (등급: 1) }}\n{line}");
        let lines = match_stats(&parse(&text, game, &data).unwrap(), &stats);
        assert_eq!(lines.len(), 1);
        assert_eq!((lines[0].trade_ids[0].as_str(), lines[0].roll.map(|roll| roll.value)), (id, Some(value)));
    }
}
