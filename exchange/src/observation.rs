//! Optional, bounded tap for public USD-M stream frames before UI batching.
use crate::{Ticker, UnixMs, adapter::Exchange};
use std::sync::{
    Arc, OnceLock, RwLock,
    atomic::{AtomicU64, Ordering},
    mpsc::{Receiver, SyncSender, sync_channel},
};

pub struct Packet {
    pub symbol: &'static str,
    pub stream: &'static str,
    pub received: u64,
    pub raw: Vec<u8>,
    pub top: Option<Box<DepthTop>>,
}
pub type DepthTop = [Vec<[String; 2]>; 2];
struct Sink {
    tx: SyncSender<Packet>,
    lost: Arc<AtomicU64>,
}
static SINK: OnceLock<RwLock<Option<Sink>>> = OnceLock::new();
pub fn subscribe(lost: Arc<AtomicU64>) -> Result<Receiver<Packet>, String> {
    let mut slot = SINK
        .get_or_init(Default::default)
        .write()
        .map_err(|_| "录制队列异常")?;
    if slot.is_some() {
        return Err("录制已启动".into());
    }
    let (tx, rx) = sync_channel(256);
    *slot = Some(Sink { tx, lost });
    Ok(rx)
}
pub fn stop() {
    if let Some(lock) = SINK.get()
        && let Ok(mut slot) = lock.write()
    {
        *slot = None;
    }
}
pub(crate) fn publish(
    ticker: Ticker,
    stream: &'static str,
    raw: &[u8],
    book: Option<&crate::depth::Depth>,
) {
    let Some(lock) = SINK.get() else { return };
    let Ok(slot) = lock.read() else { return };
    let Some(sink) = slot.as_ref() else { return };
    let symbol = if ticker == Ticker::new("BTCUSDT", Exchange::BinanceLinear) {
        "BTCUSDT"
    } else if ticker == Ticker::new("ETHUSDT", Exchange::BinanceLinear) {
        "ETHUSDT"
    } else {
        return;
    };
    // At most 256 × (64 KiB + 40 formatted levels). No unbounded backlog.
    if raw.len() > 65536 {
        sink.lost.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let received = UnixMs::now().as_u64();
    let top = book.map(|b| {
        let format = |(p, q): (&crate::Price, &crate::Qty)| {
            [format!("{:.8}", p.to_f64()), format!("{:.8}", q.to_f64())]
        };
        Box::new([
            b.bids.iter().rev().take(20).map(format).collect(),
            b.asks.iter().take(20).map(format).collect(),
        ])
    });
    if sink
        .tx
        .try_send(Packet {
            symbol,
            stream,
            received,
            raw: raw.to_vec(),
            top,
        })
        .is_err()
    {
        sink.lost.fetch_add(1, Ordering::Relaxed);
    }
}
