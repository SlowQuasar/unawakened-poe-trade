use crate::Error;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};
use ureq::http::HeaderMap;

pub(crate) trait Clock {
    fn now(&self) -> Instant;
    fn sleep(&self, delay: Duration);
}
pub(crate) struct Real;
impl Clock for Real {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Endpoint {
    Search,
    Fetch,
    Leagues,
    Exchange,
}

struct Window {
    /// Rule name such as "ip" or "account". Each rule counts separately.
    rule: String,
    max: usize,
    width: Duration,
    penalty: u64,
    sent: VecDeque<Instant>,
}
impl Window {
    fn expire(&mut self, now: Instant) {
        while self
            .sent
            .front()
            .is_some_and(|t| now.duration_since(*t) >= self.width)
        {
            self.sent.pop_front();
        }
    }
}
struct Budget {
    windows: Vec<Window>,
    blocked: Option<Instant>,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            windows: vec![Window {
                rule: String::new(),
                max: 1,
                width: Duration::from_secs(5),
                penalty: 60,
                sent: VecDeque::new(),
            }],
            blocked: None,
        }
    }
}
fn triples(s: &str) -> impl Iterator<Item = (usize, u64, u64)> + '_ {
    s.split(',').filter_map(|part| {
        let mut fields = part.trim().split(':');
        let triple = (
            fields.next()?.parse().ok()?,
            fields.next()?.parse().ok()?,
            fields.next()?.parse().ok()?,
        );
        fields.next().is_none().then_some(triple)
    })
}
impl Budget {
    fn wait(&mut self, now: Instant) -> Duration {
        let mut delay = self
            .blocked
            .map_or(Duration::ZERO, |t| t.saturating_duration_since(now));
        for w in &mut self.windows {
            w.expire(now);
            if w.sent.len() >= w.max {
                delay = delay.max(
                    w.width
                        .saturating_sub(now.duration_since(w.sent[w.sent.len() - w.max])),
                )
            }
        }
        delay
    }
    /// Whether a request now still leaves enough for the user's own searches: a quarter of the long windows
    /// if the user is `looking` at what it is for, or else half of them.
    fn has_room(&mut self, now: Instant, looking: bool) -> bool {
        self.wait(now).is_zero() && self.windows.iter().all(|w| {
            let share = match w.max {
                ..=2 => w.max,
                max if w.width < Duration::from_secs(30) => max - 2,
                max if looking => max - max.div_ceil(4),
                max => max / 2,
            };
            w.sent.len() < share
        })
    }
    fn update(&mut self, now: Instant, status: u16, headers: &HeaderMap) -> Duration {
        let header = |key: &str| headers.get(key).and_then(|v| v.to_str().ok()).unwrap_or("");
        let mut names = header("x-rate-limit-rules").to_ascii_lowercase();
        if names.is_empty() {
            names = "ip".into();
        }
        let mut active = 0;
        // None as soon as one rule is unreadable: then the limits we already have stay in force.
        let mut limits = Some(Vec::new());
        for rule in names.split(',').map(str::trim) {
            let limit = header(&format!("x-rate-limit-{rule}"));
            let state: Vec<_> = triples(header(&format!("x-rate-limit-{rule}-state"))).collect();
            active = active.max(state.iter().map(|s| s.2).max().unwrap_or(0));
            let parsed: Vec<_> = triples(limit)
                .filter_map(|(max, width, penalty)| {
                    let used = state.iter().find(|s| s.1 == width)?.0;
                    ((1..=100_000).contains(&max) && width > 0)
                        .then(|| (rule.to_string(), max, width, penalty, used))
                })
                .collect();
            if parsed.len() == limit.split(',').count() {
                if let Some(all) = &mut limits {
                    all.extend(parsed);
                }
            } else {
                limits = None;
            }
        }
        if let Some(limits) = limits {
            // A new rule also counts requests that are on their way, which the site has not seen yet.
            let known = self.windows.iter().map(|w| &w.sent).max_by_key(|sent| sent.len()).cloned().unwrap_or_default();
            self.windows = limits
                .into_iter()
                .map(|(rule, max, width, penalty, used)| {
                    let width = Duration::from_secs(width.saturating_add(2));
                    let mut sent = self
                        .windows
                        .iter_mut()
                        .find(|w| w.rule == rule && w.width == width)
                        .map(|w| std::mem::take(&mut w.sent))
                        .unwrap_or_else(|| known.clone());
                    // The response itself consumed a slot, even if the reported state lags.
                    while sent.front().is_some_and(|t| now.duration_since(*t) >= width) {
                        sent.pop_front();
                    }
                    sent.resize(sent.len().max(used.min(max)).max(1), now);
                    Window { rule, max, width, penalty, sent }
                })
                .collect();
        }
        let retry = header("retry-after").trim();
        let retry = retry
            .parse::<u64>()
            .ok()
            .map(Duration::from_secs)
            .or_else(|| {
                httpdate::parse_http_date(retry)
                    .ok()?
                    .duration_since(SystemTime::now())
                    .ok()
            });
        let mut delay = retry.unwrap_or_default().max(Duration::from_secs(active));
        if status == 429 && delay.is_zero() {
            delay = Duration::from_secs(
                self.windows
                    .iter()
                    .map(|w| w.penalty)
                    .max()
                    .unwrap_or(60)
                    .max(60),
            );
        }
        if !delay.is_zero() {
            let until = now + delay.min(Duration::from_secs(u32::MAX.into()));
            self.blocked = Some(self.blocked.map_or(until, |t| t.max(until)));
        }
        self.wait(now)
    }
}

#[derive(Default)]
pub(crate) struct Limits(Mutex<[Budget; 4]>);
impl Limits {
    pub(crate) fn reserve(&self, endpoint: Endpoint, clock: &impl Clock) -> Result<(), Error> {
        loop {
            let mut budgets = self.0.lock().unwrap();
            let now = clock.now();
            let delay = budgets[endpoint as usize].wait(now);
            // Each operation needs only one slot per endpoint, so a clean budget always fits.
            let wait = if endpoint == Endpoint::Search {
                delay.max(budgets[Endpoint::Fetch as usize].wait(now))
            } else {
                delay
            };
            if wait >= Duration::from_millis(1500) {
                return Err(Error::RateLimited { wait });
            }
            if delay.is_zero() {
                for w in &mut budgets[endpoint as usize].windows {
                    w.sent.push_back(now)
                }
                return Ok(());
            }
            drop(budgets);
            clock.sleep(delay);
        }
    }
    /// For searches that can wait, see `Budget::has_room`.
    pub(crate) fn has_room(&self, clock: &impl Clock, looking: bool) -> bool {
        let mut budgets = self.0.lock().unwrap();
        let now = clock.now();
        [Endpoint::Search, Endpoint::Fetch].into_iter().all(|endpoint| budgets[endpoint as usize].has_room(now, looking))
    }
    pub(crate) fn update(
        &self,
        endpoint: Endpoint,
        status: u16,
        headers: &HeaderMap,
        clock: &impl Clock,
    ) -> Duration {
        self.0.lock().unwrap()[endpoint as usize].update(clock.now(), status, headers)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use Endpoint::*;
    struct Fake(Mutex<Instant>);
    impl Fake {
        fn new() -> Self {
            Self(Mutex::new(Instant::now()))
        }
    }
    impl Clock for Fake {
        fn now(&self) -> Instant {
            *self.0.lock().unwrap()
        }
        fn sleep(&self, d: Duration) {
            *self.0.lock().unwrap() += d
        }
    }
    fn headers(r: &str, s: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-rate-limit-ip", r.parse().unwrap());
        h.insert("x-rate-limit-ip-state", s.parse().unwrap());
        h
    }
    fn blocked(l: &Limits, c: &Fake, ms: u64) {
        assert!(
            matches!(l.reserve(Search,c),Err(Error::RateLimited{wait}) if wait==Duration::from_millis(ms))
        );
    }
    #[test]
    fn cold_and_short_wait() {
        let l = Limits::default();
        let c = Fake::new();
        let start = c.now();
        l.reserve(Search, &c).unwrap();
        blocked(&l, &c, 5000);
        c.sleep(Duration::from_millis(3500));
        blocked(&l, &c, 1500);
        c.sleep(Duration::from_millis(1));
        l.reserve(Search, &c).unwrap();
        assert_eq!(c.now() - start, Duration::from_secs(5));
    }
    #[test]
    fn catch_up_on_error_and_expire() {
        let l = Limits::default();
        let c = Fake::new();
        l.reserve(Search, &c).unwrap();
        l.update(
            Search,
            200,
            &headers("2:10:60,3:60:300", "1:10:0,1:60:0"),
            &c,
        );
        l.reserve(Search, &c).unwrap();
        blocked(&l, &c, 12000);
        l.update(
            Search,
            400,
            &headers("2:10:60,3:60:300", "3:60:0,1:10:0"),
            &c,
        );
        blocked(&l, &c, 62000);
        c.sleep(Duration::from_secs(62));
        l.reserve(Search, &c).unwrap();
    }
    #[test]
    fn a_new_rule_counts_requests_on_their_way() {
        let l = Limits::default();
        let c = Fake::new();
        l.update(Search, 200, &headers("5:5:60", "1:5:0"), &c);
        l.reserve(Search, &c).unwrap();
        l.reserve(Search, &c).unwrap();
        // The answer to the first of the two names another rule and knows nothing of the second.
        l.update(Search, 200, &headers("3:10:60", "2:10:0"), &c);
        blocked(&l, &c, 12000);
    }
    #[test]
    fn retry_and_penalty() {
        let l = Limits::default();
        let c = Fake::new();
        let mut h = headers("5:10:60", "1:10:20");
        h.insert("retry-after", "30".parse().unwrap());
        l.update(Search, 429, &h, &c);
        blocked(&l, &c, 30000);
        l.update(Search, 400, &headers("5:10:60", "2:10:45"), &c);
        blocked(&l, &c, 45000);
        c.sleep(Duration::from_secs(45));
        l.reserve(Search, &c).unwrap();
        l.update(Search, 429, &HeaderMap::new(), &c);
        blocked(&l, &c, 60000);
    }
    #[test]
    fn every_rule_counts() {
        let l = Limits::default();
        let c = Fake::new();
        let mut h = headers("5:10:60", "1:10:0");
        h.insert("x-rate-limit-rules", "Ip,Account".parse().unwrap());
        h.insert("x-rate-limit-account", "2:10:60".parse().unwrap());
        h.insert("x-rate-limit-account-state", "2:10:0".parse().unwrap());
        l.update(Search, 200, &h, &c);
        blocked(&l, &c, 12000);
        // An unreadable rule must not loosen what is already known.
        h.insert("x-rate-limit-account", "?".parse().unwrap());
        l.update(Search, 200, &h, &c);
        blocked(&l, &c, 12000);
    }
    #[test]
    fn fetch_preflight() {
        let l = Limits::default();
        let c = Fake::new();
        l.reserve(Search, &c).unwrap();
        l.reserve(Fetch, &c).unwrap();
        l.update(Fetch, 200, &headers("1:10:60", "1:10:0"), &c);
        blocked(&l, &c, 12000);
    }
    #[test]
    fn what_can_wait_leaves_room() {
        let l = Limits::default();
        let c = Fake::new();
        // Nothing is known about the limit, so one request finds out.
        assert!(l.has_room(&c, false));
        l.reserve(Search, &c).unwrap();
        assert!(!l.has_room(&c, false));
        l.update(Search, 200, &headers("5:10:60,12:300:60", "1:10:0,1:300:0"), &c);
        for _ in 0..2 {
            assert!(l.has_room(&c, false));
            l.reserve(Search, &c).unwrap();
        }
        // Three of five, and the user can still search twice.
        assert!(!l.has_room(&c, false));
        l.reserve(Search, &c).unwrap();
        l.reserve(Search, &c).unwrap();
        c.sleep(Duration::from_secs(12));
        assert!(l.has_room(&c, false));
        l.reserve(Search, &c).unwrap();
        // Half of what the long limit allows. What the user looks at may use three quarters.
        c.sleep(Duration::from_secs(12));
        assert!(!l.has_room(&c, false));
        for _ in 0..3 {
            assert!(l.has_room(&c, true));
            l.reserve(Search, &c).unwrap();
            c.sleep(Duration::from_secs(12));
        }
        assert!(!l.has_room(&c, true));
        // The listings have a limit of their own.
        c.sleep(Duration::from_secs(302));
        assert!(l.has_room(&c, false));
        l.update(Fetch, 200, &headers("6:60:60", "3:60:0"), &c);
        assert!(!l.has_room(&c, false));
    }
    #[test]
    fn last_slot() {
        let l = Limits::default();
        let c = Fake::new();
        l.update(Search, 200, &headers("2:10:60", "1:10:0"), &c);
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let run = || {
                barrier.wait();
                l.reserve(Search, &c).is_ok()
            };
            let a = scope.spawn(run);
            let b = scope.spawn(run);
            assert_ne!(a.join().unwrap(), b.join().unwrap());
        });
    }
}
