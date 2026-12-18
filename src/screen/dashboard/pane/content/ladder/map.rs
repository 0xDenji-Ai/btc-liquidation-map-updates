use super::Message;
use crate::connector::liquidation::prints::{self, Print};
use crate::connector::liquidation::{Level, Map, SourcePeak};
use data::panel::ladder::PrintSize;
use data::panel::ladder::{ExchangeScope, LiquidationModel};
const GROUPS: [&str; 3] = ["25–40×", "50–70×", "80–100×"];
const BIN: f64 = 2.;
use iced::{
    Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::{
        canvas::{self, Canvas, Frame, Path, Stroke, Text},
        column, row, rule, text,
    },
};
use std::{cell::RefCell, collections::BTreeMap, sync::Arc};
const LONG: Color = Color::from_rgb8(251, 116, 131);
const SHORT: Color = Color::from_rgb8(65, 211, 177);
const CURRENT: Color = Color::from_rgb8(255, 210, 120);

const TIER_COLORS: [Color; 3] = [
    Color::from_rgb8(255, 244, 190),
    Color::from_rgb8(255, 166, 72),
    Color::from_rgb8(220, 73, 40),
];

const EXCHANGE_COLORS: [Color; 4] = [
    Color::from_rgb8(252, 199, 72),
    Color::from_rgb8(116, 179, 246),
    Color::from_rgb8(210, 144, 231),
    Color::from_rgb8(115, 201, 155),
];
const COINGLASS_COLORS: [Color; 5] = [
    TIER_COLORS[0],
    Color::from_rgb8(255, 210, 125),
    TIER_COLORS[1],
    Color::from_rgb8(246, 115, 47),
    TIER_COLORS[2],
];

fn money(v: f64) -> String {
    if v >= 1e8 {
        format!("{:.2}亿", v / 1e8)
    } else if v >= 1e4 {
        format!("{:.2}万", v / 1e4)
    } else {
        format!("{v:.0}")
    }
}
fn tick(ideal: f64) -> f64 {
    let ideal = ideal.max(BIN);
    let base = 10f64.powf(ideal.log10().floor());
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|x| x * base)
        .find(|x| *x >= ideal)
        .unwrap_or(base * 10.)
        .max(BIN)
}

#[derive(Default)]
struct SourceStatus {
    time: Option<u64>,
    stamp: String,
    from_viewer: bool,
    stale: bool,
    error: Option<String>,
}
impl SourceStatus {
    fn update(&mut self, feed: &crate::connector::liquidation::Feed, now: u64) {
        let time = feed.map.as_ref().map(|m| m.updated);
        if self.time != time {
            self.time = time;
            self.stamp = time
                .and_then(|t| chrono::DateTime::from_timestamp_millis(t as i64))
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default();
        }
        self.from_viewer = feed.map.as_ref().is_some_and(|m| m.from_viewer);
        self.stale = time.is_some_and(|t| now.saturating_sub(t) > 120_000 || feed.error.is_some());
        if self.error != feed.error {
            self.error.clone_from(&feed.error);
        }
    }
    fn label(&self, name: &str) -> String {
        if self.time.is_none() {
            return format!(
                "{name}  {}",
                match self.error.as_deref() {
                    Some(e) if e.contains("登录") => "需登录",
                    Some(e) if !e.contains("加载") => "重试中",
                    _ => "加载中",
                }
            );
        }
        if self.stale {
            let reason = if self.error.as_ref().is_some_and(|e| e.contains("登录")) {
                "需登录"
            } else {
                "历史"
            };
            return format!("{name}  {} · {reason}", self.stamp);
        }
        let origin = if self.from_viewer {
            " · 独立版"
        } else {
            ""
        };
        format!("{name}  {}{origin}", &self.stamp[6..])
    }
}

#[derive(Default)]
pub(super) struct Chart {
    pub(super) history: bool,
    pub(super) tape: Arc<prints::Tape>,
    pub(super) print_size: PrintSize,
    pub(super) refresh_requested: bool,
    statuses: [SourceStatus; 3],
    revision: u64,
    last_click: Option<std::time::Instant>,
    pub(super) hover: Option<Hover>,
    model: LiquidationModel,
    scope: ExchangeScope,
    pub data: Option<Arc<Map>>,
    pub error: Option<String>,
    pub latest: Option<(u64, f64)>,
    cache: canvas::Cache,
    extent: Option<(f64, f64)>,
    totals: [f64; 3],
    cumulative_peaks: [f64; 3],
}
impl Chart {
    pub(super) fn new(
        model: LiquidationModel,
        scope: ExchangeScope,
        latest: Option<(u64, f64)>,
    ) -> Self {
        Self {
            model,
            scope,
            latest,
            ..Default::default()
        }
    }
    pub(super) fn update_sources(
        &mut self,
        feeds: &[crate::connector::liquidation::Feed; 3],
    ) -> bool {
        let now = exchange::UnixMs::now().as_u64();
        let newest = self
            .hybrid()
            .then(|| {
                self.source_models()
                    .iter()
                    .filter_map(|&m| feeds[m as usize].map.as_ref().map(|m| m.updated))
                    .max()
            })
            .flatten();
        let mut changed = false;
        for (status, feed) in self.statuses.iter_mut().zip(feeds) {
            let was = status.stale;
            status.update(feed, now);
            status.stale |= newest
                .zip(status.time)
                .is_some_and(|(latest, t)| latest.saturating_sub(t) > 90_000);
            changed |= status.stale != was;
        }
        if changed {
            self.cache.clear();
            self.hover = None;
        }
        std::mem::take(&mut self.refresh_requested)
    }

    pub(super) fn request_refresh(&mut self) {
        if self.last_click.is_none_or(|t| t.elapsed().as_secs() >= 4) {
            self.last_click = Some(std::time::Instant::now());
            self.refresh_requested = true;
        }
    }
    fn source_models(&self) -> &'static [LiquidationModel] {
        use LiquidationModel::*;
        match self.model {
            CoinAnk => &[CoinAnk],
            CoinGlass => &[CoinGlass],
            BinanceOi => &[BinanceOi],
            Consensus if self.scope == ExchangeScope::Binance => &[CoinAnk, CoinGlass, BinanceOi],
            Consensus => &[CoinAnk, CoinGlass],
        }
    }
    fn historical_only(&self) -> bool {
        self.data.is_some()
            && !self.source_models().iter().any(|m| {
                let status = &self.statuses[*m as usize];
                status.time.is_some() && !status.stale
            })
    }
    fn hybrid(&self) -> bool {
        self.model == LiquidationModel::Consensus
    }
    fn local(&self) -> bool {
        self.model == LiquidationModel::BinanceOi
    }
    fn colors(&self) -> &'static [Color] {
        if self.scope != ExchangeScope::Binance {
            return match self.scope {
                ExchangeScope::Okx => &EXCHANGE_COLORS[1..2],
                ExchangeScope::Bybit => &EXCHANGE_COLORS[2..3],
                _ => &EXCHANGE_COLORS,
            };
        }
        if self.model == LiquidationModel::CoinGlass {
            &COINGLASS_COLORS
        } else {
            &TIER_COLORS
        }
    }
    fn groups(&self) -> &'static [&'static str] {
        if self.hybrid() {
            return if self.scope == ExchangeScope::All {
                &["币安", "OKX", "Bybit", "其他"]
            } else {
                &[]
            };
        }
        if self.scope != ExchangeScope::Binance {
            return match self.scope {
                ExchangeScope::All => {
                    if self.model == LiquidationModel::CoinAnk {
                        &["Binance", "OKX", "Bybit", "其他"]
                    } else {
                        &["Binance", "OKX", "Bybit"]
                    }
                }
                ExchangeScope::Okx => &["OKX"],
                _ => &["Bybit"],
            };
        }
        if self.local() {
            &["5/10×", "25/50×", "100×"]
        } else {
            if self.model == LiquidationModel::CoinGlass {
                &["5×", "10×", "25×", "50×", "100×"]
            } else {
                &GROUPS
            }
        }
    }

    pub fn sync(&mut self, data: &Option<Arc<Map>>, error: &Option<String>) {
        if self.error.as_ref() != error.as_ref() {
            self.error.clone_from(error);
        }
        let Some(m) = data else {
            if self.hybrid() {
                self.hover = None;
                self.data = None;
                self.extent = None;
            }
            return;
        };
        if self.data.as_ref().is_some_and(|old| Arc::ptr_eq(old, m)) {
            return;
        }
        let half = if self.hybrid() {
            crate::connector::liquidation::CONSENSUS_STEP / 2.
        } else {
            BIN / 2.
        };
        self.extent = Some((
            m.points.first().unwrap().price - half,
            m.points.last().unwrap().price + half,
        ));
        self.totals = [0.; 3];
        self.cumulative_peaks = [0.; 3];
        for p in &m.points {
            let i = usize::from(p.price >= m.mark);
            if let Some(sources) = p.inputs {
                for (idx, peak) in sources.into_iter().enumerate() {
                    if let Some(peak) = peak {
                        self.totals[idx] = self.totals[idx].max(peak.strength());
                        self.cumulative_peaks[idx] =
                            self.cumulative_peaks[idx].max(peak.cumulative);
                    }
                }
            } else {
                self.totals[i] = self.totals[i].max(p.cumulative);
            }
        }
        self.revision = self.revision.wrapping_add(1);
        self.data = Some(m.clone());
        self.cache.clear();
    }
    pub fn view(&self) -> Element<'_, Message> {
        let now = exchange::UnixMs::now().as_u64();
        let px = self.latest.map_or_else(
            || "等待成交".into(),
            |(time, v)| {
                format!(
                    "{v:.1} USDT{}",
                    if now.saturating_sub(time) > 15000 {
                        " · 滞后"
                    } else {
                        ""
                    }
                )
            },
        );
        use LiquidationModel::{BinanceOi, CoinAnk, CoinGlass};
        let mut sources = row![].spacing(6).align_y(iced::Alignment::Center);
        for (model, name) in [
            (CoinAnk, "CoinAnk"),
            (CoinGlass, "CoinGlass"),
            (BinanceOi, "OI"),
        ] {
            if model != self.model
                && (!self.hybrid() || (model == BinanceOi && self.scope != ExchangeScope::Binance))
            {
                continue;
            }
            let status = &self.statuses[model as usize];
            let caption = status.label(name);
            let color = if status.stale || status.error.is_some() {
                CURRENT
            } else {
                SHORT
            };
            let source = text(caption).size(11).color(color);
            #[cfg(target_os = "macos")]
            if model != BinanceOi {
                let button = iced::widget::button(source)
                    .padding([3, 6])
                    .style(move |theme: &Theme, state| {
                        let mut style = iced::widget::button::secondary(theme, state);
                        let opacity = if matches!(state, iced::widget::button::Status::Hovered) {
                            0.22
                        } else {
                            0.08
                        };
                        style.background = Some(color.scale_alpha(opacity).into());
                        style.border = iced::Border {
                            color: color.scale_alpha(0.36),
                            width: 1.,
                            radius: 4.into(),
                        };
                        style
                    })
                    .on_press(Message::OpenSource(model));
                let hint = if status.from_viewer {
                    "使用本机独立版同范围快照，点击登录主应用"
                } else {
                    "点击打开登录页"
                };
                sources = sources.push(
                    iced::widget::tooltip(
                        button,
                        text(hint).size(11),
                        iced::widget::tooltip::Position::Bottom,
                    )
                    .style(iced::widget::container::rounded_box),
                );
                continue;
            }
            sources = sources.push(source);
        }
        let recent = self.last_click.is_some_and(|t| t.elapsed().as_secs() < 4);
        let refresh =
            iced::widget::button(text(if recent { "已请求" } else { "手动刷新" }).size(11))
                .padding([2, 6])
                .on_press_maybe((!recent).then_some(Message::RefreshMap));
        let total = |i| {
            if self.data.is_some() {
                money(self.totals[i])
            } else {
                "—".into()
            }
        };
        column![
            row![
                text("模型").size(12),
                iced::widget::pick_list(
                    [
                        LiquidationModel::CoinAnk,
                        LiquidationModel::CoinGlass,
                        LiquidationModel::Consensus,
                        LiquidationModel::BinanceOi
                    ],
                    Some(self.model),
                    Message::SelectModel
                )
                .padding([3, 4])
                .text_size(11),
                iced::widget::pick_list(
                    if self.local() {
                        &ExchangeScope::OPTIONS[..1]
                    } else {
                        &ExchangeScope::OPTIONS[..]
                    },
                    Some(self.scope),
                    Message::SelectScope
                )
                .padding([3, 4])
                .text_size(11)
            ]
            .spacing(5)
            .align_y(iced::Alignment::Center)
            .wrap(),
            row![
                text(format!("币安现价  {px}")).size(13).color(CURRENT),
                iced::widget::Space::new().width(Length::Fill),
                refresh
            ]
            .align_y(iced::Alignment::Center),
            row![text("刷新时间").size(10), sources.wrap()]
                .align_y(iced::Alignment::Center)
                .spacing(6)
                .wrap(),
            self.historical_only()
                .then(|| text("仅历史快照 · 已暂停图内实时价线和成交点")
                    .size(11)
                    .color(CURRENT)),
            self.error
                .as_deref()
                .filter(|_| !self.hybrid() || self.data.is_none())
                .map(|e| text(e).color(CURRENT).size(10)),
            self.data.as_ref().map(|m| text(match m.references {
                Some(refs) => {
                    let fmt = |i: usize| refs[i].map_or_else(|| "—".into(), |p| format!("{p:.0}"));
                    let mut label = format!("参考价  CoinAnk {} · CoinGlass {}", fmt(0), fmt(1));
                    if self.scope == ExchangeScope::Binance {
                        label.push_str(&format!(" · OI {}", fmt(2)));
                    }
                    label
                }
                None => format!(
                    "{} {:.1} USDT",
                    if self.local() {
                        "标记价"
                    } else {
                        "网页参考价"
                    },
                    m.mark
                ),
            })
            .size(11)),
            rule::horizontal(1),
            (!self.hybrid() && self.scope.has_curve()).then(|| row![
                text(format!("空单  {}", total(1))).color(SHORT),
                text(format!("多单  {}", total(0))).color(LONG)
            ]
            .spacing(10)
            .wrap()),
            row![
                text(if self.hybrid() {
                    "每档 50 USDT · 各列独立缩放"
                } else if self.scope != ExchangeScope::Binance {
                    "柱长＝所选交易所清算强度"
                } else if self.local() {
                    "柱长＝预估名义金额 USDT · 深色＝高杠杆"
                } else {
                    "柱长＝清算强度 · 深色＝高杠杆"
                })
                .size(10),
                row(self
                    .groups()
                    .into_iter()
                    .zip(self.colors().iter().copied())
                    .map(|(lev, color)| text(*lev).size(11).color(color).into()))
                .spacing(9)
            ]
            .spacing(12)
            .wrap(),
            rule::horizontal(1),
            self.print_panel(now),
            rule::horizontal(1),
            self.plot_view()
        ]
        .spacing(4)
        .padding(6)
        .height(Length::Fill)
        .into()
    }
}

#[derive(Clone, Default)]
struct Bucket {
    inputs: Option<[Option<SourcePeak>; 3]>,
    price: Option<f64>,
    nominal: [f64; 5],
    cum: f64,
}
impl Bucket {
    fn amount(&self) -> f64 {
        self.nominal.iter().sum()
    }
}
struct Row {
    low: f64,
    high: f64,
    short: bool,
    b: Bucket,
}
struct Table {
    rows: Vec<Row>,
    peak: f64,
}
impl Table {
    // Prefer local maxima over evenly sampled rows so the number, grid line
    // and price always describe the same band, including in narrow panes.
    fn comparison_labels(&self, stride: usize, maxima: [f64; 3]) -> Vec<bool> {
        let mut selected = vec![false; self.rows.len()];
        let mut last = None;
        for (chunk, rows) in self.rows.chunks(stride).enumerate() {
            let mut strongest = 0.;
            let mut index = chunk * stride;
            for (offset, row) in rows.iter().enumerate() {
                if let Some(inputs) = row.b.inputs {
                    for (peak, scale) in inputs.into_iter().zip(maxima) {
                        if let Some(peak) = peak
                            && scale > 0.
                        {
                            let strength = peak.strength() / scale;
                            if strength > strongest {
                                strongest = strength;
                                index = chunk * stride + offset;
                            }
                        }
                    }
                }
            }
            if last.is_none_or(|prev| index - prev >= stride.div_ceil(2)) {
                selected[index] = true;
                last = Some(index);
            }
        }
        selected
    }
    fn build(map: &Map, lo: f64, hi: f64, step: f64) -> Self {
        // Comparison data already has one midpoint per fixed price band.
        // Missing bands, including the band containing the reference, occupy the same height.
        if map.references.is_some() {
            let first = (lo / step).floor() as i64;
            let last = ((hi / step).ceil() as i64 - 1).max(first);
            let mut rows: Vec<_> = (first..=last)
                .rev()
                .map(|i| {
                    let low = i as f64 * step;
                    Row {
                        low,
                        high: low + step,
                        short: low + step / 2. >= map.mark,
                        b: Bucket::default(),
                    }
                })
                .collect();
            for level in &map.points {
                let i = (level.price / step).floor() as i64;
                if (first..=last).contains(&i) {
                    rows[(last - i) as usize].b = Bucket {
                        price: Some(level.price),
                        inputs: level.inputs,
                        ..Default::default()
                    };
                }
            }
            return Self { rows, peak: 0. };
        }
        let mut buckets: BTreeMap<(bool, i64), Bucket> = BTreeMap::new();
        // Grid edges stay fixed across price updates. Align them with the
        // source price bins, and split just the central row at the mark.
        let index = |price: f64| ((price + BIN / 2.) / step).floor() as i64;
        let mid = index(map.mark);
        let long_edge = ((map.mark + BIN / 2.) / step).ceil() as i64 - 1;
        for &Level {
            price,
            tiers,
            cumulative,
            inputs,
        } in &map.points
        {
            let short = price >= map.mark;
            let raw = index(price);
            let idx = if short {
                raw.max(mid)
            } else {
                raw.min(long_edge)
            };
            let dst = buckets.entry((short, idx)).or_default();
            if dst.price.is_none() || tiers.iter().sum::<f64>() > dst.amount() {
                *dst = Bucket {
                    price: Some(price),
                    nominal: tiers,
                    cum: cumulative,
                    inputs,
                };
            }
        }
        let first = index(lo);
        let last = index(hi);
        let mut rows = vec![];
        let mut peak = 0f64;
        for short in [false, true] {
            for offset in 0..=last - first {
                let idx = if short { first + offset } else { last - offset };
                let edge = idx as f64 * step - BIN / 2.;
                let low = if short { edge.max(map.mark) } else { edge };
                let high = if short {
                    edge + step
                } else {
                    (edge + step).min(map.mark)
                };
                if high <= low {
                    continue;
                }
                let b = buckets.get(&(short, idx)).cloned().unwrap_or_default();
                rows.push(Row {
                    low,
                    high,
                    short,
                    b,
                });
            }
        }
        for b in buckets.values() {
            peak = peak.max(b.amount());
        }
        rows.sort_by(|a, b| b.low.total_cmp(&a.low));
        Self { rows, peak }
    }
}
fn label(f: &mut Frame, x: f32, y: f32, s: impl Into<String>, size: f32, c: Color) {
    f.fill_text(Text {
        content: s.into(),
        position: Point::new(x, y),
        size: size.into(),
        color: c,
        align_y: iced::Alignment::Center.into(),
        ..Default::default()
    });
}
fn line(f: &mut Frame, x1: f32, x2: f32, y: f32, c: Color) {
    f.stroke(
        &Path::line(Point::new(x1, y), Point::new(x2, y)),
        Stroke::default().with_color(c),
    );
}
const HEADER: f32 = 22.;
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hover {
    dot: Option<Dot>,
    low: f64,
    high: f64,
    source: Option<usize>,
    price: Option<f64>,
    short: bool,
    tiers: [f64; 5],
    cumulative: f64,
    relative: f64,
}
#[derive(Debug, Clone, Copy, PartialEq)]
struct Dot {
    trade: Print,
    pos: Point,
    count: u16,
}

impl Table {
    fn height_ratio(&self, price: f64) -> Option<f32> {
        let i = self.rows.partition_point(|r| r.low > price);
        let r = self.rows.get(i)?;
        if price >= r.high || r.high <= r.low {
            return None;
        }
        Some(((i as f64 + (r.high - price) / (r.high - r.low)) / self.rows.len() as f64) as f32)
    }
}
fn print_color(p: Print) -> Color {
    if p.sell { LONG } else { SHORT }
}
fn print_line(p: Print) -> String {
    format!(
        "{} {}  {}  @ {:.1}",
        p.venue,
        p.direction(),
        money(p.usdt),
        p.price
    )
}
fn stamp(time: u64) -> String {
    chrono::DateTime::from_timestamp_millis(time as i64)
        .map(|t| {
            (t + chrono::Duration::hours(8))
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}
impl Chart {
    fn print_panel(&self, now: u64) -> Element<'_, Message> {
        use iced::widget::{container, tooltip};
        let enabled = self.print_size != PrintSize::Off;
        let mut panel = column![].spacing(3);
        let mut health = row![].spacing(6);
        let mut tip = String::from(
            "BTC 永续公开成交，单位 USDT。\n绿点主动买，红点主动卖。金环表示可能增仓。\n近 5 分钟，最多保留 128 条，点击笔数查看。\n拥挤处显示同向最大一笔。\nOI 是同所持仓变化，不能确认单笔开平。",
        );
        if enabled {
            for v in prints::VENUES
                .into_iter()
                .filter(|&v| prints::includes(self.scope, v))
            {
                let fresh = now.saturating_sub(self.tape.last[v as usize]) <= 15000;
                let oi = now.saturating_sub(self.tape.oi[v as usize]) <= 15000;
                let rate_limited = v == ExchangeScope::Binance
                    && exchange::adapter::binance_cooldown::remaining_secs() > 0;
                let blocked = self.tape.blocked[v as usize];
                let state = if rate_limited {
                    "限流"
                } else if blocked {
                    "OI停"
                } else if !fresh {
                    "等成交"
                } else if !oi {
                    "等OI"
                } else {
                    "正常"
                };
                let color = if rate_limited || blocked {
                    CURRENT
                } else if !fresh {
                    Color::from_rgb8(155, 163, 175)
                } else if !oi {
                    CURRENT
                } else {
                    SHORT
                };
                health = health.push(text(format!("{} {state}", v)).size(10).color(color));
                tip += &format!("\n{v}  {state}");
                if rate_limited {
                    tip += &format!(
                        " · 约 {} 秒后恢复请求",
                        exchange::adapter::binance_cooldown::remaining_secs()
                    );
                }
            }
        }
        let title = tooltip(
            text("大额成交").size(12),
            text(tip).size(11),
            tooltip::Position::Bottom,
        )
        .style(container::rounded_box);
        let n = self.tape.visible(self.scope, self.print_size, now).count();
        let caption = if self.history {
            format!("收起 {n}")
        } else {
            format!("5分 {n}笔 ▾")
        };
        panel = panel.push(
            row![
                title,
                iced::widget::pick_list(
                    PrintSize::OPTIONS,
                    Some(self.print_size),
                    Message::PrintSize
                )
                .padding([2, 5])
                .text_size(11),
                enabled.then(|| iced::widget::button(text(caption).size(11))
                    .style(iced::widget::button::secondary)
                    .padding([2, 4])
                    .on_press(Message::PrintHistory))
            ]
            .align_y(iced::Alignment::Center)
            .spacing(6)
            .wrap(),
        );
        if enabled {
            panel = panel.push(health.wrap());
            if self.history && n > 0 {
                let list = column(
                    self.tape
                        .visible(self.scope, self.print_size, now)
                        .map(|p| {
                            column![
                                text(print_line(p)).size(11).color(print_color(p)),
                                text(format!("{}  {}", stamp(p.time), p.brief(now)))
                                    .size(10)
                                    .color(if p.status(now) == "可能增仓" {
                                        CURRENT
                                    } else {
                                        Color::from_rgb8(166, 182, 199)
                                    })
                            ]
                            .spacing(1)
                            .into()
                        }),
                )
                .spacing(6);
                panel = panel.push(iced::widget::scrollable(list).height((n.min(3) * 35) as f32));
            } else if let Some(p) = self.tape.visible(self.scope, self.print_size, now).next() {
                let cnt = now.saturating_sub(p.time) / 1000;
                let age = if cnt < 60 {
                    format!("{cnt}s")
                } else {
                    format!("{}分", cnt / 60)
                };
                panel = panel.push(
                    row![
                        text(print_line(p)).color(print_color(p)).size(12),
                        iced::widget::Space::new().width(Length::Fill),
                        text(age).size(10)
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                );
                panel = panel.push(text(p.detail(now)).size(11).color(
                    if p.status(now) == "可能增仓" {
                        CURRENT
                    } else {
                        Color::from_rgb8(161, 176, 195)
                    },
                ));
            } else {
                panel = panel.push(text("等待达到门槛的成交 · USDT").size(11));
            }
        }
        panel.into()
    }
    fn dots(&self, table: &Table, b: Rectangle, now: u64) -> Vec<Dot> {
        if self.historical_only()
            || self.print_size == PrintSize::Off
            || b.height <= HEADER + 12.
            || b.width < 120.
        {
            return vec![];
        }
        let mut dots: Vec<Dot> = vec![];
        let left = if b.width < 215. { 47. } else { 64. };
        for p in self.tape.visible(self.scope, self.print_size, now) {
            let Some(ratio) = table.height_ratio(p.price) else {
                continue;
            };
            let pos = Point::new(
                left + if p.sell { 5. } else { 18. },
                (HEADER + ratio * (b.height - HEADER)).clamp(HEADER + 6., b.height - 6.),
            );
            if let Some(d) = dots
                .iter_mut()
                .find(|v| v.trade.sell == p.sell && (v.pos.y - pos.y).abs() < 11.)
            {
                d.count += 1;
                if p.usdt > d.trade.usdt {
                    d.trade = p;
                    d.pos = pos;
                }
            } else {
                dots.push(Dot {
                    pos,
                    trade: p,
                    count: 1,
                });
            }
        }
        dots
    }
    fn draw_dots(
        &self,
        frame: &mut Frame,
        table: &Table,
        b: Rectangle,
        theme: &Theme,
        cursor: mouse::Cursor,
    ) {
        let now = exchange::UnixMs::now().as_u64();
        for d in self.dots(table, b, now) {
            let p = d.trade;
            let color = print_color(p);
            let focus = cursor
                .position_in(b)
                .is_some_and(|pt| pt.distance(d.pos) < 7.);
            let radius = (3. + (p.usdt / self.print_size.minimum() as f64).log2() as f32 * 0.65)
                .clamp(3., 4.6);
            let halo = Path::circle(d.pos, radius + 1.5);
            frame.fill(&halo, theme.palette().background);
            frame.fill(&Path::circle(d.pos, radius), color);
            if focus || p.status(now) == "可能增仓" {
                frame.stroke(
                    &halo,
                    Stroke::default().with_width(1.3).with_color(if focus {
                        theme.palette().text
                    } else {
                        CURRENT
                    }),
                );
            }
        }
    }
}

impl Chart {
    fn hovered(&self, state: &View, bounds: Rectangle, pos: Option<Point>) -> Option<Hover> {
        let pos = pos?;
        let map = self.data.as_ref()?;
        let (lo, hi) = state.range.unwrap_or(self.extent?);
        let memo = state.table.borrow();
        let (key, table) = memo.as_ref()?;
        if key.0 != self.revision
            || key.1 != lo.to_bits()
            || key.2 != hi.to_bits()
            || pos.y < HEADER
            || bounds.height <= HEADER
        {
            return None;
        }
        let i = ((pos.y - HEADER) / (bounds.height - HEADER) * table.rows.len() as f32).floor()
            as usize;
        let r = table.rows.get(i)?;
        let dot = self
            .dots(table, bounds, exchange::UnixMs::now().as_u64())
            .into_iter()
            .filter(|d| pos.distance(d.pos) < 7.)
            .min_by(|a, b| pos.distance(a.pos).total_cmp(&pos.distance(b.pos)));
        let mut item = Hover {
            dot,
            low: r.low,
            high: r.high,
            source: None,
            price: r.b.price,
            short: r.short,
            tiers: r.b.nominal,
            cumulative: r.b.cum,
            relative: if table.peak > 0. {
                r.b.amount() * 100. / table.peak
            } else {
                0.
            },
        };
        if item.dot.is_some() {
            return Some(item);
        }
        if self.hybrid() {
            let left = if bounds.width < 215. { 47. } else { 64. };
            if pos.x < left {
                return None;
            }
            let cols = if self.scope == ExchangeScope::Binance {
                3
            } else {
                2
            };
            let source =
                (((pos.x - left) / (bounds.width - left) * cols as f32) as usize).min(cols - 1);
            item.source = Some(source);
            let peak = r.b.inputs.and_then(|v| v[source]);
            item.price = peak.map(|p| p.price);
            if let Some(p) = peak {
                item.short = p.price >= map.references?[source].unwrap_or(map.mark);
                item.tiers = p.tiers;
                item.cumulative = p.cumulative;
            }
        }
        Some(item)
    }

    fn plot_view(&self) -> Element<'_, Message> {
        use iced::widget::{Space, container, tooltip};
        let canvas = Canvas::new(self).width(Length::Fill).height(Length::Fill);
        let tip: Element<'_, Message> = if let Some(d) = self.hover.and_then(|h| h.dot) {
            let p = d.trade;
            let now = exchange::UnixMs::now().as_u64();
            container(
                column![
                    text(print_line(p)).size(12).color(print_color(p)),
                    text(format!(
                        "{} 北京时间  ·  {:.3} BTC",
                        stamp(p.time),
                        p.usdt / p.price
                    ))
                    .size(11),
                    text(p.detail(now)).size(11),
                    match p.change {
                        prints::Change::Sampled { before, span, .. } => Some(
                            text(format!(
                                "采样 {} 至 {}",
                                stamp(before),
                                stamp(before + span)
                            ))
                            .size(10)
                        ),
                        _ => None,
                    },
                    (d.count > 1)
                        .then(|| text(format!("附近同向 {} 笔，显示最大一笔", d.count)).size(10)),
                    text("同期持仓变化，无法确认单笔开平").size(10),
                ]
                .spacing(2),
            )
            .padding([5, 7])
            .style(container::rounded_box)
            .into()
        } else if let Some(h) = self.hover {
            let source = h.source.map(|i| ["CoinAnk", "CoinGlass", "本地 OI"][i]);
            let title = if let Some(name) = source {
                format!("{name}  {:.0}–{:.0}", h.low, h.high)
            } else {
                format!("价格带  {:.1}–{:.1}", h.low, h.high)
            };
            let mut lines = column![text(title).size(11)].spacing(1);
            let model = match h.source {
                Some(0) => LiquidationModel::CoinAnk,
                Some(1) => LiquidationModel::CoinGlass,
                Some(2) => LiquidationModel::BinanceOi,
                _ => self.model,
            };
            let status = &self.statuses[model as usize];
            if status.stale {
                lines = lines.push(
                    text(format!("历史快照 {}", status.stamp))
                        .size(10)
                        .color(CURRENT),
                );
            }
            if let Some(price) = h.price {
                let side = if h.short { "空单" } else { "多单" };
                let col = if h.short { SHORT } else { LONG };
                lines = lines.push(
                    text(format!("{side}峰值  {price:.1} USDT"))
                        .size(10)
                        .color(col),
                );
                let unit = if self.local() || h.source == Some(2) {
                    "预估 USDT"
                } else {
                    "清算强度"
                };
                let total = money(h.tiers.iter().sum());
                let value = if self.scope.has_curve() {
                    format!("{unit} {total}  ·  累计 {}", money(h.cumulative))
                } else {
                    format!("{unit} {total}")
                };
                lines = lines.push(text(value).size(10));
                if source.is_none() {
                    lines = lines.push(text(format!("相对峰值 {:.1}%", h.relative)).size(10));
                }
                if source.is_none() || self.scope == ExchangeScope::All {
                    let entries: Vec<_> = self
                        .groups()
                        .iter()
                        .zip(h.tiers)
                        .filter(|(_, v)| *v > 0.)
                        .map(|(g, v)| format!("{g} {}", money(v)))
                        .collect();
                    for pair in entries.chunks(2) {
                        lines = lines.push(text(pair.join("   ")).size(10));
                    }
                }
            } else {
                lines = lines.push(text("本档暂无数据").size(10));
            }
            container(lines)
                .padding([4, 6])
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.extended_palette().background.weak.color.into()),
                    border: iced::Border {
                        width: 1.,
                        color: theme.palette().text.scale_alpha(0.3),
                        radius: 4.into(),
                    },
                    ..Default::default()
                })
                .into()
        } else {
            Space::new().width(0).height(0).into()
        };
        tooltip(canvas, tip, tooltip::Position::FollowCursor)
            .padding(0)
            .snap_within_viewport(true)
            .into()
    }
}
#[derive(Default)]
pub(super) struct View {
    hovering: std::cell::Cell<bool>,
    range: Option<(f64, f64)>,
    table: RefCell<Option<((u64, u64, u64, u64), Table)>>,
}
impl canvas::Program<Message> for Chart {
    type State = View;
    fn update(
        &self,
        s: &mut View,
        event: &iced::Event,
        b: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if matches!(
            event,
            iced::Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
                | iced::Event::Window(iced::window::Event::RedrawRequested(_))
        ) {
            let hover = self.hovered(s, b, cursor.position_in(b));
            if hover != self.hover {
                return Some(canvas::Action::publish(Message::MapHover(hover)));
            }
        }
        if matches!(
            event,
            iced::Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
        ) {
            let inside = cursor.position_in(b).is_some();
            if inside || s.hovering.replace(inside) {
                s.hovering.set(inside);
                return Some(canvas::Action::request_redraw());
            }
        }
        let pos = cursor.position_in(b)?;
        let (min, max) = self.extent?;
        let bottom = b.height;
        if pos.y < HEADER || pos.y >= bottom {
            return None;
        }
        match event {
            iced::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let dy = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y / 40.,
                };
                if dy == 0. {
                    return None;
                }
                let (lo, hi) = s.range.unwrap_or((min, max));
                let ratio =
                    (1. - (pos.y - HEADER) / (bottom - HEADER).max(1.)).clamp(0., 1.) as f64;
                let focus = s
                    .table
                    .borrow()
                    .as_ref()
                    .and_then(|(_, table)| {
                        let idx = ((1. - ratio) * table.rows.len() as f64).floor() as usize;
                        table.rows.get(idx).map(|r| (r.low + r.high) / 2.)
                    })
                    .unwrap_or(lo + (hi - lo) * ratio);
                let full = max - min;
                let span = ((hi - lo) * (-0.25 * f64::from(dy.clamp(-8., 8.))).exp())
                    .clamp((8. * BIN).min(full), full);
                let low = (focus - span * ratio).clamp(min, (max - span).max(min));
                s.range = (span < full).then_some((low, low + span));
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => s.range = None,
            _ => return None,
        }
        self.cache.clear();
        Some(canvas::Action::request_redraw().and_capture())
    }
    fn draw(
        &self,
        s: &View,
        renderer: &Renderer,
        theme: &Theme,
        b: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let (Some(m), Some(extent)) = (&self.data, self.extent) else {
            return vec![];
        };
        let bottom = b.height;
        let height = bottom - HEADER;
        if height < 40. || b.width < 120. {
            return vec![];
        }
        let (lo, hi) = s.range.unwrap_or(extent);
        let step = tick((hi - lo) / f64::from((height / 3.6).floor().max(2.)));
        let step = if self.hybrid() {
            crate::connector::liquidation::CONSENSUS_STEP
        } else {
            step
        };
        let key = (self.revision, lo.to_bits(), hi.to_bits(), step.to_bits());
        let mut memo = s.table.borrow_mut();
        if memo.as_ref().is_none_or(|(k, _)| *k != key) {
            *memo = Some((key, Table::build(m, lo, hi, step)));
            self.cache.clear();
        }
        let table = &memo.as_ref().unwrap().1;
        let n = table.rows.len();
        if n == 0 {
            return vec![];
        }
        let row_h = height / n as f32;
        let text = theme.palette().text;
        let compact = b.width < 215.;
        let left = if compact { 47. } else { 64. };
        let right = (b.width - 56.).max(left + 1.);
        let bar_w = right - left - 4.;
        let bg = self.cache.draw(renderer, b.size(), |f| {
            {
                label(f, 1., 10., "价格 USDT", 10., text.scale_alpha(0.8));
                if self.hybrid() {
                    let count = if self.scope == ExchangeScope::Binance {
                        3
                    } else {
                        2
                    };
                    let width = (b.width - left) / count as f32;
                    for i in 1..count {
                        let x = left + i as f32 * width - 4.;
                        f.stroke(
                            &Path::line(Point::new(x, 0.), Point::new(x, b.height)),
                            Stroke::default().with_color(text.scale_alpha(0.15)),
                        );
                    }
                    for (i, name) in ["CoinAnk", "CoinGlass"].iter().enumerate() {
                        let stale = self.statuses[self.source_models()[i] as usize].stale;
                        let name = if stale && width > 80. {
                            format!("{name} · 旧")
                        } else {
                            name.to_string()
                        };
                        label(
                            f,
                            left + width * i as f32,
                            10.,
                            name,
                            11.,
                            if stale { CURRENT } else { text },
                        );
                    }
                    if count == 3 {
                        label(
                            f,
                            left + 2. * width,
                            10.,
                            if width >= 70. {
                                "本地 OI · USDT"
                            } else {
                                "OI"
                            },
                            11.,
                            text,
                        );
                    }
                } else {
                    label(f, left, 10., "本档峰值 →", 10., text.scale_alpha(0.8));
                    label(
                        f,
                        right,
                        10.,
                        if self.local() { "USDT" } else { "强度" },
                        10.,
                        text,
                    );
                }
            }
            let scale = self.totals[0].max(self.totals[1]);
            if !self.hybrid() && scale > 0. {
                let split = table.rows.partition_point(|r| r.short);
                for (start, end, color) in [(0, split, SHORT), (split, n, LONG)] {
                    if start == end {
                        continue;
                    }
                    let area = Path::new(|path| {
                        let y = |i: usize| 22. + row_h * (i as f32 + 0.5);
                        path.move_to(Point::new(left, y(start)));
                        for i in start..end {
                            path.line_to(Point::new(
                                left + bar_w * (table.rows[i].b.cum / scale) as f32,
                                y(i),
                            ));
                        }
                        path.line_to(Point::new(left, y(end - 1)));
                        path.close();
                    });
                    f.fill(&area, color.scale_alpha(0.16));
                }
            }
            let stride = (28. / row_h).ceil().max(1.) as usize;
            let labels = self
                .hybrid()
                .then(|| table.comparison_labels(stride, self.totals));
            let mut last_label = -30.;
            let mut previous_curve: [Option<(bool, Point)>; 3] = [None; 3];
            for (i, r) in table.rows.iter().enumerate() {
                let top = 22. + row_h * i as f32;
                let mid = top + row_h / 2.;
                let side = if r.short { SHORT } else { LONG };
                if let Some(labels) = &labels {
                    let count = if self.scope == ExchangeScope::Binance {
                        3
                    } else {
                        2
                    };
                    let width = (b.width - left) / count as f32;
                    let show_values = width >= 96.;
                    let plot_width = width - if show_values { 56. } else { 5. };
                    if labels[i] {
                        line(f, left, b.width, mid, text.scale_alpha(0.09));
                        label(
                            f,
                            1.,
                            mid,
                            format!("{:.0}", r.b.price.unwrap_or((r.low + r.high) / 2.)),
                            10.,
                            side,
                        );
                    }
                    if let Some(peaks) = r.b.inputs {
                        for (idx, peak) in peaks.iter().take(count).enumerate() {
                            let opacity = if self.statuses[self.source_models()[idx] as usize].stale
                            {
                                0.45
                            } else {
                                1.
                            };
                            let mark = m.references.unwrap()[idx].unwrap_or(m.mark);
                            let short = peak.is_some_and(|p| p.price >= mark);
                            let side = (if short { SHORT } else { LONG }).scale_alpha(opacity);
                            let origin = left + idx as f32 * width;
                            if show_values
                                && labels[i]
                                && let Some(peak) = peak
                            {
                                label(
                                    f,
                                    origin + plot_width + 2.,
                                    mid,
                                    money(peak.strength()),
                                    10.,
                                    side,
                                );
                            }
                            if let Some(peak) = peak
                                && self.cumulative_peaks[idx] > 0.
                            {
                                let x = origin
                                    + plot_width
                                        * (peak.cumulative / self.cumulative_peaks[idx]) as f32;
                                let point = Point::new(x, mid);
                                if let Some((prev_short, prev)) = previous_curve[idx]
                                    && prev_short == short
                                {
                                    f.stroke(
                                        &Path::line(prev, point),
                                        Stroke::default().with_width(0.8).with_color(side),
                                    );
                                }
                                previous_curve[idx] = Some((short, point));
                            }
                            if let Some(peak) = peak
                                && self.totals[idx] > 0.
                            {
                                let mut x = left + idx as f32 * width;
                                let colors: &[Color] = if self.scope != ExchangeScope::Binance {
                                    self.colors()
                                } else if idx != 1 {
                                    &TIER_COLORS
                                } else {
                                    &COINGLASS_COLORS
                                };
                                let thickness = (row_h * 0.58).min(1.5);
                                for (tier, color) in peak.tiers.iter().zip(colors) {
                                    let len = plot_width * (*tier / self.totals[idx]) as f32;
                                    if len > 0. {
                                        f.fill_rectangle(
                                            Point::new(x, mid - thickness * 0.5),
                                            Size::new(len, thickness),
                                            color.scale_alpha(opacity),
                                        );
                                        x += len;
                                    }
                                }
                            }
                        }
                    }
                    continue;
                }
                if i == 0 || i % stride == 0 {
                    let end = (i + stride).min(n);
                    let peak = (i..end)
                        .max_by(|&a, &b| {
                            table.rows[a]
                                .b
                                .amount()
                                .total_cmp(&table.rows[b].b.amount())
                        })
                        .unwrap();
                    let r = &table.rows[peak];
                    let mid = 22. + (peak as f32 + 0.5) * row_h;
                    if mid - last_label >= 13. {
                        last_label = mid;
                        line(f, left, right, mid, text.scale_alpha(0.09));
                        label(
                            f,
                            1.,
                            mid,
                            format!("{:.1}", r.b.price.unwrap_or((r.low + r.high) * 0.5)),
                            10.,
                            text,
                        );
                        label(
                            f,
                            right,
                            mid,
                            money(r.b.amount()),
                            10.,
                            if r.short { SHORT } else { LONG },
                        );
                    }
                }
                if table.peak > 0. {
                    let mut x = left;
                    let thickness = (row_h * 0.62).min(2.5);
                    for (amount, color) in r.b.nominal.iter().zip(self.colors().iter().copied()) {
                        let width = bar_w * (amount / table.peak) as f32;
                        if width > 0. {
                            f.fill_rectangle(
                                Point::new(x, mid - thickness / 2.),
                                Size::new(width, thickness),
                                color,
                            );
                            x += width;
                        }
                    }
                }
                if let Some(prev) = i.checked_sub(1).and_then(|i| table.rows.get(i))
                    && prev.short == r.short
                {
                    let scale = self.totals[0].max(self.totals[1]);
                    if !self.hybrid() && scale > 0. {
                        let x = |v: f64| left + (v / scale) as f32 * bar_w;
                        f.stroke(
                            &Path::line(
                                Point::new(x(prev.b.cum), mid - row_h),
                                Point::new(x(r.b.cum), mid),
                            ),
                            Stroke::default().with_width(1.8).with_color(side),
                        );
                    }
                }
            }
        });
        let mut fg = Frame::new(renderer, b.size());
        let live = self
            .latest
            .filter(|(time, _)| exchange::UnixMs::now().as_u64().saturating_sub(*time) <= 15_000);
        let price = live.map_or(m.mark, |(_, price)| price);
        if !self.historical_only()
            && let Some(i) = table
                .rows
                .iter()
                .position(|r| price >= r.low && price < r.high)
        {
            let r = &table.rows[i];
            let yy = 22. + row_h * (i as f32 + ((r.high - price) / (r.high - r.low)) as f32);
            let line_color = if live.is_some() {
                CURRENT
            } else {
                text.scale_alpha(0.45)
            };
            line(&mut fg, 0., b.width, yy, line_color);
        }
        if let Some(pos) = cursor.position_in(b)
            && pos.y >= HEADER
            && pos.y < bottom
        {
            let idx = ((pos.y - 22.) / row_h) as usize;
            if let Some(r) = table.rows.get(idx) {
                let col = if r.short { SHORT } else { LONG };
                let selected = 22. + idx as f32 * row_h;
                fg.stroke_rectangle(
                    Point::new(0.5, selected),
                    Size::new(b.width - 1., row_h),
                    Stroke::default().with_color(col),
                );
            }
        }
        self.draw_dots(&mut fg, table, b, theme, cursor);
        vec![bg, fg.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn peak_labels_use_each_sources_scale() {
        let mut table = Table {
            rows: Vec::new(),
            peak: 0.,
        };
        for (i, v) in [1., 3., 9., 2.].into_iter().enumerate() {
            let input = SourcePeak {
                price: i as f64,
                tiers: [v, 0., 0., 0., 0.],
                cumulative: v,
            };
            table.rows.push(Row {
                low: i as f64,
                high: i as f64 + 1.,
                short: false,
                b: Bucket {
                    inputs: Some([None, Some(input), None]),
                    ..Bucket::default()
                },
            });
        }
        assert_eq!(
            table.comparison_labels(4, [0., 9., 0.]),
            [false, false, true, false]
        );
    }
    #[test]
    fn comparison_price_axis_keeps_the_reference_band_at_full_scale() {
        let map = Map {
            from_viewer: false,
            mark: 44575.,
            updated: 0,
            references: Some([Some(44590.), Some(44560.), Some(44576.)]),
            points: vec![],
        };
        let table = Table::build(&map, 44401., 44749., 50.);
        assert_eq!(table.rows.len(), 7);
        assert!(table.rows.iter().all(|r| r.high - r.low == 50.));
        assert!(table.rows.windows(2).all(|r| r[0].low == r[1].high));
        let price = 44643.5;
        let idx = table
            .rows
            .iter()
            .position(|r| price >= r.low && price < r.high)
            .unwrap();
        let row = &table.rows[idx];
        assert_eq!((row.low, row.high), (44600., 44650.));
        let y = idx as f64 + (row.high - price) / 50.;
        assert!((y - (44750. - price) / 50.).abs() < 1e-9);
    }
    #[test]
    fn grouped_row_retains_the_websites_peak_and_independent_curve() {
        let m = Map {
            from_viewer: false,
            updated: 1,
            mark: 100.,
            references: None,
            points: vec![
                Level {
                    price: 94.,
                    tiers: [1., 2., 3., 0., 0.],
                    cumulative: 80.,
                    inputs: None,
                },
                Level {
                    price: 96.,
                    tiers: [1., 2., 3., 4., 5.],
                    cumulative: 70.,
                    inputs: None,
                },
                Level {
                    price: 102.,
                    tiers: [2., 0., 0., 0., 0.],
                    cumulative: 12.,
                    inputs: None,
                },
            ],
        };
        let t = Table::build(&m, 90., 110., 10.);
        let peak = t.rows.iter().find(|r| r.b.price == Some(96.)).unwrap();
        assert_eq!(peak.b.nominal, [1., 2., 3., 4., 5.]);
        assert_eq!(peak.b.cum, 70.);
        assert_eq!(t.peak, 15.);
    }
}

#[test]
fn block_print_positions_use_the_visible_bands_and_split_reference() {
    let table = Table {
        rows: vec![
            Row {
                low: 104.,
                high: 110.,
                short: true,
                b: Bucket::default(),
            },
            Row {
                low: 100.,
                high: 104.,
                short: false,
                b: Bucket::default(),
            },
            Row {
                low: 90.,
                high: 100.,
                short: false,
                b: Bucket::default(),
            },
        ],
        peak: 0.,
    };
    assert_eq!(table.height_ratio(107.), Some(1. / 6.));
    assert_eq!(table.height_ratio(104.), Some(1. / 3.));
    assert_eq!(table.height_ratio(102.), Some(0.5));
    assert_eq!(table.height_ratio(95.), Some(5. / 6.));
    assert_eq!(table.height_ratio(110.), None);
    assert_eq!(table.height_ratio(89.), None);
}

#[test]
fn stale_sources_cannot_receive_live_overlays_and_one_fresh_source_recovers() {
    use crate::connector::liquidation::Feed;
    let old = Arc::new(Map {
        from_viewer: false,
        mark: 46000.,
        points: vec![Level {
            price: 45100.,
            tiers: [1.; 5],
            cumulative: 4.,
            inputs: None,
        }],
        updated: 1000,
        references: None,
    });
    let mut feeds = [Feed::default(), Feed::default(), Feed::default()];
    feeds[LiquidationModel::CoinAnk as usize].map = Some(old.clone());
    let mut c = Chart::new(LiquidationModel::Consensus, ExchangeScope::All, None);
    c.sync(&Some(old), &None);
    c.update_sources(&feeds);
    assert!(c.historical_only());
    let source = LiquidationModel::CoinGlass as usize;
    feeds[source].map = Some(Arc::new(Map {
        from_viewer: false,
        mark: 45000.,
        points: vec![],
        updated: exchange::UnixMs::now().as_u64(),
        references: None,
    }));
    c.update_sources(&feeds);
    assert!(!c.historical_only());
    feeds[source].error = Some("需登录".into());
    c.update_sources(&feeds);
    assert!(c.historical_only());
}
