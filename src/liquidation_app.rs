//! Standalone BTC liquidation viewer. Shares the dashboard renderer and data feeds.
#[cfg(target_os = "macos")]
mod updates {
    use std::ffi::{CStr, c_char};
    unsafe extern "C" {
        fn fs_map_version() -> *const c_char;
        fn fs_map_update_action(action: i32);
    }
    pub fn version() -> Option<String> {
        // SAFETY: the bridge returns a process-lifetime bundle string or null.
        let ptr = unsafe { fs_map_version() };
        if ptr.is_null() {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned(),
        )
    }
    pub fn action(value: i32) {
        // The bridge dispatches all UI and updater work to the main queue.
        unsafe { fs_map_update_action(value) }
    }
}

mod connector {
    #[allow(dead_code)]
    pub mod client;
    pub mod liquidation;
}
#[path = "screen/dashboard/pane/content/ladder/map.rs"]
mod map;

use connector::{
    client::DataSources,
    liquidation::{Consensus, Feed, Output, prints},
};
use data::panel::ladder::{ExchangeScope, LiquidationModel, PrintSize};
use exchange::{Ticker, TickerInfo, UnixMs, adapter::Exchange};
use iced::{Element, Length, Subscription, Task};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
enum Message {
    #[cfg(target_os = "macos")]
    UpdateCheck,
    #[cfg(target_os = "macos")]
    UpdateSettings,
    RefreshMap,
    PrintHistory,
    MapHover(Option<map::Hover>),
    Tick(Instant),
    Trades(TickerInfo, Box<[exchange::Trade]>),
    PrintOi(prints::Reply),
    PrintSize(PrintSize),
    SelectModel(LiquidationModel),
    SelectScope(ExchangeScope),
    #[cfg(target_os = "macos")]
    OpenSource(LiquidationModel),
    Snapshot(ExchangeScope, LiquidationModel, uuid::Uuid, Output),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Selection {
    #[serde(default)]
    print_size: PrintSize,
    model: LiquidationModel,
    scope: ExchangeScope,
}
impl Default for Selection {
    fn default() -> Self {
        Self {
            model: LiquidationModel::Consensus,
            print_size: PrintSize::default(),
            scope: ExchangeScope::All,
        }
    }
}

struct Viewer {
    #[cfg(target_os = "macos")]
    version: Option<String>,
    prints: prints::Monitor,
    selection: Selection,
    chart: map::Chart,
    sources: DataSources,
    ticker: TickerInfo,
    feeds: [[Feed; 3]; 4],
    comparison: [Consensus; 4],
    save_error: Option<String>,
}
impl Viewer {
    fn new() -> Self {
        let selection = fs::read(data::data_path(Some("selection.json")))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Selection>(&bytes).ok())
            .unwrap_or_default();
        let scope = if selection.model == LiquidationModel::BinanceOi {
            ExchangeScope::Binance
        } else {
            selection.scope
        };
        let selection = Selection { scope, ..selection };
        let mut chart = map::Chart::new(selection.model, scope, None);
        chart.print_size = selection.print_size;
        Self {
            #[cfg(target_os = "macos")]
            version: {
                let version = updates::version();
                if version.is_some() {
                    updates::action(0);
                }
                version
            },
            prints: Default::default(),
            selection,
            chart,
            sources: DataSources::new(&connector::client::network_settings()),
            ticker: TickerInfo::new(
                Ticker::new("BTCUSDT", Exchange::BinanceLinear),
                0.1,
                0.001,
                None,
            ),
            feeds: Default::default(),
            comparison: Default::default(),
            save_error: None,
        }
    }
    fn select(&mut self, model: LiquidationModel, scope: ExchangeScope, print_size: PrintSize) {
        let next = Selection {
            print_size,
            model,
            scope: if model == LiquidationModel::BinanceOi {
                ExchangeScope::Binance
            } else {
                scope
            },
        };
        if self.selection == next {
            return;
        }
        if next.scope != self.selection.scope || next.model != self.selection.model {
            self.chart = map::Chart::new(next.model, next.scope, self.chart.latest);
        }
        self.chart.print_size = print_size;
        self.chart.hover = None;
        self.selection = next;
        let dest = data::data_path(Some("selection.json"));
        let tmp = dest.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        self.save_error = serde_json::to_vec(&next)
            .map_err(std::io::Error::from)
            .and_then(|bytes| fs::write(&tmp, bytes))
            .and_then(|_| fs::rename(&tmp, &dest))
            .err()
            .map(|e| {
                let _ = fs::remove_file(tmp);
                format!("设置保存失败：{e}")
            });
    }
    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            #[cfg(target_os = "macos")]
            Message::UpdateCheck => {
                updates::action(1);
                return Task::none();
            }
            #[cfg(target_os = "macos")]
            Message::UpdateSettings => {
                updates::action(2);
                return Task::none();
            }
            Message::PrintHistory => {
                self.chart.history = !self.chart.history;
                return Task::none();
            }
            Message::RefreshMap => self.chart.request_refresh(),
            Message::MapHover(hover) => {
                self.chart.hover = hover;
                return Task::none();
            }
            Message::Trades(info, trades) => {
                if info.ticker == self.ticker.ticker
                    && let Some(t) = trades.iter().max_by_key(|t| t.time)
                    && self
                        .chart
                        .latest
                        .is_none_or(|(last, _)| t.time.as_u64() >= last)
                {
                    self.chart.latest = Some((t.time.as_u64(), t.price.to_f64()));
                }
                self.prints.trades(info, &trades);
                self.chart.tape = self.prints.tape.clone();
                return Task::none();
            }
            Message::PrintOi(r) => self.prints.accept(r),
            Message::PrintSize(n) => self.select(self.selection.model, self.selection.scope, n),
            Message::SelectModel(m) => {
                self.select(m, self.selection.scope, self.selection.print_size)
            }
            Message::SelectScope(s) => {
                self.select(self.selection.model, s, self.selection.print_size)
            }
            #[cfg(target_os = "macos")]
            Message::OpenSource(m) => {
                connector::liquidation::embedded::show(m);
                return Task::none();
            }
            Message::Snapshot(s, m, id, r) => self.feeds[s as usize][m as usize].accept(m, id, r),
            Message::Tick(now) => return self.refresh(now),
        }
        self.refresh(Instant::now())
    }
    fn refresh(&mut self, now: Instant) -> Task<Message> {
        use LiquidationModel::{BinanceOi, CoinAnk, CoinGlass, Consensus as Mixed};
        let Selection {
            model,
            scope,
            print_size,
        } = self.selection;
        let feeds = &self.feeds[scope as usize];
        let requested = self.chart.update_sources(feeds);
        if model == Mixed {
            let (map, error) = self.comparison[scope as usize].snapshot(
                &feeds[CoinAnk as usize],
                &feeds[CoinGlass as usize],
                &feeds[BinanceOi as usize],
                UnixMs::now().as_u64(),
            );
            self.chart.sync(map, error);
        } else {
            let feed = &feeds[model as usize];
            self.chart.sync(&feed.map, &feed.error);
        }
        let mut needs = [0; 3];
        prints::request(&mut needs, scope, print_size);
        let mut tasks = vec![
            self.prints
                .poll(needs, now, &self.sources)
                .map(Message::PrintOi),
        ];
        self.chart.tape = self.prints.tape.clone();
        for s in ExchangeScope::OPTIONS {
            for m in [CoinAnk, BinanceOi, CoinGlass] {
                let needed = s == scope
                    && (m == model
                        || model == Mixed && (m != BinanceOi || s == ExchangeScope::Binance));
                if needed && requested {
                    self.feeds[s as usize][m as usize].request_refresh();
                }
                if let Some(task) = self.feeds[s as usize][m as usize].poll(
                    now,
                    needed.then_some(self.ticker),
                    s,
                    m,
                    &self.sources,
                    move |id, r| Message::Snapshot(s, m, id, r),
                ) {
                    tasks.push(task);
                }
            }
        }
        Task::batch(tasks)
    }
    fn subscription(&self) -> Subscription<Message> {
        let mut streams = vec![iced::time::every(Duration::from_secs(1)).map(Message::Tick)];
        for v in prints::VENUES {
            if v == ExchangeScope::Binance || self.prints.wants(v) {
                let info = (v == ExchangeScope::Binance).then_some(self.ticker);
                streams.push(
                    prints::subscription(&self.sources.exchange, v, info).filter_map(|event| {
                        match event {
                            exchange::Event::TradesReceived(s, _, trades) => {
                                Some(Message::Trades(s.ticker_info(), trades))
                            }
                            _ => None,
                        }
                    }),
                );
            }
        }
        Subscription::batch(streams)
    }
    fn view(&self) -> Element<'_, Message> {
        let body = iced::widget::column![
            self.save_error.as_deref().map(iced::widget::text),
            iced::widget::keyed_column([(
                (self.selection.model as u8, self.selection.scope as u8),
                self.chart.view()
            )])
            .height(Length::Fill)
        ];
        #[cfg(target_os = "macos")]
        let body = {
            use iced::widget::{Space, button, container, row, text};
            body.push(self.version.as_ref().map(|version| {
                container(
                    row![
                        text(format!("BTC 清算地图  v{version}"))
                            .size(11)
                            .color(iced::Color::from_rgb8(165, 173, 181)),
                        Space::new().width(Length::Fill),
                        button(text("检查更新").size(12))
                            .style(button::text)
                            .padding([2, 6])
                            .on_press(Message::UpdateCheck),
                        button(text("更新设置").size(12))
                            .style(button::text)
                            .padding([2, 6])
                            .on_press(Message::UpdateSettings)
                    ]
                    .align_y(iced::Alignment::Center)
                    .spacing(4),
                )
                .padding([3, 7])
            }))
        };
        body.height(Length::Fill).into()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::home_dir()
        .ok_or("找不到用户目录")?
        .join("Library/Application Support/BTC Liquidation Map");
    fs::create_dir_all(&dir)?;
    exchange::adapter::binance_cooldown::restore(dir.join("binance-rest-resume-ms"));
    data::set_bundle_data_root(dir).map_err(|_| "无法设置应用数据目录")?;
    iced::application(Viewer::new, Viewer::update, Viewer::view)
        .title("BTC 清算地图")
        .theme(|_: &Viewer| iced::Theme::Dark)
        .window(iced::window::Settings {
            size: iced::Size::new(540., 850.),
            min_size: Some(iced::Size::new(380., 420.)),
            ..Default::default()
        })
        .settings(iced::Settings {
            default_font: iced::Font::with_name("PingFang SC"),
            antialiasing: true,
            ..Default::default()
        })
        .subscription(Viewer::subscription)
        .run()?;
    Ok(())
}
