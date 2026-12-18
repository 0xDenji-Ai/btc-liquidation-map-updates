//! Optional same-Mac handoff of public BTC observations. The viewer never
//! publishes data back. Neither app reads the other's login or preferences.
use super::*;
const TTL: u64 = 8_000;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    stamp: u64,
    latest: [u64; 3],
    minimum: [u64; 3],
    samples: [VecDeque<Sample>; 3],
    prints: VecDeque<Print>,
}
impl Snapshot {
    fn fresh(&self, now: u64) -> bool {
        self.stamp <= now + 2000
            && now.saturating_sub(self.stamp) <= TTL
            && self.prints.len() <= CAPACITY
            && self.prints.iter().all(|p| {
                p.venue != Scope::All
                    && p.price > 0.
                    && p.usdt >= 100_000.
                    && p.time <= self.stamp + 2000
            })
            && self.samples.iter().all(|series| {
                series.len() <= 16
                    && series
                        .iter()
                        .all(|s| s.btc > 0. && s.time <= self.stamp + 2000)
                    && series
                        .iter()
                        .zip(series.iter().skip(1))
                        .all(|(a, b)| a.time < b.time)
            })
    }
}
#[derive(Default)]
pub(super) struct Link {
    #[cfg(target_os = "macos")]
    server: Arc<std::sync::OnceLock<Option<local::Publisher>>>,
    due: Option<Instant>,
    pending: Option<(uuid::Uuid, iced::task::Handle)>,
    following: [u64; 3],
}
impl Monitor {
    #[cfg(not(target_os = "macos"))]
    pub(super) fn share(&mut self, _: Instant, _: u64) -> Option<Task<Reply>> {
        None
    }

    #[cfg(target_os = "macos")]
    pub(super) fn share(&mut self, now: Instant, ms: u64) -> Option<Task<Reply>> {
        if self.needs == [0; 3] {
            self.link = Link::default();
            return None;
        }
        if self.link.pending.is_some() || self.link.due.is_some_and(|x| x > now) {
            return None;
        }
        let root = data::data_path(None);
        let publish = false;
        if !publish && !root.ends_with("BTC Liquidation Map") {
            return None;
        }
        self.link.due = Some(now + Duration::from_secs(if publish { 1 } else { 2 }));
        let server = self.link.server.clone();
        let snapshot = publish.then(|| Snapshot {
            stamp: ms,
            latest: self.latest,
            minimum: self.needs,
            samples: std::array::from_fn(|i| self.series[i].points.clone()),
            prints: self.tape.recent.clone(),
        });
        let id = uuid::Uuid::new_v4();
        let (task, handle) = Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    if let Some(data) = snapshot {
                        if let Some(publisher) = server.get_or_init(local::Publisher::bind) {
                            publisher.send(&data);
                        }
                        None
                    } else {
                        local::receive()
                    }
                })
                .await
                .ok()
                .flatten()
            },
            move |item| Reply::Peer(id, item.map(Box::new)),
        )
        .abortable();
        self.link.pending = Some((id, handle.abort_on_drop()));
        Some(task)
    }
    pub(super) fn shared_sample(&self, i: usize, now: u64) -> bool {
        self.tape.oi[i] != 0
            && now.saturating_sub(self.tape.oi[i]) <= MAX_GAP
            && now.saturating_sub(self.link.following[i]) <= TTL
    }
    pub(super) fn accept_shared(&mut self, id: uuid::Uuid, snapshot: Option<Box<Snapshot>>) {
        if self.link.pending.as_ref().is_none_or(|v| v.0 != id) {
            return;
        }
        self.link.pending = None;
        let Some(s) = snapshot else { return };
        self.merge(&s, UnixMs::now().as_u64());
    }
    fn merge(&mut self, s: &Snapshot, now: u64) {
        if !s.fresh(now) {
            return;
        }
        for v in VENUES {
            let i = v as usize;
            if self.needs[i] == 0 || s.minimum[i] == 0 {
                continue;
            }
            let history = &mut self.series[i];
            let shared = s.samples[i]
                .back()
                .is_some_and(|p| now.saturating_sub(p.time) <= MAX_GAP);
            if shared {
                self.link.following[i] = s.stamp;
                history.pending = None;
                history.points.clone_from(&s.samples[i]);
                history.failures = 0;
                let tape = Arc::make_mut(&mut self.tape);
                tape.oi[i] = history.points.back().unwrap().time;
                tape.blocked[i] = false;
                for p in tape
                    .recent
                    .iter_mut()
                    .filter(|p| p.venue == v && p.change == Change::Waiting)
                {
                    p.change = history.change(p.time);
                }
            }
            if now.saturating_sub(s.latest[i]) > MAX_GAP {
                continue;
            }
            self.latest[i] = self.latest[i].max(s.latest[i]);
            let tape = Arc::make_mut(&mut self.tape);
            tape.last[i] = self.latest[i];
            for p in s.prints.iter().filter(|p| {
                p.venue == v
                    && p.usdt >= self.needs[i] as f64
                    && now.saturating_sub(p.time) < MAX_AGE
            }) {
                if let Some(old) = tape.recent.iter_mut().find(|old| old.same_execution(p)) {
                    if matches!(p.change, Change::Sampled { .. }) {
                        old.change = p.change;
                    }
                } else {
                    let at = tape.recent.partition_point(|old| old.time > p.time);
                    tape.recent.insert(at, *p);
                    tape.recent.truncate(CAPACITY);
                }
            }
        }
    }
}
// No market files and no removable-volume access from the standalone viewer.
// Only a local stream in the current user's private macOS temporary directory.
// The publisher never reads commands or any bytes from clients.
#[cfg(target_os = "macos")]
mod local {
    use super::*;
    use std::{
        fs,
        io::{Read, Write},
        os::unix::{
            fs::{FileTypeExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
        path::PathBuf,
    };

    fn address() -> Option<PathBuf> {
        let dir = std::env::temp_dir();
        if fs::metadata(&dir).ok()?.permissions().mode() & 0o077 != 0 {
            return None;
        }
        #[cfg(test)]
        return Some(dir.join(format!("btc-test-{}.sock", std::process::id())));
        #[cfg(not(test))]
        Some(dir.join("flowsurface-btc-prints-v1.sock"))
    }

    pub(super) struct Publisher {
        listener: UnixListener,
        path: PathBuf,
    }
    impl Publisher {
        pub(super) fn bind() -> Option<Self> {
            let path = address()?;
            let listener = match UnixListener::bind(&path) {
                Ok(listener) => listener,
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    if !fs::symlink_metadata(&path).ok()?.file_type().is_socket()
                        || UnixStream::connect(&path).err()?.kind()
                            != std::io::ErrorKind::ConnectionRefused
                    {
                        return None;
                    }
                    fs::remove_file(&path).ok()?;
                    UnixListener::bind(&path).ok()?
                }
                Err(_) => return None,
            };
            let server = Self { listener, path };
            server.listener.set_nonblocking(true).ok()?;
            Some(server)
        }
        pub(super) fn send(&self, data: &Snapshot) {
            for _ in 0..2 {
                let Ok((mut client, _)) = self.listener.accept() else {
                    break;
                };
                // macOS can inherit nonblocking mode from the listener.
                if client.set_nonblocking(false).is_ok()
                    && client
                        .set_write_timeout(Some(Duration::from_millis(300)))
                        .is_ok()
                    && let Ok(bytes) = serde_json::to_vec(data)
                {
                    if let Err(e) = client.write_all(&bytes) {
                        log::debug!("本机大单同步写入中断 {e}");
                    }
                }
            }
        }
    }
    impl Drop for Publisher {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }
    #[test]
    fn private_handoff_exceeds_single_packet_and_closes_on_disable() {
        let now = UnixMs::now().as_u64();
        let snapshot = Snapshot {
            stamp: now,
            latest: [now; 3],
            minimum: [100000; 3],
            samples: Default::default(),
            prints: (0..CAPACITY)
                .map(|n| Print {
                    venue: Scope::Bybit,
                    time: now - n as u64,
                    price: 50000.,
                    usdt: 200000.,
                    sell: n % 2 == 0,
                    change: Change::Sampled {
                        before: now - 5000,
                        span: 5000,
                        delta: 1.,
                    },
                })
                .collect(),
        };
        let service = Publisher::bind().unwrap();
        let reader = std::thread::spawn(receive);
        for _ in 0..100 {
            service.send(&snapshot);
            if reader.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let result = reader.join().unwrap().unwrap();
        assert!(result.fresh(now));
        assert_eq!(snapshot.prints, result.prints);
        drop(service);
        assert!(!address().unwrap().exists());
        assert!(receive().is_none());
    }
    pub(super) fn receive() -> Option<Snapshot> {
        let client = UnixStream::connect(address()?).ok()?;
        client.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        let mut bytes = Vec::new();
        client.take(128 * 1024).read_to_end(&mut bytes).ok()?;
        serde_json::from_slice(&bytes)
            .map_err(|e| {
                log::debug!("本机大单同步载荷无效 {e}");
            })
            .ok()
    }
}

#[test]
fn two_apps_reconcile_same_trade_without_mixing_venues_or_old_samples() {
    let now = 1_800_000_000_000;
    let trade = Print {
        venue: Scope::Bybit,
        time: now - 1000,
        price: 60000.,
        usdt: 800000.,
        sell: true,
        change: Change::Sampled {
            before: now - 5000,
            span: 5000,
            delta: 3.,
        },
    };
    let mut snap = Snapshot {
        stamp: now,
        latest: [now; 3],
        minimum: [500000; 3],
        samples: Default::default(),
        prints: VecDeque::from([trade]),
    };
    snap.samples[2].extend([
        Sample {
            time: now - 5000,
            btc: 10.,
        },
        Sample {
            time: now,
            btc: 13.,
        },
    ]);
    let mut f = Monitor {
        needs: [0, 0, 500000],
        ..Default::default()
    };
    f.merge(&snap, now + TTL + 1);
    assert!(f.tape.recent.is_empty());
    Arc::make_mut(&mut f.tape).recent.push_back(Print {
        change: Change::Waiting,
        ..trade
    });
    f.merge(&snap, now);
    f.merge(&snap, now + 2);
    assert_eq!(f.tape.recent.len(), 1);
    assert_eq!(f.tape.recent[0], trade);
    assert!(f.shared_sample(2, now + 2000));
    assert!(!f.shared_sample(2, now + TTL + 1));
    assert!(!f.shared_sample(0, now));
    assert_eq!(f.tape.oi, [0, 0, now]);
    snap.samples[2].push_front(Sample {
        time: now + 100,
        btc: 2.,
    });
    assert!(!snap.fresh(now));
}
