//! App-owned WebKit pages. Only chart JSON crosses the native callback.
use data::panel::ladder::{ExchangeScope, LiquidationModel};
use iced::futures::channel::oneshot;
use std::ffi::{CStr, CString, c_char, c_void};

unsafe extern "C" {
    fn fs_chart_show(site: i32);
    fn fs_chart_read_with_refresh(
        site: i32,
        force: i32,
        source: *const c_char,
        context: *mut c_void,
        callback: extern "C" fn(*mut c_void, *const c_char),
    );
}
pub fn show(model: LiquidationModel) {
    unsafe { fs_chart_show(i32::from(model == LiquidationModel::CoinGlass)) };
}
extern "C" fn receive(context: *mut c_void, result: *const c_char) {
    // The native bridge completes each request once, even if the caller has cancelled.
    let sender = unsafe { Box::from_raw(context.cast::<oneshot::Sender<Vec<u8>>>()) };
    let bytes = unsafe { CStr::from_ptr(result) }.to_bytes().to_vec();
    let _ = sender.send(bytes);
}
pub async fn read(
    scope: ExchangeScope,
    model: LiquidationModel,
    previous: u64,
    force: bool,
) -> Result<Vec<u8>, String> {
    let site = i32::from(model == LiquidationModel::CoinGlass);
    let reader = if site == 1 {
        include_str!("embedded/coinglass.js")
    } else {
        include_str!("embedded/coinank.js")
    };
    let script = CString::new(format!(
        "JSON.stringify(({reader})({{scope:'{}',previous:{previous}}}))",
        scope.key()
    ))
    .map_err(|_| "内置读取器无效")?;
    let (tx, rx) = oneshot::channel::<Vec<u8>>();
    unsafe {
        fs_chart_read_with_refresh(
            site,
            i32::from(force),
            script.as_ptr(),
            Box::into_raw(Box::new(tx)).cast(),
            receive,
        )
    };
    rx.await.map_err(|_| "内置读取器已关闭".to_owned())
}
