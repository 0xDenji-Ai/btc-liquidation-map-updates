//! Executions and nearby open-interest samples. These never enter liquidation-map totals.
use super::DataSources;
use data::panel::ladder::{ExchangeScope as Scope, PrintSize};
use exchange::{
    PushFrequency, SizeUnit, Ticker, TickerInfo, Trade, UnixMs,
    adapter::{AdapterHandles, Exchange, MarketKind, StreamConfig},
    unit::qty::volume_size_unit,
};
use iced::{
    Subscription, Task,
    futures::{StreamExt, stream},
};
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "prints_link.rs"]
mod link;
const MAX_AGE: u64 = 300_000;
const MAX_GAP: u64 = 15_000;
const CAPACITY: usize = 128;
pub const VENUES: [Scope; 3] = [Scope::Binance, Scope::Okx, Scope::Bybit];

pub fn ticker(scope: Scope) -> Ticker {
    match scope {
        Scope::Binance => Ticker::new("BTCUSDT", Exchange::BinanceLinear),
        Scope::Okx => Ticker::new("BTC-USDT-SWAP", Exchange::OkexLinear),
        Scope::Bybit => Ticker::new("BTCUSDT", Exchange::BybitLinear),
        Scope::All => unreachable!("combined scope has no single contract"),
    }
}

pub fn includes(scope: Scope, source: Scope) -> bool {
    scope == Scope::All || scope == source
}
pub fn request(needs: &mut [u64; 3], scope: Scope, size: PrintSize) {
    let min = size.minimum();
    if min == 0 {
        return;
    }
    for v in VENUES {
        let n = &mut needs[v as usize];
        if includes(scope, v) && (*n == 0 || min < *n) {
            *n = min;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sample {
    pub time: u64,
    pub btc: f64,
}
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Change {
    Waiting,
    Missing,
    Sampled { delta: f64, span: u64, before: u64 },
}
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Print {
    pub venue: Scope,
    pub time: u64,
    pub price: f64,
    pub usdt: f64,
    pub sell: bool,
    pub change: Change,
}
impl Print {
    fn same_execution(&self, other: &Print) -> bool {
        self.venue == other.venue
            && self.time == other.time
            && (self.price - other.price).abs() < 0.00001
            && self.sell == other.sell
            && (self.usdt - other.usdt).abs() < 0.00001
    }

    pub fn direction(self) -> &'static str {
        if self.sell { "主动卖" } else { "主动买" }
    }
    pub fn status(self, now: u64) -> &'static str {
        match self.change {
            Change::Waiting if now.saturating_sub(self.time) <= MAX_GAP + 5000 => "等持仓量",
            Change::Waiting | Change::Missing => "持仓未知",
            Change::Sampled { delta, .. }
                if delta.abs() < (self.usdt / self.price * 0.10).max(0.01) =>
            {
                "变化较小"
            }
            Change::Sampled { delta, .. } if delta > 0. => "可能增仓",
            Change::Sampled { .. } => "同期减仓",
        }
    }
    pub fn brief(self, now: u64) -> String {
        match self.change {
            Change::Sampled { delta, .. } => format!("{}  OI {delta:+.3} BTC", self.status(now)),
            _ => self.status(now).into(),
        }
    }
    pub fn detail(self, now: u64) -> String {
        match self.change {
            Change::Sampled { delta, span, .. } => format!(
                "{}   OI {delta:+.3} BTC / {:.1}s",
                self.status(now),
                span as f64 / 1000.
            ),
            _ => self.status(now).into(),
        }
    }
}

#[derive(Clone, Default)]
pub struct Tape {
    recent: VecDeque<Print>,
    pub last: [u64; 3],
    pub oi: [u64; 3],
    pub blocked: [bool; 3],
}
impl Tape {
    pub fn visible(
        &self,
        scope: Scope,
        size: PrintSize,
        now: u64,
    ) -> impl Iterator<Item = Print> + '_ {
        self.recent.iter().copied().filter(move |p| {
            size != PrintSize::Off
                && includes(scope, p.venue)
                && p.usdt >= size.minimum() as f64
                && p.time <= now + 2000
                && now.saturating_sub(p.time) < MAX_AGE
        })
    }
}

#[derive(Default)]
struct Series {
    points: VecDeque<Sample>,
    pending: Option<(uuid::Uuid, iced::task::Handle)>,
    due: Option<Instant>,
    failures: u8,
    blocked: bool,
}
impl Series {
    fn change(&self, at: u64) -> Change {
        let Some(before) = self.points.iter().rev().find(|v| v.time < at) else {
            return Change::Missing;
        };
        if at - before.time > MAX_GAP {
            return Change::Missing;
        }
        let Some(after) = self.points.iter().find(|v| v.time > at) else {
            return Change::Waiting;
        };
        let span = after.time - before.time;
        if span > MAX_GAP {
            Change::Missing
        } else {
            Change::Sampled {
                before: before.time,
                delta: after.btc - before.btc,
                span,
            }
        }
    }
}
#[derive(Default)]
pub struct Monitor {
    pub tape: Arc<Tape>,
    needs: [u64; 3],
    series: [Series; 3],
    link: link::Link,
    latest: [u64; 3],
}
impl Monitor {
    pub fn wants(&self, v: Scope) -> bool {
        self.needs[v as usize] != 0
    }
    pub fn trades(&mut self, info: TickerInfo, trades: &[Trade]) -> bool {
        let Some(v) = VENUES.into_iter().find(|&v| ticker(v) == info.ticker) else {
            return false;
        };
        if !self.wants(v) {
            return false;
        }
        let now = UnixMs::now().as_u64();
        self.insert(v, trades, now, volume_size_unit() == SizeUnit::Quote);
        true
    }
    fn insert(&mut self, v: Scope, trades: &[Trade], now: u64, quote: bool) {
        let i = v as usize;
        let minimum = self.needs[i] as f64;
        if minimum == 0. {
            return;
        }
        for trade in trades {
            let time = trade.time.as_u64();
            if time > now + 2000 || now.saturating_sub(time) > MAX_GAP {
                continue;
            }
            self.latest[i] = self.latest[i].max(time);
            let usdt = MarketKind::LinearPerps.qty_in_quote_value(trade.qty, trade.price, quote);
            if usdt < minimum || !usdt.is_finite() {
                continue;
            }
            let price = trade.price.to_f64();
            if !price.is_finite() || price <= 0. {
                continue;
            }
            // Adapters may replay an overlapping batch. Never add two records
            // together, including trades at the same price on different venues.
            let p = Print {
                venue: v,
                time,
                price,
                sell: trade.is_sell,
                usdt,
                change: self.series[i].change(time),
            };
            if self.tape.recent.iter().any(|old| old.same_execution(&p)) {
                continue;
            }
            let tape = Arc::make_mut(&mut self.tape);
            let at = tape.recent.partition_point(|old| old.time > time);
            tape.recent.insert(at, p);
            tape.recent.truncate(CAPACITY);
        }
    }
    fn sample(&mut self, v: Scope, s: Sample) {
        let i = v as usize;
        let history = &mut self.series[i];
        if history.points.back().is_some_and(|p| p.time >= s.time) {
            return;
        }
        history.points.push_back(s);
        if history.points.len() > 16 {
            history.points.pop_front();
        }
        let tape = Arc::make_mut(&mut self.tape);
        tape.oi[i] = s.time;
        for p in tape
            .recent
            .iter_mut()
            .filter(|p| p.venue == v && p.change == Change::Waiting)
        {
            p.change = history.change(p.time);
        }
    }
    pub fn accept(&mut self, r: Reply) {
        let r = match r {
            Reply::Peer(id, v) => return self.accept_shared(id, v),
            Reply::Market(result) => result,
        };
        let i = r.venue as usize;
        let state = &mut self.series[i];
        if state.pending.as_ref().is_none_or(|(id, _)| *id != r.id) {
            return;
        }
        state.pending = None;
        match r.sample {
            Ok(sample) => {
                state.failures = 0;
                self.sample(r.venue, sample);
            }
            Err(error) => {
                state.failures = state.failures.saturating_add(1);
                state.blocked = error.blocked;
                Arc::make_mut(&mut self.tape).blocked[i] = state.blocked;
                state.due = Some(
                    Instant::now()
                        + Duration::from_secs(error.delay.max(5 << state.failures.min(5))),
                );
            }
        }
    }
    pub fn poll(&mut self, needs: [u64; 3], now: Instant, sources: &DataSources) -> Task<Reply> {
        let mut tasks = vec![];
        let ms = UnixMs::now().as_u64();
        if self
            .tape
            .last
            .iter()
            .zip(self.latest)
            .any(|(old, new)| new.saturating_sub(*old) >= 1000)
        {
            Arc::make_mut(&mut self.tape).last = self.latest;
        }
        if self
            .tape
            .recent
            .back()
            .is_some_and(|p| ms.saturating_sub(p.time) >= MAX_AGE)
        {
            Arc::make_mut(&mut self.tape)
                .recent
                .retain(|p| ms.saturating_sub(p.time) < MAX_AGE);
        }
        for v in VENUES {
            let i = v as usize;
            let following = self.shared_sample(i, ms);
            let state = &mut self.series[i];
            if needs[i] == 0 {
                if self.needs[i] != 0 {
                    self.series[i] = Series::default();
                    self.latest[i] = 0;
                    let tape = Arc::make_mut(&mut self.tape);
                    tape.last[i] = 0;
                    tape.oi[i] = 0;
                    tape.blocked[i] = false;
                    tape.recent.retain(|p| p.venue != v);
                }
                continue;
            }
            if following {
                continue;
            }
            if v == Scope::Binance && exchange::adapter::binance_cooldown::remaining_secs() > 0 {
                continue;
            }
            if state.pending.is_some() || state.blocked || state.due.is_some_and(|due| due > now) {
                continue;
            }
            let id = uuid::Uuid::new_v4();
            let sources = sources.clone();
            let (task, handle) =
                Task::perform(async move { sample(&sources, v).await }, move |sample| {
                    Reply::Market(MarketReply {
                        venue: v,
                        id,
                        sample,
                    })
                })
                .abortable();
            state.pending = Some((id, handle.abort_on_drop()));
            state.due = Some(now + Duration::from_secs(5));
            tasks.push(task);
        }
        self.needs = needs;
        if let Some(task) = self.share(now, ms) {
            tasks.push(task);
        }
        Task::batch(tasks)
    }
}
#[derive(Clone, Debug)]
pub enum Reply {
    Peer(uuid::Uuid, Option<Box<link::Snapshot>>),
    Market(MarketReply),
}
#[derive(Clone, Debug)]
pub struct MarketReply {
    venue: Scope,
    id: uuid::Uuid,
    sample: Result<Sample, Failure>,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Failure {
    blocked: bool,
    delay: u64,
}
#[derive(Default)]
pub struct Cache(tokio::sync::Mutex<Option<(Instant, Result<Sample, Failure>)>>);

pub async fn sample(s: &DataSources, v: Scope) -> Result<Sample, Failure> {
    let mut last = s.oi_cache[v as usize].0.lock().await;
    if let Some((time, result)) = *last {
        let ttl = match result {
            Ok(_) => 4,
            Err(e) if e.blocked => return Err(e),
            Err(e) => e.delay.max(5),
        };
        if time.elapsed() < Duration::from_secs(ttl) {
            return result;
        }
    }
    let result = fetch(&s.exchange_http, v).await;
    *last = Some((Instant::now(), result));
    result
}
async fn fetch(client: &reqwest::Client, v: Scope) -> Result<Sample, Failure> {
    let url = match v {
        Scope::Binance => "https://fapi.binance.com/fapi/v1/openInterest?symbol=BTCUSDT",
        Scope::Okx => {
            "https://www.okx.com/api/v5/public/open-interest?instType=SWAP&instId=BTC-USDT-SWAP"
        }
        Scope::Bybit => "https://api.bybit.com/v5/market/tickers?category=linear&symbol=BTCUSDT",
        Scope::All => return Err(Failure::default()),
    };
    if v == Scope::Binance {
        let delay = exchange::adapter::binance_cooldown::remaining_secs();
        if delay > 0 {
            return Err(Failure {
                blocked: false,
                delay,
            });
        }
    }
    let response = client
        .get(url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .map_err(|_| Failure::default())?;
    let response = if v == Scope::Binance {
        exchange::adapter::binance_cooldown::observe(response)
            .await
            .map_err(|_| Failure {
                blocked: false,
                delay: exchange::adapter::binance_cooldown::remaining_secs().min(7 * 86400),
            })?
    } else {
        response
    };
    if !response.status().is_success() {
        let code = response.status().as_u16();
        return Err(Failure {
            blocked: matches!(code, 401 | 403 | 418 | 451),
            delay: response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.parse().ok())
                .unwrap_or(if code == 429 { 60 } else { 5 })
                .min(86400),
        });
    }
    let body = response
        .json::<Value>()
        .await
        .map_err(|_| Failure::default())?;
    parse(v, &body, UnixMs::now().as_u64()).ok_or_else(Failure::default)
}
fn parse(v: Scope, body: &Value, now: u64) -> Option<Sample> {
    let (time, value) = match v {
        Scope::Binance if body["symbol"] == "BTCUSDT" => {
            (body["time"].as_u64()?, &body["openInterest"])
        }
        Scope::Bybit
            if body["retCode"] == 0 && body["result"]["list"][0]["symbol"] == "BTCUSDT" =>
        {
            (
                body["time"].as_u64()?,
                &body["result"]["list"][0]["openInterest"],
            )
        }
        Scope::Okx if body["code"] == "0" && body["data"][0]["instId"] == "BTC-USDT-SWAP" => (
            body["data"][0]["ts"].as_str()?.parse().ok()?,
            &body["data"][0]["oiCcy"],
        ),
        _ => return None,
    };
    let btc = value.as_str()?.parse::<f64>().ok()?;
    (btc.is_finite() && btc > 0. && time <= now + 2000 && now.saturating_sub(time) <= MAX_GAP)
        .then_some(Sample { time, btc })
}

// Subscribe only when the dashboard has no matching trade subscription.
// OKX contract counts require current contract metadata before normalization.
pub fn subscription(
    handles: &AdapterHandles,
    v: Scope,
    info: Option<TickerInfo>,
) -> Subscription<exchange::Event> {
    Subscription::run_with((handles.clone(), v as u8, info), |d| {
        let handles = d.0.clone();
        let venue = VENUES[d.1 as usize];
        let cached = d.2;
        stream::once(async move {
            let symbol = ticker(venue);
            let tick = cached.or_else(|| {
                (venue != Scope::Okx).then(|| TickerInfo::new(symbol, 0.1, 0.001, None))
            });
            let info = match tick {
                Some(i) => Some(i),
                None => handles
                    .fetch_ticker_metadata(symbol.exchange.venue(), &[MarketKind::LinearPerps])
                    .await
                    .ok()?
                    .get(&symbol)
                    .copied()
                    .flatten(),
            }?;
            if venue == Scope::Okx && info.contract_size.is_none() {
                return None;
            }
            Some(handles.trade_stream(&StreamConfig::new(
                vec![info],
                symbol.exchange,
                None,
                PushFrequency::ServerDefault,
            )))
        })
        .filter_map(iced::futures::future::ready)
        .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use exchange::unit::{Price, Qty};
    const T: u64 = 1720000000000;
    fn trade(sell: bool, time: u64, qty: f64) -> Trade {
        Trade {
            time: UnixMs(time),
            is_sell: sell,
            price: Price::from_f64(50_000.),
            qty: Qty::from_f64(qty),
        }
    }
    fn monitor() -> Monitor {
        Monitor {
            needs: [500_000; 3],
            ..Default::default()
        }
    }
    #[test]
    fn actual_trade_only_and_venue_matched_oi() {
        let mut m = monitor();
        let v = Scope::Binance;
        m.sample(
            v,
            Sample {
                time: T - 2000,
                btc: 200.,
            },
        );
        m.insert(
            v,
            &[
                trade(false, T, 9.),
                trade(false, T, 10.),
                trade(false, T, 10.),
            ],
            T,
            false,
        );
        m.insert(Scope::Okx, &[trade(true, T, 500_000.)], T, true);
        assert_eq!(m.tape.recent.len(), 2);
        m.sample(
            Scope::Okx,
            Sample {
                time: T + 1000,
                btc: 240.,
            },
        );
        let row = |m: &Monitor| {
            m.tape
                .visible(v, PrintSize::Fifty, T + 5000)
                .next()
                .unwrap()
        };
        assert_eq!(row(&m).change, Change::Waiting);
        m.sample(v, Sample { time: T, btc: 24. });
        assert_eq!(row(&m).change, Change::Waiting);
        m.sample(
            v,
            Sample {
                time: T + 3000,
                btc: 202.,
            },
        );
        assert_eq!(
            row(&m).change,
            Change::Sampled {
                delta: 2.,
                before: T - 2000,
                span: 5000
            }
        );
        assert_eq!(row(&m).status(T + 3000), "可能增仓");
        m.sample(
            v,
            Sample {
                time: T + 9000,
                btc: 144.,
            },
        );
        assert_eq!(row(&m).status(T + 9000), "可能增仓");
        assert_eq!(
            m.tape
                .visible(Scope::Okx, PrintSize::Fifty, T + 5000)
                .next()
                .unwrap()
                .status(T + 30000),
            "持仓未知"
        );
        assert_eq!(m.tape.visible(Scope::All, PrintSize::Hundred, T).count(), 0);
        assert_eq!(m.tape.visible(Scope::All, PrintSize::Off, T).count(), 0);
        assert_eq!(
            m.tape
                .visible(Scope::All, PrintSize::Fifty, T + MAX_AGE)
                .count(),
            0
        );
    }
    #[test]
    fn interest_gaps_and_small_changes_are_not_opening_signals() {
        let mut m = monitor();
        let v = Scope::Bybit;
        for (i, amount) in [100., 102., 101.8, 500.].into_iter().enumerate() {
            m.sample(
                v,
                Sample {
                    time: T + [0, 5000, 10000, 40000][i],
                    btc: amount,
                },
            );
        }
        m.sample(
            v,
            Sample {
                time: T + 20000,
                btc: 200.,
            },
        );
        assert_eq!(m.series[v as usize].change(T + 19000), Change::Missing);
        m.insert(
            v,
            &[trade(true, T + 1000, 10.), trade(true, T + 9000, 12.)],
            T + 11000,
            false,
        );
        assert_eq!(m.tape.recent[0].status(T + 11000), "变化较小");
        assert_eq!(m.tape.recent[1].status(T + 11000), "可能增仓");
        assert!(m.tape.recent[1].sell);
        m.sample(
            v,
            Sample {
                time: T + 43000,
                btc: 407.,
            },
        );
        m.insert(v, &[trade(false, T + 40500, 10.)], T + 44000, false);
        assert_eq!(m.tape.recent[0].status(T + 44000), "同期减仓");
        m.insert(v, &[trade(true, T, 30.)], T + 44000, false);
        assert_eq!(m.tape.recent.len(), 3);
    }
    #[test]
    fn caps_recent_eligible_trades_and_uses_lowest_requested_threshold() {
        let mut m = monitor();
        for j in 0..200 {
            m.insert(Scope::Binance, &[trade(false, T + j, 500000.)], T + j, true);
        }
        assert_eq!(m.tape.recent.len(), CAPACITY);
        assert_eq!(m.tape.recent[0].time, T + 199);
        let mut n = [0; 3];
        request(&mut n, Scope::All, PrintSize::Hundred);
        request(&mut n, Scope::Bybit, PrintSize::Ten);
        request(&mut n, Scope::Binance, PrintSize::Off);
        assert_eq!(n, [1_000_000, 1_000_000, 100_000]);
    }
    #[test]
    fn only_btc_units_and_correct_timestamps() {
        use serde_json::json;
        let okx = json!({"code":"0","data":[{"instId":"BTC-USDT-SWAP","oi":"52100","oiCcy":"521","ts":T.to_string()}]});
        assert_eq!(parse(Scope::Okx, &okx, T).unwrap().btc, 521.);
        assert!(parse(Scope::Okx, &okx, T + 30000).is_none());
        let wrong = json!({"symbol":"ETHUSDT","time":T,"openInterest":"20"});
        assert!(parse(Scope::Binance, &wrong, T).is_none());
        assert!(
            parse(
                Scope::Binance,
                &json!({"symbol":"BTCUSDT","time":T,"openInterest":"NaN"}),
                T
            )
            .is_none()
        );
    }
}
