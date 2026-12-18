//! One-day BTCUSDT isolated-margin scenarios from positive 5m changes in open interest.
use std::collections::BTreeMap;

pub const LEVERAGE: [f64; 5] = [5., 10., 25., 50., 100.];
pub const BIN: f64 = 25.;
pub const STEP: u64 = 300_000;
const MMR: f64 = 0.004;

#[derive(Clone, Copy, Debug)]
pub struct Mark {
    pub time: u64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}
#[derive(Default, Debug)]
pub struct Band {
    pub price: f64,
    pub short: bool,
    pub tiers: [f64; 5],
    pub nominal: [f64; 5],
    pub cumulative: f64,
}
#[derive(Debug)]
pub struct Map {
    pub bands: Vec<Band>,
    pub peak: f64,
    pub updated: u64,
    pub mark: f64,
}
struct Lot {
    price: f64,
    weight: f64,
    tier: usize,
    short: bool,
}

pub fn estimate(oi: &[(u64, f64)], marks: &[Mark], now: u64) -> Result<Map, String> {
    estimate_live(oi, marks, now, None)
}

/// The latest OI observation replaces the unfinished tail of the five-minute
/// series. It must never be added twice across successive refreshes.
pub fn estimate_live(
    oi: &[(u64, f64)],
    marks: &[Mark],
    now: u64,
    live: Option<(u64, f64)>,
) -> Result<Map, String> {
    let last = oi.last().ok_or("缺少持仓量")?.0;
    if last > now || now - last > 2 * STEP {
        return Err("持仓量数据滞后".into());
    }
    let start = last.saturating_sub(288 * STEP);
    let data = &oi[oi.partition_point(|&(t, _)| t < start)..];
    if data.len() != 289
        || data.iter().any(|(_, q)| !q.is_finite() || *q <= 0.)
        || data
            .windows(2)
            .any(|p| p[0].0.checked_add(STEP) != Some(p[1].0))
    {
        return Err("24 小时持仓量不完整".into());
    }
    let marks = &marks[marks.partition_point(|m| m.time < start)..];
    if marks.first().is_none_or(|m| m.time != start)
        || marks.last().is_none_or(|m| m.time != now / STEP * STEP)
        || marks
            .windows(2)
            .any(|a| a[0].time.checked_add(STEP) != Some(a[1].time))
        || marks
            .iter()
            .any(|m| !(m.low > 0. && m.low <= m.close && m.close <= m.high && m.high.is_finite()))
    {
        return Err("标记价格数据不完整".into());
    }
    let mut lots: Vec<Lot> = Vec::new();
    for (i, m) in marks.iter().enumerate() {
        lots.retain(|l| {
            if l.short {
                m.high < l.price
            } else {
                m.low > l.price
            }
        });
        if i + 1 >= data.len() {
            continue;
        }
        let before = data[i].1;
        let after = data[i + 1].1;
        adjust(&mut lots, before, after, m.close);
    }
    if let Some((time, qty)) = live {
        if time < last
            || time > now + 2000
            || now.saturating_sub(time) > 30000
            || !qty.is_finite()
            || qty <= 0.
        {
            return Err("实时持仓量过期或无效".into());
        }
        if time > last {
            adjust(
                &mut lots,
                data.last().unwrap().1,
                qty,
                marks.last().unwrap().close,
            );
        }
    }
    let mut buckets: BTreeMap<(bool, i64), ([f64; 5], [f64; 5])> = BTreeMap::new();
    for l in lots {
        let (qty, nominal) = buckets
            .entry((l.short, (l.price / BIN).round() as i64))
            .or_default();
        qty[l.tier] += l.weight;
        nominal[l.tier] += l.weight * l.price;
    }
    let total: f64 = buckets.values().flat_map(|(q, _)| q).sum();
    let mut bands = Vec::new();
    let mut peak = 0f64;
    for short in [false, true] {
        let mut side: Vec<_> = buckets.iter().filter(|((s, _), _)| *s == short).collect();
        if !short {
            side.reverse()
        }
        let mut sum = 0.;
        for ((_, bin), (tiers, nominal)) in side {
            let amount = tiers.iter().sum::<f64>();
            sum += amount;
            peak = peak.max(amount);
            bands.push(Band {
                price: *bin as f64 * BIN,
                short,
                tiers: *tiers,
                nominal: *nominal,
                cumulative: sum / total,
            });
        }
    }
    Ok(Map {
        bands,
        peak,
        updated: now,
        mark: marks.last().expect("validated mark history").close,
    })
}

fn adjust(lots: &mut Vec<Lot>, before: f64, after: f64, entry: f64) {
    if after < before {
        for lot in lots.iter_mut() {
            lot.weight *= after / before;
        }
    } else if after > before {
        for (tier, lev) in LEVERAGE.iter().enumerate() {
            for short in [false, true] {
                let sign = if short { 1. } else { -1. };
                lots.push(Lot {
                    price: entry * (1. + sign / lev) / (1. + sign * MMR),
                    weight: (after - before) / LEVERAGE.len() as f64,
                    tier,
                    short,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn touch_removes_only_crossed_scenarios() {
        let oi: Vec<_> = (0..=288)
            .map(|i| (i * STEP, if i == 0 { 100. } else { 140. }))
            .collect();
        let mut marks: Vec<_> = oi
            .iter()
            .map(|&(time, _)| Mark {
                time,
                high: 60000.,
                low: 60000.,
                close: 60000.,
            })
            .collect();
        let initial = estimate(&oi, &marks, 288 * STEP).unwrap();
        assert_eq!(initial.bands.len(), 10);
        marks[288].high = 61000.;
        let next = estimate(&oi, &marks, 288 * STEP).unwrap();
        assert!(next.bands.len() < 10);
        assert_eq!(next.bands.iter().filter(|l| !l.short).count(), 5);
        assert!(next.bands.iter().all(|l| l.cumulative <= 1.));
        assert!(estimate(&oi[1..], &marks, 288 * STEP).is_err());
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    #[test]
    fn realtime_oi_moves_distribution_between_history_samples() {
        let oi: Vec<_> = (0..=288).map(|i| (i * STEP, 100.)).collect();
        let marks: Vec<_> = oi
            .iter()
            .map(|&(time, _)| Mark {
                time,
                high: 50000.,
                low: 50000.,
                close: 50000.,
            })
            .collect();
        let now = 288 * STEP + 1000;
        let first = estimate_live(&oi, &marks, now, Some((now, 104.))).unwrap();
        let second = estimate_live(&oi, &marks, now + 1000, Some((now + 1000, 108.))).unwrap();
        assert_eq!(first.bands.len(), 10);
        assert_eq!(second.peak, first.peak * 2.);
        assert!(estimate_live(&oi, &marks, now + 60000, Some((now, 108.))).is_err());
    }
}
