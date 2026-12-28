//! What a divine orb is worth, from poe.ninja. It does not count against the trade site's limit.

use std::collections::HashMap;
use std::time::Duration;

use core_types::Game;
use serde::Deserialize;

use crate::client::{Error, encode};

#[derive(Deserialize)]
struct Overview {
    lines: Vec<Line>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    id: String,
    primary_value: Option<f64>,
}

/// The currencies people pay with, and how many of each buy one divine orb.
fn read(game: Game, data: &[u8]) -> Result<Vec<(&'static str, f64)>, Error> {
    let overview: Overview = serde_json::from_slice(data).map_err(|error| Error::Parse(error.to_string()))?;
    let values: HashMap<_, _> =
        overview.lines.into_iter().filter_map(|line| Some((line.id, line.primary_value.filter(|value| *value > 0.0)?))).collect();
    let divine = *values.get("divine").ok_or_else(|| Error::Parse("no divine orb".into()))?;
    let wanted: &[&str] = match game {
        Game::Poe1 => &["chaos"],
        Game::Poe2 => &["exalted", "chaos"],
    };
    Ok(wanted.iter().filter_map(|id| Some((*id, divine / values.get(*id)?))).collect())
}

pub fn divine_rates(game: Game, league: &str) -> Result<Vec<(&'static str, f64)>, Error> {
    let game_path = match game {
        Game::Poe1 => "poe1",
        Game::Poe2 => "poe2",
    };
    let url = format!(
        "https://poe.ninja/{game_path}/api/economy/exchange/current/overview?league={}&type=Currency",
        encode(league)
    );
    let agent = crate::client::agent(Duration::from_secs(10));
    let mut response = agent.get(&url).call().map_err(|error| Error::Network(error.to_string()))?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(Error::Http { status: status.as_u16(), message: status.to_string() });
    }
    let data = response.body_mut().read_to_vec().map_err(|error| Error::Network(error.to_string()))?;
    read(game, &data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whichever_currency_the_site_counts_in() {
        let chaos = br#"{"lines":[{"id":"chaos","primaryValue":1},{"id":"divine","primaryValue":790},{"id":"x","primaryValue":null}]}"#;
        assert_eq!(read(Game::Poe1, chaos).unwrap(), [("chaos", 790.0)]);
        let divine = br#"{"lines":[{"id":"exalted","primaryValue":0.0025},{"id":"divine","primaryValue":1},{"id":"chaos","primaryValue":0.05}]}"#;
        assert_eq!(read(Game::Poe2, divine).unwrap(), [("exalted", 400.0), ("chaos", 20.0)]);
        assert!(read(Game::Poe1, br#"{"lines":[]}"#).is_err());
    }

    #[test]
    #[ignore = "two live requests to poe.ninja"]
    fn live() {
        for game in [Game::Poe1, Game::Poe2] {
            let rates = divine_rates(game, "Standard").unwrap();
            println!("{game:?} {rates:?}");
            assert!(!rates.is_empty() && rates.iter().all(|(_, rate)| *rate > 1.0));
        }
    }
}
