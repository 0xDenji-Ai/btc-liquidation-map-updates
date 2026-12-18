//! Coordinate the futures REST cooldown between public market-data clients.
//! WebSocket executions are independent and remain available during a pause.
use reqwest::{Response, StatusCode};
use std::sync::atomic::{AtomicU64, Ordering};
static UNTIL: AtomicU64 = AtomicU64::new(0);

// Each bundle supplies its validated settings folder. Keep only the server's
// retry deadline. Restarting the app must not reset an active backoff.
static STATE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
pub fn restore(path: std::path::PathBuf) {
    let file = STATE.get_or_init(|| path);
    let now = crate::UnixMs::now().as_u64();
    if let Ok(s) = std::fs::read_to_string(file)
        && let Ok(deadline) = s.trim().parse::<u64>()
        && deadline > now
        && deadline - now <= 7 * 86_400_000
    {
        UNTIL.fetch_max(deadline, Ordering::Relaxed);
    }
}

fn save_deadline() -> std::io::Result<()> {
    let Some(path) = STATE.get() else {
        return Ok(());
    };
    let tmp = path.with_extension(format!("{}.part", std::process::id()));
    std::fs::write(&tmp, UNTIL.load(Ordering::Relaxed).to_string())?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(tmp);
        return Err(e);
    }
    Ok(())
}

pub fn remaining_secs() -> u64 {
    UNTIL
        .load(Ordering::Relaxed)
        .saturating_sub(crate::UnixMs::now().as_u64())
        .div_ceil(1000)
}
fn resume_time(now: u64, status: StatusCode, retry: Option<u64>, body: &str) -> u64 {
    let until = body
        .split_once("banned until ")
        .and_then(|(_, s)| {
            s.split(|c: char| !c.is_ascii_digit())
                .next()?
                .parse::<u64>()
                .ok()
        })
        .filter(|v| *v > now);
    let seconds = retry.filter(|s| *s > 0).unwrap_or(
        if status == StatusCode::IM_A_TEAPOT && until.is_none() {
            900
        } else {
            60
        },
    );
    now.saturating_add(seconds.saturating_mul(1000))
        .max(until.unwrap_or(0))
}
pub async fn observe(response: Response) -> Result<Response, StatusCode> {
    let code = response.status();
    if !matches!(
        code,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::IM_A_TEAPOT
    ) {
        return Ok(response);
    }
    let now = crate::UnixMs::now().as_u64();
    let retry = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok()?.parse().ok());
    UNTIL.fetch_max(now.saturating_add(1000), Ordering::Relaxed);
    let body = response.text().await.unwrap_or_default();
    UNTIL.fetch_max(resume_time(now, code, retry, &body), Ordering::Relaxed);
    static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = WRITE.lock().await;
    if !matches!(tokio::task::spawn_blocking(save_deadline).await, Ok(Ok(()))) {
        log::warn!("无法保存币安 REST 冷却时间");
    }
    log::warn!("币安合约 REST 返回 {code}，暂停 {} 秒", remaining_secs());
    Err(code)
}
#[test]
fn respects_both_backoff_and_explicit_ban() {
    assert_eq!(
        resume_time(
            1000,
            StatusCode::IM_A_TEAPOT,
            Some(5),
            "IP banned until 62000."
        ),
        62000
    );
    assert_eq!(
        resume_time(1000, StatusCode::TOO_MANY_REQUESTS, Some(75), ""),
        76000
    );
    assert_eq!(resume_time(1000, StatusCode::IM_A_TEAPOT, None, ""), 901000);
}
