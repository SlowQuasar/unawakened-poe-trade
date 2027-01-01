//! The prices of PoE2 currency from poe.ninja, for the price window and for expeditions.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use trade::{CoinList, Coins};

use crate::settings;

/// After a request failed.
const RETRY: Duration = Duration::from_secs(4 * 60);

#[derive(Default)]
pub struct Cache {
    /// None: not read from the disk yet.
    coins: Option<Coins>,
    /// When a request failed.
    failed: Option<Instant>,
    asking: bool,
}

pub type Shared = Arc<Mutex<Cache>>;

/// Holds the last prices, so there is something to show at once and while the site is down.
fn file() -> Option<std::path::PathBuf> {
    settings::folder().filter(|_| !cfg!(test)).map(|folder| folder.join("poe2-prices.json"))
}

pub fn unix_time() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

impl Cache {
    /// The prices of this league, as far as they are known.
    pub fn of(&mut self, league: &str) -> &mut Coins {
        if self.coins.is_none() {
            let read = |file| serde_json::from_slice(&std::fs::read(file).ok()?).ok();
            self.coins = file().and_then(read);
        }
        if self.coins.as_ref().is_none_or(|coins| coins.league() != league) {
            (self.coins, self.failed) = (None, None);
        }
        self.coins.get_or_insert_with(|| Coins::new(league))
    }

    pub fn asking(&self) -> bool {
        self.asking
    }

    /// Whether the last request failed, so that the next one waits.
    pub fn failed(&self) -> bool {
        self.failed.is_some_and(|failed| failed.elapsed() < RETRY)
    }
}

/// Gets these lists on a thread of its own, unless one does that already. `arrived` sees the prices
/// after each list and ends the work with true.
pub fn fetch(shared: &Shared, mut cache: MutexGuard<Cache>, league: String, kinds: Vec<&'static str>, mut arrived: impl FnMut(&Coins) -> bool + Send + 'static) {
    if kinds.is_empty() || cache.asking || cache.failed() {
        return;
    }
    cache.asking = true;
    drop(cache);
    let shared = shared.clone();
    std::thread::spawn(move || {
        for kind in kinds {
            let list = CoinList::fetch(&league, kind, unix_time());
            let mut cache = shared.lock().unwrap();
            // The user may have changed the league meanwhile.
            let Some(coins) = cache.coins.as_mut().filter(|coins| coins.league() == league) else { break };
            match list {
                Ok(list) => {
                    coins.put(kind, list);
                    if arrived(coins) {
                        break;
                    }
                }
                Err(error) => {
                    eprintln!("no currency prices for {kind}: {error:?}");
                    cache.failed = Some(Instant::now());
                    // One list that is gone must not hide the others.
                    if matches!(error, trade::Error::Network(_)) {
                        break;
                    }
                }
            }
        }
        let mut cache = shared.lock().unwrap();
        cache.asking = false;
        if let (Some(file), Some(coins)) = (file(), &cache.coins)
            && let Ok(text) = serde_json::to_string(coins)
            && let Err(error) = std::fs::write(file, text)
        {
            eprintln!("cannot keep the currency prices: {error}");
        }
    });
}
