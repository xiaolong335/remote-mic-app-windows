//! 把「开关语音」从按键映射 / 组合动作送到 BLE 工作线程。
//!
//! 返回值只表示请求有没有进队列。GATT 写入是否成功、遥控器有没有回 `0x04`，
//! 只写在 `host_voice` 诊断日志里。

/// 请求一次开麦/关麦切换。`source` 是稳定词（`button` / `macro` / `ui_test`）。
pub fn request_toggle(source: &'static str) -> bool {
    #[cfg(windows)]
    {
        crate::ble::dispatch_host_voice_toggle(source)
    }
    #[cfg(not(windows))]
    {
        let _ = source;
        false
    }
}
