use core_types::{Game::*, Lang::*};
use item::{GameData, ModifierKind::*, Rarity::*, item_language, parse};
use serde_json::Value;
use std::{fs, path::Path};

#[test]
fn korean() {
    let d = GameData::load(Path::new("../../../renderer/public/data/ko")).unwrap();
    for dir in [
        "../../../docs/analysis/samples/ko",
        "../../../renderer/test/fixtures/ko",
    ] {
        let mut count = 0;
        for file in fs::read_dir(dir).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|e| e != "txt") {
                continue;
            }
            count += 1;
            let id = path
                .file_stem()
                .unwrap()
                .to_str()
                .unwrap()
                .trim_start_matches("3.30-");
            let (reference, level, tier, mods) = match id {
                "currency-royal-astrolabe" => ("Royal Astrolabe", 0, 0, ""),
                "thread-expedition" => ("Expedition Thread", 0, 0, ""),
                "rare-blighted-map" => ("Blighted Map", 81, 14, "ieeee"),
                "rare-map-atlas-drops" => ("Map", 83, 16, "eeee"),
                "rare-map-hunter-citadel" => ("Map", 83, 16, "ieeee"),
                "rare-map-twice-corrupted" => ("Map", 76, 6, ""),
                "rare-nightmare-map" => ("Nightmare Map", 84, 0, "eeeeee"),
                "rare-twohand-mace-unidentified-corrupted" => ("Karui Maul", 85, 0, "i"),
                "unique-amulet-ignomon" => ("The Ignomon", 73, 0, "ieeeeee"),
                "unique-axe-jack" => ("Jack, the Axe", 69, 0, "eeeee"),
                "unique-corrupted-implicit-kaoms-primacy" => ("Kaom's Primacy", 85, 0, "ieeeeee"),
                "viscera-arm-gargantuan-claw" => ("Gargantuan Claws", 83, 0, "i"),
                "viscera-arm-lesser-swordsman-blade" => ("Swordmaster's Blade", 38, 0, "i"),
                "viscera-body-elemental-essence" => ("Elemental Essence", 45, 0, "i"),
                "viscera-head-hungry-skull" => ("Ravenous Skull", 73, 0, "i"),
                "rare-amulet-anointed-crafted" => ("Turquoise Amulet", 85, 0, "aieeeec"),
                "unique-body-cloak-of-flame" => ("Cloak of Flame", 85, 0, "eeee"),
                "unique-synthesised-sceptre-nebulis" => ("Nebulis", 87, 0, "iiieee"),
                _ => panic!("{id}"),
            };
            let s = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            for text in [&s, &s.replace('\n', "\r\n")] {
                assert_eq!(item_language(text), Some(Ko));
                let p = parse(text, Poe1, &d).unwrap();
                assert_eq!(p.ref_name, reference, "{id}");
                assert_eq!(p.item_level, (level > 0).then_some(level));
                assert_eq!(p.map_tier, (tier > 0).then_some(tier));
                assert_eq!(
                    p.rarity,
                    match id.split('-').next().unwrap() {
                        "unique" => Some(Unique),
                        "rare" => Some(Rare),
                        "thread" => Some(Normal),
                        "currency" => Some(Currency),
                        _ => None,
                    }
                );
                assert_eq!(p.corrupted, id.contains("corrupted"));
                assert_eq!(p.unidentified, id.contains("unidentified"));
                assert_eq!(
                    p.quality,
                    (p.unidentified || reference == "Cloak of Flame").then_some(7)
                );
                assert_eq!(
                    p.stack_size,
                    match reference {
                        "Royal Astrolabe" => Some((1, 10)),
                        "Expedition Thread" => Some((73, 100)),
                        _ => None,
                    }
                );
                assert_eq!(
                    p.unique_base.as_deref(),
                    match reference {
                        "Cloak of Flame" => Some("Scholar's Robe"),
                        "Nebulis" => Some("Void Sceptre"),
                        "The Ignomon" => Some("Gold Amulet"),
                        "Jack, the Axe" => Some("Vaal Hatchet"),
                        "Kaom's Primacy" => Some("Karui Chopper"),
                        _ => None,
                    }
                );
                assert_eq!(
                    p.modifiers
                        .iter()
                        .map(|m| match m.kind {
                            Explicit => 'e',
                            Implicit => 'i',
                            Enchant => 'a',
                            Crafted => 'c',
                            _ => '?',
                        })
                        .collect::<String>(),
                    mods,
                    "{id}"
                );
            }
        }
        assert_eq!(count, 18);
    }
}

#[test]
fn english() {
    let d = GameData::load(Path::new("../../../renderer/public/data/en")).unwrap();
    for (file, name, n) in [
        ("unique-body-cloak-of-flame", "Cloak of Flame", 4),
        ("rare-amulet-anointed-crafted", "Turquoise Amulet", 7),
    ] {
        let text = fs::read_to_string(format!(
            "../../../renderer/test/fixtures/en/synthetic-{file}.txt"
        ))
        .unwrap();
        assert_eq!(item_language(&text), Some(En));
        let p = parse(&text, Poe1, &d).unwrap();
        assert_eq!(p.ref_name, name);
        assert_eq!(p.modifiers.len(), n);
    }
    assert!(parse("garbage", Poe1, &d).is_err());
    let p=parse("Item Class: Rings\nRarity: Magic\nBlue Gold Ring of Heat\n--------\nMirrored\n--------\nResistance (implicit)",Poe1,&d).unwrap();
    assert_eq!(p.base_type, "Gold Ring");
    assert!(p.mirrored);
    assert_eq!(p.modifiers[0].lines, ["Resistance"]);
}

// EE2 renderer/specs/Parser/items.ts, see poe2.LICENSE.
#[test]
fn poe2() {
    let Some(dir) = std::env::var_os("POE2_DATA_DIR") else {
        println!("Skipping PoE2 fixtures: set POE2_DATA_DIR to renderer/public/data/en");
        return;
    };
    let dir = Path::new(&dir);
    let d = GameData::load(&if dir.join("en").is_dir() {
        dir.join("en")
    } else {
        dir.into()
    })
    .unwrap();
    let cases: Vec<Value> = serde_json::from_str(include_str!("poe2.json")).unwrap();
    assert_eq!(cases.len(), 32);
    for c in cases {
        let id = c["case"].as_str().unwrap();
        let t = c["text"].as_str().unwrap();
        let p = parse(t, Poe2, &d).unwrap();
        // Keep the original expectations in JSON. Correct copy/paste errors using the printed item.
        let reference = match id {
            "UnidentifiedTier" => "Sapphire Ring",
            "UncutSupportGem" => "Uncut Support Gem",
            "RareMap" => "Waystone (Tier 14)",
            "RareMapFakeAllProps" => "Waystone (Tier 16)",
            "Map8Mod" => "Waystone (Tier 15)",
            _ => c["refName"].as_str().unwrap(),
        };
        assert_eq!(p.ref_name, reference, "{id}");
        let rarity = match id {
            "RareMap" | "RareMapFakeAllProps" | "Map8Mod" => "Rare",
            "MetaSkillGem" => "Gem",
            _ => c["rarity"].as_str().unwrap_or("Currency"),
        };
        assert_eq!(format!("{:?}", p.rarity.unwrap()), rarity, "{id}");
        let num = |key: &str| c[key].as_u64().map(|n| n as u32);
        assert_eq!(
            p.item_level,
            match id {
                "NormalShield" => Some(54),
                "RareMap" => Some(82),
                "RareMapFakeAllProps" => Some(79),
                "Map8Mod" => Some(81),
                _ => num("itemLevel"),
            },
            "{id}"
        );
        assert_eq!(p.quality, num("quality"), "{id}");
        assert_eq!(p.gem_level, num("gemLevel"), "{id}");
        assert_eq!(
            p.map_tier,
            num("mapTier").or((id == "Map8Mod").then_some(15)),
            "{id}"
        );
        assert_eq!(
            p.unidentified,
            matches!(
                id,
                "UnidentifiedBase" | "UnidentifiedTier" | "RequiresOneAttribute"
            )
        );
        assert_eq!(
            p.corrupted,
            matches!(
                id,
                "TwoLineOneImplicitItem"
                    | "RareMapFakeAllProps"
                    | "Map8Mod"
                    | "ItemAllTheModifierTypes"
                    | "BowThreeAugments"
            ),
            "{id}"
        );
        let count = |k| p.modifiers.iter().filter(|m| m.kind == k).count() as u32;
        assert_eq!(count(Enchant), num("enchantCount").unwrap_or_default());
        assert_eq!(count(Rune), t.matches("(rune)").count() as u32);
        assert_eq!(count(Skill), t.matches("Grants Skill: ").count() as u32);
        let implicit = match id {
            "WandRareItem" | "NormalShield" => 0,
            "Mageblood" => 2,
            _ => num("implicitCount").unwrap_or_default(),
        };
        assert_eq!(count(Implicit), implicit, "{id}");
        let expected = match id {
            "RareMap" | "RareMapFakeAllProps" => 6,
            "Map8Mod" => 8,
            _ => ["prefixCount", "suffixCount", "uniqueAffixCount"]
                .into_iter()
                .filter_map(num)
                .sum(),
        };
        assert_eq!(
            count(Explicit) + count(Crafted) + count(Fractured) + count(Desecrated),
            expected,
            "{id}"
        );
        assert!(p.modifiers.iter().all(|m| !m.lines.is_empty()));
    }
}
