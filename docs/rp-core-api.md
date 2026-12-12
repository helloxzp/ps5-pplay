# rp-core API（rp-core 与 rp-ffi 之间的契约）

2026-11-26 由 rp-core 负责人（会话 6d）与 rp-ffi 负责人（会话 a0）商定。rp-core 自 c88ac52 起实现了它，rp-ffi 直接使用；任何一方需要改动时，先改这个文件。

```rust
pub struct SessionConfig {
    pub host: std::net::IpAddr,
    pub regist_key: [u8; 16],
    pub rp_key: [u8; 16],
    pub height: u32,                // 540 | 720 | 1080 | 1440; width = height * 16 / 9
    pub fps: u32,                   // 30 | 60
    pub hdr: bool,                  // PS5 only; implies H265Hdr
    pub codec_pref: Codec,          // H264 | H265
    pub bitrate_kbps: Option<u32>,  // None: preset by height
    pub microphone: bool,           // on start: MIC_CONNECT, then MIC_TOGGLE unmuted
}

pub struct SessionStats {
    pub rtt_ms: f32, pub fps_net: f32, pub fps_presented: f32, pub fps_generated: f32, pub mbps: f32, pub loss_pct: f32,
    pub frames_dropped: u64, pub assembly_ms: f32, pub decode_ms: f32, pub glass_ms: f32,
}

pub enum SessionEvent {
    Waking, Connecting,
    Streaming { width: u32, height: u32, codec: Codec, hdr: bool },   // what the console actually gave
    Reconnecting,                                          // link dropped, retrying
    PasscodeNeeded { wrong: bool },                        // console wants its 4-digit login passcode
    Stats(SessionStats),                                   // ~2 Hz
    NetCheck(NetCheck),                                    // once per stream, ~6 s in: grade, fix kind, advice
    Rumble(rp_proto::feedback::Rumble),                    // DATA type 7
    Triggers(rp_proto::feedback::TriggerEffects),          // DATA type 11, raw; rp-ffi decodes
    Ended { error: Option<SessionError> },                 // always the last event
}

pub enum SessionError { Unreachable, CannotWake, Busy, RemotePlayOff, ConnectionLost, Other(String) }

/// Called from one dedicated rp-core event thread (never rx/decode). Must return quickly.
pub trait EventSink: Send + Sync + 'static {
    fn on_event(&self, event: SessionEvent);
}

pub struct Session { /* ... */ }
impl Session {
    /// Non-blocking: spawns the session threads. Video never crosses the FFI: the caller builds
    /// the sink (e.g. `VtMetalSink::with_layer(layer)` via rp-ffi's raw C side channel) and
    /// rp-core owns decode and present from then on.
    pub fn start(cfg: SessionConfig, events: Arc<dyn EventSink>,
                 video: Box<dyn rp_media::VideoSink + Send>) -> Session;
    /// Never blocks; keeps the latest state; the input thread sends on change.
    pub fn set_controller(&self, state: &rp_proto::controller::ControllerState);
    /// Never blocks; bounded queue, oldest dropped. Sealed with rp_proto::mic on the Takion thread.
    pub fn push_mic_frame(&self, frame: &[u8; 40]);
    pub fn set_mic_muted(&self, muted: bool);              // MIC_TOGGLE
    pub fn rest(&self) -> Result<(), SessionError>;        // rest mode, then Ended
    pub fn submit_passcode(&self, passcode: &str) -> Result<(), SessionError>; // 4 digits, while asked
    pub fn stop(&self);                                    // idempotent; Ended follows
    /// LAN only. Restarts the stream at a new size, quality or HDR inside this session.
    pub fn change_picture(&self, picture: Picture) -> Result<(), SessionError>;
    /// Never blocks (atomic). The decode thread calls `VideoSink::set_presenting` on change.
    pub fn set_video_visible(&self, visible: bool);
}
impl Drop for Session { fn drop(&mut self) { self.stop() } }
```

- `ControllerState`（rp-proto，6d）：按键位掩码、两个 i16 摇杆、两个 u8 扳机、触摸点、陀螺仪和加速度计 f32。
- 1440p：如果主机拒绝，rp-core 会静默回退到 1080p；`Streaming` 报告实际尺寸。
- Busy = 403，原因码 `0x80108b10`（"in use"，正在使用中）。
- 以后：`start` 增加 `audio: Option<Box<dyn AudioOut + Send>>` 参数（v1 中没有）。
- Opus 编码（rp-mic）留在 rp-ffi；rp-core 只看到 40 字节的帧。
- 麦克风流程：每个会话发送一次 MIC_CONNECT：若 `cfg.microphone` 为真则在开始时发送，否则在第一次 `set_mic_muted(false)` 时发送；然后发送 MIC_TOGGLE。之后的切换只发送 MIC_TOGGLE。在会话 id 之后立即发送两条 MIC_TOGGLE(unmuted) 消息。
- 在 MIC_CONNECT 之前或静音期间调用 `push_mic_frame`：静默丢弃。每个会话一个 `rp_proto::mic::MicPacketizer`，按主机类型创建（PS5 在偏移 19 处多一个零字节），这样 `frame_index` 在静音前后保持连续。
- 静音极性很容易弄反：静音时 `toggle[2] = 0`，与 `rp_proto::ctrl::send_mic_toggle` 的做法一致。如果主机不理会麦克风，先查这一点。

## 实际实现（c88ac52）

- `Streaming { codec }` 只会是 `H264 | H265`；当被接受的那次尝试是 H.265 HDR 时，`hdr` 为 true。每次成功建立的尝试（重试、降档、重连）都会再次发送 `Streaming`。
- 当已连接的串流 3 s 内什么都没收到（链路丢失）时，以及每次降档重启之前，都会发出 `Reconnecting`。引擎每次尝试前等待 6 s，在断开后 30 s 内最多尝试 4 次；串流保持 15 s 后，这个配额重置。重连时如遇口令请求，会话以普通错误结束；需要口令的会话不会自动降档（afbfcb2..3a86301）。
- `PasscodeNeeded`：在用户输入期间，ctrl 连接仍持续维护（心跳），10 s 的会话 id
  超时暂停；`stop()` 可取消；请求发出 3 分钟后仍无口令，
  会话以普通错误结束。这 3 分钟按每次请求计：每次输错口令都会再次询问并重新计时。口令从不记录也不保存。
- 为 CLI 增加、rp-ffi 不使用的：`Session::start_with(cfg, events, video, Tuning)`、`Tuning`、`Report`、`ReportHook`、`Counters`。`Session::start` 与上文一致。
- 错误：串流中途 ctrl 关闭为 `ConnectionLost`；主机发来 DISCONNECT 为 `Other(reason)`。Busy 在每次尝试（包括第一次）中最多重试 7 次，间隔 2 s，之后才 `Ended { Busy }`：任何客户端离开后，主机在 10-14 s 内都会回答 busy。开始时没有发现应答：唤醒包持续发送 25 s（`Waking`），然后 `Ended { Unreachable }`；但只发往本设备自身某个子网上的地址（不跨 VPN；Windows 上暂不支持，那里不读取子网，也不发送盲唤醒），并且设置了 `Tuning.no_wake` 时不发送，因为正在进入待机模式的主机会有一段时间保持静默。
- `rest()` 将 GOTO_BED 排入队列，然后停止。
- `change_picture(Picture { height, high_quality, hdr })`（尚未在实机上试过）：正在运行的串流以一次干净的 DISCONNECT 结束，然后是 `Reconnecting`、等待主机的拒绝窗口（10-14 s），再以主机给出的参数发出 `Streaming`。音频、麦克风、手柄和事件队列继续运行。这次重启有自己的重连配额，并会重试 busy。口令请求会交给用户（因为是用户刚选择了这次更改），这一点与重连时不同。它从所请求的设置重新开始：降档或 H.264 回退不会延续，被拒绝的新画面设置会像开始时一样回退（1080p 以上回退到 1080p，再回退到 H.264）。后来的请求会替换一个仍在等待的请求；在登录期间发出的请求会在串流开始前重启，所以 `Reconnecting` 可能出现在第一个 `Streaming` 之前，需要口令的主机会再次询问。高度：540、720、1080、1440、2160。PSN 会话以及会话结束之后会被拒绝。在已经解码过帧的流水线上更改编解码器或 HDR 尚未在实机上试过。rp-ffi 和 App 尚未使用它。
- 视频：rp-ffi 传入 `rp_media::apple::VtMetalSink::with_layer(layer)`，当 App 没有提供图层时传入 `VtMetalSink::headless()`。
- 隐藏窗口（6d/c7/a0 商定，在 c88ac52 之后）：`Session::set_video_visible(false)` 保持接收和解码运行，停止送显。rp-media 增加 `VideoSink::set_presenting(&mut self, on: bool) {}`（默认方法）和 `SinkStats::skipped_hidden`，与 `frames_dropped` 分开计数。取消隐藏时不请求关键帧（IDR）：参考帧链保持最新，所以下一帧就能送显。只有在 `request_idr()` 要求时才请求关键帧（例如隐藏期间发生解码错误）。App 根据 NSWindow 遮挡、最小化和 scenePhase 来驱动它。
- 尚未在实机上试过：麦克风、震动和扳机事件、手柄反馈包。
