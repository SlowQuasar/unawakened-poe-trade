//! What the runes of an expedition do. The rune in the crowned slot of a remnant also changes all monsters
//! that are dug up after it, so it can matter more than the reward.

use std::sync::OnceLock;

use serde::Deserialize;

use crate::settings::t;

/// How good it is to carry a rune on. Players agree on the best ones, see the guides of December 2026 on
/// begchi.com and raidrelay.com.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rating {
    /// Makes the monsters harder to kill, or kills the player, and gives nothing.
    Bad,
    Plain,
    Fair,
    Good,
    Best,
}

/// In the order of `runes.png`.
#[derive(Deserialize)]
struct Rune {
    id: String,
    en: String,
    ko: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct About {
    pub name: String,
    pub effect: &'static str,
    pub rating: Rating,
}

/// The effect in short, from the text of the game.
fn effect(id: &str) -> Option<(Rating, &'static str)> {
    use Rating::*;
    Some(match id {
        "Opulent" => (Best, t("몬스터 희귀도 증가", "higher monster rarity")),
        "Power" => (Good, t("다른 룬 강화", "empowers the other runes")),
        "Death" => (Good, t("더 강한 몬스터로 합쳐짐", "slain monsters merge")),
        "Bond" => (Good, t("희귀 몬스터 증가", "more rare monsters")),
        "Time" => (Fair, t("더 높은 희귀도로 재소환", "respawn at a higher rarity")),
        "Oath" => (Fair, t("동료를 부르는 몬스터", "monsters that summon allies")),
        "Rebirth" => (Fair, t("사망 시 부활", "rebirth on death")),
        "Wisdom" => (Plain, t("경험치 증가", "more experience")),
        "Fire" => (Plain, t("화염 피해 추가", "extra fire damage")),
        "Cold" => (Plain, t("냉기 피해 추가", "extra cold damage")),
        "Lightning" => (Plain, t("번개 피해 추가", "extra lightning damage")),
        "Tempest" => (Plain, t("감전·냉각 면역", "no shock or chill")),
        "Momentum" => (Plain, t("이동 속도 증가", "faster monsters")),
        "Toxic" => (Plain, t("중독 · 맹독성 폭발물", "poison, toxic volatiles")),
        "Electrocuting" => (Plain, t("전기 처형 · 감전 지대", "electrocution, shocked ground")),
        "Cyclonic" => (Plain, t("노출 · 방어구 파괴", "exposure, armour break")),
        "Tidal" => (Plain, t("해일 생성", "tidal waves")),
        "Gasp" => (Plain, t("화염 피해 · 점화 지대", "fire damage, ignited ground")),
        "Moon" => (Plain, t("달의 광선", "moon beams")),
        "Rage" => (Plain, t("주기적으로 격앙", "monsters enrage")),
        "Sky" => (Plain, t("원소 회오리", "elemental tornados")),
        "Earth" => (Plain, t("대지의 첨탑", "earthly spires")),
        "Life" => (Plain, t("생명력 공유", "shared life")),
        "Soul" => (Plain, t("영혼의 결합", "union of souls")),
        "Protective" => (Bad, t("근접 보호막", "proximity shields")),
        "Ward" => (Bad, t("룬 수호", "runic ward")),
        "Adaptive" => (Bad, t("피해에 적응", "adaptation")),
        "Vision" => (Bad, t("저주·감전·냉각 반사", "reflects curses, shock and chill")),
        "Prismatic" => (Bad, t("원소 저항 증가", "elemental resistances")),
        "Arcane" => (Bad, t("에너지 보호막 · 기절 폭발", "energy shield, stunning nova")),
        "Bloodletting" => (Bad, t("생명력 흡수 · 타락한 피", "life leech, corrupted blood")),
        "Stone" => (Bad, t("방어구 · 대지의 감옥", "armour, earthly prison")),
        "Celestial" => (Bad, t("사망 시 폭발", "explosions on death")),
        _ => return None,
    })
}

/// `rune`: its place in `runes.png`.
pub fn about(rune: usize, english: bool) -> Option<About> {
    static RUNES: OnceLock<Vec<Rune>> = OnceLock::new();
    let all = RUNES.get_or_init(|| include_str!("../../data/poe2/runes.ndjson").lines().filter_map(|line| serde_json::from_str(line).ok()).collect());
    let rune = all.get(rune)?;
    let (rating, effect) = effect(&rune.id)?;
    Some(About { name: if english { &rune.en } else { &rune.ko }.clone(), effect, rating })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// Worth a divine orb or more, which no rune makes up for.
    Reward,
    Rune,
    /// No rune is worth carrying on, so the reward decides.
    Price,
}

/// Which line to choose, from the worth of each reward in divine orbs and the rune that is carried on.
/// None: no rune is carried on, or nothing is known about the prices.
pub fn advise(lines: &[(Option<f64>, Option<Rating>)]) -> Option<(usize, Why)> {
    let most = |good: &dyn Fn(Rating) -> bool, rated: bool| {
        let lines = lines.iter().enumerate().filter(|(_, (_, rating))| !rated || rating.is_some_and(good));
        lines.max_by(|(a, one), (b, other)| {
            let worth = |line: &(Option<f64>, Option<Rating>)| line.0.unwrap_or(-1.0);
            let rating = if rated { one.1.cmp(&other.1) } else { std::cmp::Ordering::Equal };
            // The upper one if they are equal.
            rating.then(worth(one).total_cmp(&worth(other))).then(b.cmp(a))
        })
    };
    lines.iter().find(|(_, rating)| rating.is_some())?;
    let dearest = most(&|_| true, false).filter(|(_, (worth, _))| worth.is_some());
    if let Some((index, _)) = dearest.filter(|(_, (worth, _))| worth.is_some_and(|worth| worth >= 1.0)) {
        return Some((index, Why::Reward));
    }
    match most(&|rating| rating >= Rating::Fair, true) {
        Some((index, _)) => Some((index, Why::Rune)),
        None => dearest.map(|(index, _)| (index, Why::Price)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Rating::*;

    #[test]
    fn every_rune_is_known() {
        let all: Vec<About> = (0..33).map(|rune| about(rune, false).unwrap()).collect();
        assert!(about(33, false).is_none());
        assert!(all.iter().all(|rune| rune.name.ends_with('룬') && !rune.effect.is_empty()));
        let best: Vec<&str> = all.iter().filter(|rune| rune.rating == Best).map(|rune| rune.name.as_str()).collect();
        assert_eq!(best, ["풍요 룬"]);
        assert_eq!(about(20, true).unwrap().name, "Opulent Rune");
    }

    #[test]
    fn weighs_the_reward_against_the_rune() {
        let line = |worth: f64, rating| (Some(worth), rating);
        // The best rune is worth more than a few exalted orbs, but not more than a divine orb.
        let list = [line(0.001, Some(Best)), line(0.03, Some(Plain)), line(0.06, Some(Plain)), line(0.05, None)];
        assert_eq!(advise(&list), Some((0, Why::Rune)));
        assert_eq!(advise(&[list[0], line(1.0, None)]), Some((1, Why::Reward)));
        // Of equal runes, the one with the better reward.
        assert_eq!(advise(&[line(0.01, Some(Good)), line(0.02, Some(Good)), line(0.9, Some(Fair))]), Some((1, Why::Rune)));
        assert_eq!(advise(&[(None, Some(Best)), line(0.5, Some(Good))]), Some((0, Why::Rune)));
        assert_eq!(advise(&[line(0.01, Some(Plain)), line(0.02, Some(Bad)), line(0.9, None)]), Some((2, Why::Price)));
        assert_eq!(advise(&[line(0.02, Some(Bad)), line(0.02, Some(Plain))]), Some((0, Why::Price)));
        // No slot is crowned.
        assert_eq!(advise(&[line(5.0, None), line(0.02, None)]), None);
        assert_eq!(advise(&[(None, Some(Bad)), (None, None)]), None);
        assert_eq!(advise(&[]), None);
    }
}
