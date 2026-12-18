pub mod prints;
use super::client::DataSources;
use data::panel::ladder::{ExchangeScope, LiquidationModel};
use iced::Task;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub struct SourcePeak {
    pub price: f64,
    pub tiers: [f64; 5],
    pub cumulative: f64,
}
impl SourcePeak {
    pub fn strength(self) -> f64 {
        self.tiers.iter().sum()
    }
}
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct Level {
    pub price: f64,
    pub tiers: [f64; 5],
    pub cumulative: f64,
    #[serde(skip)]
    pub inputs: Option<[Option<SourcePeak>; 3]>,
}
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct Map {
    #[serde(default)]
    pub from_viewer: bool,
    pub mark: f64,
    #[serde(skip)]
    pub references: Option<[Option<f64>; 3]>,
    pub updated: u64,
    pub points: Vec<Level>,
}
pub type Output = Result<Option<Arc<Map>>, String>;
#[derive(Default)]
pub struct Feed {
    pub map: Option<Arc<Map>>,
    pub error: Option<String>,
    next: Option<Instant>,
    pending: Option<(uuid::Uuid, iced::task::Handle)>,
    cache_loaded: bool,
    restoring: bool,
    failures: u8,
    manual_requested: bool,
}
impl Feed {
    pub fn request_refresh(&mut self) {
        self.manual_requested = true;
    }

    pub fn poll<M: Send + 'static>(
        &mut self,
        now: Instant,
        ticker: Option<exchange::TickerInfo>,
        scope: ExchangeScope,
        model: LiquidationModel,
        sources: &DataSources,
        message: impl Fn(uuid::Uuid, Output) -> M + Send + 'static,
    ) -> Option<Task<M>> {
        if model == LiquidationModel::Consensus {
            return None;
        }
        let Some(ticker) = ticker else {
            self.pending = None;
            self.manual_requested = false;
            if self.map.is_none() || self.error.is_some() {
                self.next = None;
            }
            return None;
        };
        if self.pending.is_some() || (!self.manual_requested && self.next.is_some_and(|t| t > now))
        {
            return None;
        }
        let id = uuid::Uuid::new_v4();
        let previous = self.map.as_ref().map_or(0, |m| m.updated);
        let using_viewer = self.map.as_ref().is_some_and(|m| m.from_viewer);
        let sources = sources.clone();
        self.restoring = !self.cache_loaded && model != LiquidationModel::BinanceOi;
        let restoring = self.restoring;
        let force = !restoring && std::mem::take(&mut self.manual_requested);
        let (task, handle) = Task::perform(
            async move {
                if restoring {
                    return tokio::task::spawn_blocking(move || read_snapshot(scope, model))
                        .await
                        .map_err(|_| "缓存读取任务中断")?;
                }
                match model {
                    LiquidationModel::CoinAnk | LiquidationModel::CoinGlass => {
                        load(scope, model, previous, force, using_viewer).await
                    }
                    LiquidationModel::Consensus => unreachable!("consensus uses existing feeds"),
                    LiquidationModel::BinanceOi => load_oi(sources, ticker).await,
                }
            },
            move |r| message(id, r),
        )
        .abortable();
        self.pending = Some((id, handle.abort_on_drop()));
        Some(task)
    }
    pub fn accept(&mut self, model: LiquidationModel, id: uuid::Uuid, result: Output) {
        if self.pending.as_ref().is_none_or(|(k, _)| *k != id) {
            return;
        }
        self.pending = None;
        if self.restoring {
            self.cache_loaded = true;
            self.restoring = false;
            if let Ok(Some(map)) = result {
                self.map = Some(map);
                self.error = Some("已载入历史快照，正在刷新".into());
            }
            self.next = None;
            return;
        }
        let delay = match result {
            Ok(update) => {
                self.failures = 0;
                if let Some(map) = update {
                    self.map = Some(map);
                }
                self.error = None;
                if self.map.as_ref().is_some_and(|m| m.from_viewer) {
                    self.next = Some(Instant::now() + Duration::from_secs(10));
                    return;
                }
                match model {
                    LiquidationModel::CoinAnk => 6,
                    LiquidationModel::Consensus
                    | LiquidationModel::BinanceOi
                    | LiquidationModel::CoinGlass => 60,
                }
            }
            Err(e) => {
                if e.ends_with("加载中") {
                    self.next = Some(Instant::now() + Duration::from_secs(3));
                    if self.map.is_none()
                        || self.map.as_ref().is_some_and(|m| {
                            exchange::UnixMs::now().as_u64().saturating_sub(m.updated) > 120_000
                        })
                    {
                        self.error = Some(e);
                    }
                    return;
                }
                if self.error.as_ref() != Some(&e) {
                    log::warn!("{model} {e}");
                }
                let needs_login = e.contains("登录");
                self.error = Some(e);
                self.failures = self.failures.saturating_add(1);
                if needs_login {
                    30
                } else {
                    (3_u64 << self.failures.saturating_sub(1).min(4)).min(30)
                }
            }
        };
        self.next = Some(Instant::now() + Duration::from_secs(delay));
    }
}

#[cfg(target_os = "macos")]
#[path = "embedded.rs"]
pub mod embedded;

async fn load(
    scope: ExchangeScope,
    model: LiquidationModel,
    previous: u64,
    force: bool,
    using_viewer: bool,
) -> Output {
    let result = read_web(scope, model, previous, force).await;
    let map = match result {
        Ok(Some(m)) => m,
        Ok(None) => return Ok(None),
        Err(error) => {
            #[cfg(target_os = "macos")]
            if let Ok(Some(m)) =
                tokio::task::spawn_blocking(move || recent_viewer_snapshot(scope, model, previous))
                    .await
            {
                if m.updated == previous && using_viewer {
                    return Ok(None);
                }
                if m.updated > previous {
                    return save_web_snapshot(scope, model, m).await;
                }
            }
            return Err(error);
        }
    };
    save_web_snapshot(scope, model, map).await
}

#[cfg(target_os = "macos")]
fn recent_viewer_snapshot(
    scope: ExchangeScope,
    model: LiquidationModel,
    previous: u64,
) -> Option<Arc<Map>> {
    let own = snapshot_path(scope, model);
    let path = std::env::home_dir()?
        .join("Library/Application Support/BTC Liquidation Map")
        .join(own.file_name()?);
    if path == own
        || !matches!(
            std::env::current_exe().ok()?.file_name()?.to_str(),
            Some("flowsurface-orderflow")
        )
    {
        return None;
    }
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 8_000_000 {
        return None;
    }
    let mut m: Map = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let now = exchange::UnixMs::now().as_u64();
    if !eligible_viewer_snapshot(&m, previous, now) || !valid_snapshot(&m) {
        return None;
    }
    m.from_viewer = true;
    Some(Arc::new(m))
}

#[cfg(any(target_os = "macos", test))]
fn eligible_viewer_snapshot(m: &Map, previous: u64, now: u64) -> bool {
    !m.from_viewer && m.updated >= previous && now.saturating_sub(m.updated) <= 90_000
}

async fn read_web(
    scope: ExchangeScope,
    model: LiquidationModel,
    previous: u64,
    force: bool,
) -> Output {
    #[cfg(target_os = "macos")]
    let bytes = tokio::time::timeout(
        Duration::from_secs(18),
        embedded::read(scope, model, previous, force),
    )
    .await
    .map_err(|_| "内置网页读取超时")??;
    #[cfg(not(target_os = "macos"))]
    let bytes:Vec<u8>=Vec::new();
    let response: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "图表返回格式异常")?;
    if let Some(msg) = response["error"].as_str() {
        return Err(msg.to_string());
    }
    if response["unchanged"] == true && previous != 0 {
        return Ok(None);
    }
    let m: Map = serde_json::from_value(response).map_err(|_| "网页清算序列无效")?;
    if m.updated <= previous || !valid_snapshot(&m) {
        return Err("网页快照不完整或已过期".into());
    }
    Ok(Some(Arc::new(m)))
}

async fn save_web_snapshot(scope: ExchangeScope, model: LiquidationModel, m: Arc<Map>) -> Output {
    if data::intraday_start().is_some() {
        return Ok(Some(m));
    }
    let copy = m.clone();
    match tokio::task::spawn_blocking(move || write_snapshot(scope, model, &copy)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => log::warn!("清算图快照未保存：{e}"),
        Err(e) => log::warn!("清算图快照写入中断：{e}"),
    }
    Ok(Some(m))
}
fn valid_snapshot(m: &Map) -> bool {
    if m.updated == 0
        || m.updated > exchange::UnixMs::now().as_u64() + 10_000
        || !m.mark.is_finite()
        || m.mark <= 0.
        || m.points.len() < 2
        || m.points.len() > 50_000
        || !m.points.iter().any(|p| p.tiers.iter().any(|v| *v > 0.))
        || m.points.iter().any(|p| {
            !p.price.is_finite()
                || p.price <= 0.
                || !p.cumulative.is_finite()
                || p.cumulative < 0.
                || p.tiers.iter().any(|v| !v.is_finite() || *v < 0.)
        })
        || m.points.windows(2).any(|p| p[0].price >= p[1].price)
    {
        return false;
    }
    true
}

fn snapshot_path(scope: ExchangeScope, model: LiquidationModel) -> std::path::PathBuf {
    data::data_path(Some(&format!(
        "liquidation-{:?}-{}.json",
        model,
        scope.key()
    )))
}
fn read_snapshot(scope: ExchangeScope, model: LiquidationModel) -> Output {
    let path = snapshot_path(scope, model);
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let map: Map = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if !valid_snapshot(&map) {
        return Err("缓存格式无效".into());
    }
    Ok(Some(Arc::new(map)))
}
fn write_snapshot(scope: ExchangeScope, model: LiquidationModel, map: &Map) -> std::io::Result<()> {
    use std::io::Write;
    let path = snapshot_path(scope, model);
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut f = std::io::BufWriter::new(std::fs::File::create_new(&tmp)?);
        serde_json::to_writer(&mut f, map)?;
        f.flush()?;
        // A cancelled task may have already dispatched a blocking write.
        static SNAPSHOT_WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = SNAPSHOT_WRITER.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(Some(saved)) = read_snapshot(scope, model)
            && saved.updated > map.updated
        {
            return std::fs::remove_file(&tmp);
        }
        std::fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

async fn load_oi(s: DataSources, ticker: exchange::TickerInfo) -> Output {
    use data::liquidation::{Mark, estimate_live};
    use exchange::{Timeframe, UnixMs};
    if exchange::adapter::binance_cooldown::remaining_secs() > 0 {
        return Err("币安限流，暂停 OI 更新".into());
    }
    let history = async {
        s.exchange
            .fetch_open_interest(ticker, Timeframe::M5, None)
            .await
            .map_err(|e| e.to_string())
    };
    let marks = async {
        let res = s
            .exchange_http
            .get("https://fapi.binance.com/fapi/v1/markPriceKlines")
            .query(&[("symbol", "BTCUSDT"), ("interval", "5m"), ("limit", "305")])
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let rows: Vec<Vec<serde_json::Value>> = exchange::adapter::binance_cooldown::observe(res)
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(rows)
    };
    let live = prints::sample(&s, ExchangeScope::Binance);
    let (history, marks, live) = iced::futures::join!(history, marks, live);
    let oi = history?
        .into_iter()
        .map(|v| (v.time.as_u64(), v.value))
        .collect::<Vec<_>>();
    let marks = marks
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| {
            let num = |idx: usize| r.get(idx)?.as_str()?.parse().ok();
            Some(Mark {
                time: r.first()?.as_u64()?,
                high: num(2)?,
                low: num(3)?,
                close: num(4)?,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("标记价格格式异常")?;
    let live = live.map_err(|_| "币安持仓量暂不可用或已过期".to_string())?;
    let sample = (live.time, live.btc);
    let m = estimate_live(&oi, &marks, UnixMs::now().as_u64(), Some(sample))?;
    let mut cumulative = [0.; 2];
    let mut points = Vec::with_capacity(m.bands.len());
    for band in m.bands {
        let [a, b, c, d, e] = band.nominal;
        let sum = &mut cumulative[usize::from(band.short)];
        *sum += a + b + c + d + e;
        // Both scenario sides can round to the same base bin near the mark.
        let price = if band.short {
            band.price.max(m.mark)
        } else {
            band.price.min(m.mark.next_down())
        };
        points.push(Level {
            price,
            tiers: [a + b, c + d, e, 0., 0.],
            cumulative: *sum,
            inputs: None,
        });
    }
    points.sort_by(|a, b| a.price.total_cmp(&b.price));
    if points.is_empty() {
        return Err("当前没有可绘制的 OI 价格档".into());
    }
    Ok(Some(Arc::new(Map {
        points,
        from_viewer: false,
        mark: m.mark,
        references: None,
        updated: m.updated,
    })))
}

/// Fixed BTCUSDT price bands. Keep each source’s original peak independently in the shared range.
pub const CONSENSUS_STEP: f64 = 50.;
#[derive(Default)]
pub struct Consensus {
    health: Option<[(Option<u64>, bool, Option<String>); 3]>,
    key: [Option<u64>; 3],
    map: Option<Arc<Map>>,
    error: Option<String>,
}
impl Consensus {
    pub fn snapshot(
        &mut self,
        a: &Feed,
        b: &Feed,
        local: &Feed,
        now: u64,
    ) -> (&Option<Arc<Map>>, &Option<String>) {
        let feeds = [a, b, local];
        let sources = feeds.map(|feed| feed.map.as_deref());
        let key = sources.map(|m| m.map(|m| m.updated));
        let newest = key.iter().flatten().copied().max().unwrap_or(0);
        let stale = std::array::from_fn::<_, 3, _>(|i| {
            sources[i].is_some_and(|m| {
                feeds[i].error.is_some()
                    || now.saturating_sub(m.updated) > 120_000
                    || newest.saturating_sub(m.updated) > 90_000
            })
        });
        let errors = feeds.map(|f| f.error.as_deref());
        if self.key != key {
            self.key = key;
            self.map = combine(sources).map(Arc::new);
        }
        // Only reformat the timestamps when the snapshot or its health changes.
        let health = std::array::from_fn(|i| (key[i], stale[i], errors[i]));
        if self.health.as_ref().is_none_or(|last| {
            !last
                .iter()
                .zip(health)
                .all(|((t, s, e), (nt, ns, ne))| *t == nt && *s == ns && e.as_deref() == ne)
        }) {
            let mut notes = Vec::new();
            for (i, name) in ["CoinAnk", "CoinGlass", "OI"].into_iter().enumerate() {
                if stale[i] {
                    let mut note = format!("{name} 历史快照");
                    if errors[i].is_some_and(|e| e.contains("登录校验失败")) {
                        note.push_str("（登录校验失败）");
                    }
                    notes.push(note);
                } else if sources[i].is_none() && (i < 2 || errors[i].is_some()) {
                    notes.push(match errors[i] {
                        Some(e) => format!("{name}：{e}"),
                        None => format!("等待 {name}"),
                    });
                }
            }
            self.error = (!notes.is_empty()).then(|| notes.join(" · "));
            self.health = Some(health.map(|(t, s, e)| (t, s, e.map(str::to_owned))));
        }
        (&self.map, &self.error)
    }
}

fn combine(sources: [Option<&Map>; 3]) -> Option<Map> {
    use std::collections::BTreeMap;
    let mut bins = BTreeMap::<i64, [Option<SourcePeak>; 3]>::new();
    for (i, source) in sources.into_iter().enumerate() {
        let Some(source) = source else { continue };
        for level in &source.points {
            let k = (level.price / CONSENSUS_STEP).floor() as i64;
            let value = level.tiers.iter().sum::<f64>();
            let bin = bins.entry(k).or_default();
            if bin[i].is_none_or(|peak| value > peak.strength()) {
                bin[i] = Some(SourcePeak {
                    price: level.price,
                    tiers: level.tiers,
                    cumulative: level.cumulative,
                });
            }
        }
    }
    if bins.is_empty() {
        return None;
    }
    let points = bins
        .into_iter()
        .map(|(k, peaks)| Level {
            price: (k as f64 + 0.5) * CONSENSUS_STEP,
            tiers: [0.; 5],
            cumulative: 0.,
            inputs: Some(peaks),
        })
        .collect();
    Some(Map {
        from_viewer: false,
        mark: sources.iter().flatten().map(|m| m.mark).sum::<f64>()
            / sources.iter().flatten().count() as f64,
        references: Some(sources.map(|m| m.map(|m| m.mark))),
        updated: sources.iter().flatten().map(|m| m.updated).max()?,
        points,
    })
}

#[cfg(test)]
mod consensus_tests {
    use super::*;
    fn fixture(values: &[f64], scale: f64) -> Map {
        Map {
            from_viewer: false,
            mark: 1200.,
            references: None,
            updated: 1000,
            points: values
                .iter()
                .enumerate()
                .map(|(i, value)| Level {
                    price: 900. + 100. * i as f64,
                    tiers: [value * scale, 0., 0., 0., 0.],
                    cumulative: 0.,
                    inputs: None,
                })
                .collect(),
        }
    }
    #[test]
    fn viewer_fallback_rejects_expired_older_and_relayed_data() {
        let mut m = fixture(&[1., 2.], 1.);
        assert!(eligible_viewer_snapshot(&m, 500, 2000));
        assert!(!eligible_viewer_snapshot(&m, 1500, 2000));
        assert!(!eligible_viewer_snapshot(&m, 0, 92000));
        m.from_viewer = true;
        assert!(!eligible_viewer_snapshot(&m, 0, 2000));
    }
    #[test]
    fn independent_units_and_single_source_spikes() {
        let a = fixture(&[0., 4., 8., 0., 1.], 1.);
        let b = fixture(&[0., 9., 0., 0., 1.], 1e6);
        let map = combine([Some(&a), Some(&b), Some(&a)]).unwrap();
        let peak = map.points.iter().find(|p| p.price == 1025.).unwrap();
        let [ank, glass, local] = peak.inputs.unwrap();
        assert_eq!(local.unwrap().strength(), 4.);
        assert_eq!(ank.unwrap().strength(), 4.);
        assert_eq!(glass.unwrap().strength(), 9e6);
        assert_eq!(ank.unwrap().price, 1000.);
        let [ank, glass, _] = map
            .points
            .iter()
            .find(|p| p.price == 1125.)
            .unwrap()
            .inputs
            .unwrap();
        assert_eq!(ank.unwrap().strength(), 8.);
        assert_eq!(glass.unwrap().strength(), 0.);
    }
    #[test]
    fn comparison_includes_unshared_ranges_and_reference_band() {
        let web = fixture(&[0., 4., 8., 0., 1.], 1.);
        let mut oi = fixture(&[0., 4., 8., 0., 1.], 10.);
        oi.points[4].price = 38010.;
        let map = combine([Some(&web), Some(&web), Some(&oi)]).unwrap();
        let outer = map.points.last().unwrap();
        assert_eq!(outer.price, 38025.);
        let [ank, glass, local] = outer.inputs.unwrap();
        assert!(ank.is_none() && glass.is_none());
        assert_eq!(local.unwrap().price, 38010.);
        assert!(map.points.iter().any(|p| p.price == 1225.));
    }
    #[test]
    fn one_feed_failure_keeps_its_last_column_without_marking_peers_stale() {
        let web = Feed {
            map: Some(Arc::new(fixture(&[0., 4., 8., 0., 1.], 1.))),
            ..Default::default()
        };
        let mut oi = Feed {
            map: Some(Arc::new(fixture(&[0., 4., 8., 0., 1.], 10.))),
            ..Default::default()
        };
        let mut comparison = Consensus::default();
        let (map, _) = comparison.snapshot(&web, &web, &oi, 1000);
        let peak = map
            .as_ref()
            .unwrap()
            .points
            .iter()
            .find(|p| p.price == 1025.)
            .unwrap()
            .inputs
            .unwrap();
        assert_eq!(peak[2].unwrap().strength(), 40.);
        oi.error = Some("offline".into());
        let (map, error) = comparison.snapshot(&web, &web, &oi, 1000);
        assert!(error.as_deref().unwrap().starts_with("OI 历史快照"));
        let peaks = map
            .as_ref()
            .unwrap()
            .points
            .iter()
            .find(|p| p.price == 1025.)
            .unwrap()
            .inputs
            .unwrap();
        assert_eq!(peaks[2].unwrap().strength(), 40.);
        oi.error = None;
        assert!(comparison.snapshot(&web, &web, &oi, 1002).1.is_none());
        assert_eq!(peaks[0].unwrap().strength(), 4.);
        assert_eq!(peaks[1].unwrap().strength(), 4.);
    }
    #[test]
    fn one_website_can_recover_after_a_node_switch_while_the_other_updates() {
        fn feed(at: u64, scale: f64) -> Feed {
            let mut m = fixture(&[1., 2., 3.], scale);
            m.updated = at;
            Feed {
                map: Some(Arc::new(m)),
                ..Default::default()
            }
        }
        let local = Feed::default();
        let mut c = Consensus::default();
        let mut ank = feed(1000, 1.);
        let glass = feed(101000, 2.);
        ank.error = Some("网页未取得新数据".into());
        let (map, status) = c.snapshot(&ank, &glass, &local, 102000);
        let m = map.as_ref().unwrap();
        assert_eq!(m.points[0].inputs.unwrap()[0].unwrap().strength(), 1.);
        assert_eq!(m.points[0].inputs.unwrap()[1].unwrap().strength(), 2.);
        assert!(status.as_deref().unwrap().starts_with("CoinAnk 历史快照"));
        let (map, status) = c.snapshot(&feed(103000, 3.), &glass, &local, 103000);
        assert!(status.is_none());
        assert_eq!(
            map.as_ref().unwrap().points[0].inputs.unwrap()[0]
                .unwrap()
                .strength(),
            3.
        );
    }
    #[test]
    fn waiting_for_coinglass_keeps_other_columns_and_recovers() {
        let fresh = Feed {
            map: Some(Arc::new(fixture(&[1., 2., 3.], 1.))),
            ..Default::default()
        };
        let empty = Feed::default();
        let mut c = Consensus::default();
        let (partial, status) = c.snapshot(&fresh, &empty, &fresh, 1000);
        assert_eq!(status.as_deref(), Some("等待 CoinGlass"));
        assert_eq!(
            partial.as_ref().unwrap().references,
            Some([Some(1200.), None, Some(1200.)])
        );
        let (full, status) = c.snapshot(&fresh, &fresh, &fresh, 1001);
        assert!(status.is_none());
        assert!(
            full.as_ref().unwrap().points[0]
                .inputs
                .unwrap()
                .iter()
                .all(Option::is_some)
        );
        assert!(c.snapshot(&empty, &empty, &fresh, 1002).0.is_some());
    }
    #[test]
    fn stale_data_is_labelled_as_historical_when_all_sources_lag() {
        let a = Feed {
            map: Some(Arc::new(fixture(&[0., 4., 8., 0., 1.], 1.))),
            ..Default::default()
        };
        let mut c = Consensus::default();
        assert!(c.snapshot(&a, &a, &Feed::default(), 1000).0.is_some());
        let (map, status) = c.snapshot(&a, &a, &Feed::default(), 122000);
        assert!(map.is_some());
        assert!(status.as_deref().unwrap().contains("历史快照"));
    }
}
