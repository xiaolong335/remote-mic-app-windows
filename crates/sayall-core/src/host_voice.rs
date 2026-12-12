//! 主机发起的 ATVV 开麦 / 关麦。
//!
//! 现有语音路径是遥控器先发 `0x08`（请求开麦），主机再回 `MIC_OPEN`（`0x0C`）。
//! 这里的决定只回答另一件事：用户按了**非语音键**上的「开关语音」时，主机应该
//! 主动写开麦还是关麦。遥控器是否接受，只能由随后的 `0x04` 音频开始或超时日志
//! 回答，不能用本函数的返回值代替。

use crate::AtvvCommand;

/// 主机等待遥控器回 `0x04`（或关麦后的本地收尾观察）的上限。
///
/// 2 秒覆盖一次 GATT 往返；更长只会把“固件忽略开麦”拖成看门狗静默。
pub const HOST_MIC_OPEN_RESPONSE_TIMEOUT_MS: u64 = 2_000;

/// 当前语音活动，供切换决定使用。不含会话号或设备身份。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostVoiceActivity {
    /// 没有语音流，也没有尚未等到 `0x04` 的主机开麦。
    Idle,
    /// 已经写过 `MIC_OPEN`，仍在等遥控器的 `0x04`。
    AwaitingAudio,
    /// ATVV 音频流进行中。
    Streaming,
    /// 流已停止，本机还在排空音频。
    Draining,
}

impl HostVoiceActivity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::AwaitingAudio => "awaiting_audio",
            Self::Streaming => "streaming",
            Self::Draining => "draining",
        }
    }
}

/// 「开关语音」这一次该做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostVoiceToggle {
    /// 写 `MIC_OPEN`（`0x0C`）。
    OpenMicrophone,
    /// 写 `MIC_CLOSE`（`0x0D`）。
    CloseMicrophone,
    /// 排空中不打断正在结束的会话。
    Ignore,
}

impl HostVoiceToggle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenMicrophone => "open",
            Self::CloseMicrophone => "close",
            Self::Ignore => "ignore",
        }
    }
}

/// 空闲开麦；正在等 `0x04` 或正在录音则关麦；排空中忽略。
pub fn host_voice_toggle(activity: HostVoiceActivity) -> HostVoiceToggle {
    match activity {
        HostVoiceActivity::Idle => HostVoiceToggle::OpenMicrophone,
        HostVoiceActivity::AwaitingAudio | HostVoiceActivity::Streaming => {
            HostVoiceToggle::CloseMicrophone
        }
        HostVoiceActivity::Draining => HostVoiceToggle::Ignore,
    }
}

/// 把决定编成 ATVV 控制写入。`Ignore` 没有字节。
///
/// 版本与编解码沿用 [`AtvvCommand`]：`version >= 0x0100` 的开麦是 `0x0C 0x00`，
/// 关麦是 `0x0D` 加会话号。
pub fn encode_host_command(
    decision: HostVoiceToggle,
    version: u16,
    codec: u8,
    session_id: u8,
) -> Option<Vec<u8>> {
    match decision {
        HostVoiceToggle::OpenMicrophone => AtvvCommand::MicrophoneOpen { version, codec }.encode(),
        HostVoiceToggle::CloseMicrophone => AtvvCommand::MicrophoneClose {
            version,
            session_id,
        }
        .encode(),
        HostVoiceToggle::Ignore => None,
    }
}

/// 主机开麦后，超时时刻是否应记「没等到 `0x04`」。
///
/// 流已经开始时不再记超时：`0x04` 已经到达，迟到的定时器必须作废。
pub fn host_open_wait_expired(
    pending: bool,
    elapsed_ms: u128,
    timeout_ms: u128,
    stream_started: bool,
) -> bool {
    pending && !stream_started && elapsed_ms >= timeout_ms
}

pub fn host_voice_decision_note(
    source: &str,
    activity: HostVoiceActivity,
    decision: HostVoiceToggle,
) -> String {
    format!(
        "host_voice action=toggle source={source} phase=requested activity={} decision={}",
        activity.as_str(),
        decision.as_str()
    )
}

pub fn host_voice_reject_note(source: &str, reason: &str) -> String {
    format!("host_voice action=toggle source={source} phase=rejected result=failed reason={reason}")
}

/// GATT 写入的一行。`result` 用 `attempt` / `passed` / `failed`。
///
/// `bytes` 是即将写入或已经写入的命令原文（例如 `0c00`），`error_code` 只接受
/// 稳定词，不接受系统错误原文（原文可能带路径）。
pub fn host_voice_gatt_note(
    command: &str,
    result: &str,
    bytes: &[u8],
    error_code: Option<&str>,
) -> String {
    let opcode = bytes.first().copied().unwrap_or(0);
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let error = error_code
        .map(|code| format!(" error_code={code}"))
        .unwrap_or_default();
    format!(
        "host_voice action={command} phase=gatt_write result={result} bytes={hex} opcode=0x{opcode:02X}{error}"
    )
}

pub fn host_voice_audio_wait_note(timeout_ms: u64) -> String {
    format!("host_voice action=audio_start phase=waiting timeout_ms={timeout_ms} opcode=0x04")
}

pub fn host_voice_audio_start_note(result: &str, elapsed_ms: u128) -> String {
    let note = if result == "timeout" {
        " note=remote_ignored_or_unsupported"
    } else {
        ""
    };
    format!(
        "host_voice action=audio_start phase=completed result={result} opcode=0x04 elapsed_ms={elapsed_ms}{note}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_opens_and_active_voice_closes() {
        assert_eq!(
            host_voice_toggle(HostVoiceActivity::Idle),
            HostVoiceToggle::OpenMicrophone
        );
        assert_eq!(
            host_voice_toggle(HostVoiceActivity::AwaitingAudio),
            HostVoiceToggle::CloseMicrophone
        );
        assert_eq!(
            host_voice_toggle(HostVoiceActivity::Streaming),
            HostVoiceToggle::CloseMicrophone
        );
        assert_eq!(
            host_voice_toggle(HostVoiceActivity::Draining),
            HostVoiceToggle::Ignore
        );
    }

    #[test]
    fn version_one_open_is_mic_open_and_close_includes_session() {
        assert_eq!(
            encode_host_command(HostVoiceToggle::OpenMicrophone, 0x0100, 2, 0).as_deref(),
            Some(&[0x0C, 0x00][..])
        );
        assert_eq!(
            encode_host_command(HostVoiceToggle::CloseMicrophone, 0x0100, 2, 7).as_deref(),
            Some(&[0x0D, 7][..])
        );
        assert_eq!(
            encode_host_command(HostVoiceToggle::CloseMicrophone, 0x0100, 2, 0).as_deref(),
            Some(&[0x0D, 0x00][..])
        );
        assert_eq!(
            encode_host_command(HostVoiceToggle::Ignore, 0x0100, 2, 0),
            None
        );
    }

    #[test]
    fn legacy_open_appends_codec() {
        assert_eq!(
            encode_host_command(HostVoiceToggle::OpenMicrophone, 1, 2, 0).as_deref(),
            Some(&[0x0C, 0x00, 2][..])
        );
        assert_eq!(
            encode_host_command(HostVoiceToggle::CloseMicrophone, 1, 2, 7).as_deref(),
            Some(&[0x0D][..])
        );
    }

    #[test]
    fn open_wait_expires_only_while_still_pending_and_idle() {
        assert!(!host_open_wait_expired(false, 2_000, 2_000, false));
        assert!(!host_open_wait_expired(true, 1_999, 2_000, false));
        assert!(!host_open_wait_expired(true, 2_000, 2_000, true));
        assert!(host_open_wait_expired(true, 2_000, 2_000, false));
    }

    #[test]
    fn log_lines_name_the_gatt_attempt_and_the_audio_start_outcome() {
        let open = encode_host_command(HostVoiceToggle::OpenMicrophone, 0x0100, 2, 0).unwrap();
        let attempt = host_voice_gatt_note("mic_open", "attempt", &open, None);
        assert!(attempt.contains("host_voice"));
        assert!(attempt.contains("action=mic_open"));
        assert!(attempt.contains("phase=gatt_write"));
        assert!(attempt.contains("result=attempt"));
        assert!(attempt.contains("bytes=0c00"));
        assert!(attempt.contains("opcode=0x0C"));

        let failed = host_voice_gatt_note("mic_open", "failed", &open, Some("gatt_unreachable"));
        assert!(failed.contains("result=failed"));
        assert!(failed.contains("error_code=gatt_unreachable"));
        assert!(!failed.contains('\\'));

        let close = encode_host_command(HostVoiceToggle::CloseMicrophone, 0x0100, 2, 0).unwrap();
        let closed = host_voice_gatt_note("mic_close", "passed", &close, None);
        assert!(closed.contains("action=mic_close"));
        assert!(closed.contains("result=passed"));
        assert!(closed.contains("bytes=0d00"));
        assert!(closed.contains("opcode=0x0D"));

        let waiting = host_voice_audio_wait_note(HOST_MIC_OPEN_RESPONSE_TIMEOUT_MS);
        assert!(waiting.contains("action=audio_start"));
        assert!(waiting.contains("phase=waiting"));
        assert!(waiting.contains("opcode=0x04"));
        assert!(waiting.contains("timeout_ms=2000"));

        let started = host_voice_audio_start_note("passed", 120);
        assert!(started.contains("result=passed"));
        assert!(started.contains("opcode=0x04"));
        assert!(started.contains("elapsed_ms=120"));
        assert!(!started.contains("remote_ignored"));

        let timed_out = host_voice_audio_start_note("timeout", 2000);
        assert!(timed_out.contains("result=timeout"));
        assert!(timed_out.contains("opcode=0x04"));
        assert!(timed_out.contains("note=remote_ignored_or_unsupported"));

        let decision = host_voice_decision_note(
            "button",
            HostVoiceActivity::Idle,
            HostVoiceToggle::OpenMicrophone,
        );
        assert!(decision.contains("source=button"));
        assert!(decision.contains("activity=idle"));
        assert!(decision.contains("decision=open"));

        let rejected = host_voice_reject_note("macro", "not_connected");
        assert!(rejected.contains("source=macro"));
        assert!(rejected.contains("result=failed"));
        assert!(rejected.contains("reason=not_connected"));
    }
}
