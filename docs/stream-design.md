# Stream 模块：设计规格

状态：仅设计。仓库中没有任何文件被修改。第 3 版（已纳入用户决定和两次独立评审）。
日期：2026-12-01。
基线：origin/main 的 e462720（batch-overflow、shared-leaks 和 `Fail::Fatal` 已合入）。下文所有 `file:line` 引用均指向该提交。

## 1. 结论

`stream()` 将变成初始化加一个 40 行的 IO 驱动。套接字和输出端（sink）之间的一切都移入 `Stream`，它持有一个 `Link` 和一个 `MediaRx`，只通过 `StreamIo` 接触外部世界。

计划从五个 PR 增加到七个（编号 1、2、3a、3b、4、5、6）。原因见第 10 节。

## 2. 决定

由用户做出。不再讨论。

1. Stream 有两层：Link 和 MediaRx。
2. `StreamIo` 是通往外部世界的唯一接缝。
3. Recording 保存解密后的消息，绝不保存原始 UDP 或密钥材料。
4. 手柄（controller）输入留在自己的线程上。Stream 在 `connected()` 中把一个 `FeedbackTx` 交给实时适配器；`step` 从不携带手柄状态。
5. 实时适配器根据 `NetSample` 组装 `Stats`、`Report` 和 `NetCheck`。Stream 只报告网络事实。
6. 每个会话（session）一个 µs 时钟，以 Pipeline 的基准时刻为起点。
7. 录制（recording）只在 CLI 标志后面才会进行，且永不进入 git。CI 回放（replay）一个由带种子的生成器产生的合成录制。
8. rp-bench 是一个独立的 crate。
9. `MediaConfig` 和 `LinkConfig` 带有供 `log!` 使用的 `verbose` 标志。
10. `LiveIo` 在看到 `Streaming` 事件时写入 `cx.streaming_at`。
11. Watchdog 是 `stream/mod.rs` 中的私有类型，不是一个模块，随安全退出 PR 一起合入。

## 3. 当前结构

### 3.1 `stream()` 全貌（`crates/rp-core/src/engine.rs:1210-1654`）

| 阶段 | 行 | 做什么 |
| --- | --- | --- |
| 探测 | 1224-1245 | 每个会话做一次 Senkusha（`probe::run`），结果保存在 `Ctx::probe`。 |
| 握手（handshake）准备 | 1246-1269 | 随机握手密钥和 ECDH 密钥，`StreamHandshake::new`。 |
| 套接字接管 | 1271-1293 | 绑定并连接（LAN）或 `take_data()`（PSN），然后执行 rp-net 策略：`mark_stream_socket`、`tunnel_interface`、`on_physical_lan`。为输入线程克隆一份。 |
| Takion 与状态 | 1294-1354 | `Takion::new`，每个串流的 `t0`（1301），`Rx { sock, asm, audio, out: Out { .. } }`，约 20 个循环局部变量，`takion.connect`（在 1331 发送 INIT）。 |
| 循环上半部 | 1372-1470 | 中止与截止时间（deadline）（1374-1404）、Takion 重传定时器、组装器截止时间、拥塞（congestion）报告与丢包监视、心跳（heartbeat）、IDR 节流器、麦克风排空、网络检测（netcheck）、统计（2 Hz）、报告（1 Hz）。 |
| 循环休眠 | 1471-1516 | 七个截止时间取最小值，麦克风上限 5 ms，事件刷新（1488），`ReadTimeout::update`，`recv`。 |
| 循环下半部 | 1518-1640 | 在 `handle_datagram` 期间记录的 `Pending` 工作：Takion 连接时的 BIG、串流握手、安装加密、STREAMINFO、`Connected`（丢包监视、心跳定时器、首个关键帧、输入线程）、corrupt 与 IDR 发送、`Streaming` 事件。 |
| 拆除 | 1641-1653 | 合并输入线程，需要时发送 DISCONNECT，休眠 50 ms，`takion.close()`，计数写入 meter，刷新。 |

### 3.2 谁拥有什么

| 状态 | 当前所有者 | 生命周期 |
| --- | --- | --- |
| `Takion<GkCrypt>`、`StreamHandshake`、`CongestionControl`、`next_hb`、`hs_deadline` | `stream()` 的局部变量 | 串流 |
| `FrameAssembler`、`AvAudio`（1004）、`PacketStats` | `Rx`（1049） | 串流 |
| profiles、`got_video`、`pending`、`netcheck::Window`、`EventBatch` | `Out`（937） | 串流 |
| `IdrPacer`、`LossWatch`、`ReadTimeout`、`video_deadline`、`last_rx_us`、`connected`、`ended_by_console`、`sock_failed`、`result` | 局部变量 | 串流 |
| `Meter`（160）、`MicPacketizer`、`AudioSink`、`streaming_at`（369）、`probe` | `Ctx`（358） | 会话 |
| 停止、画面、麦克风队列、手柄队列、链路类型 | `Inner` 的各部分（`lib.rs:266`） | 会话，跨线程 |
| 解码队列、IDR 闸门、输出端统计 | `Pipeline`（`needs_idr`、`stats`、`mark_connected`、`pipeline.rs:248-260`） | 会话，跨线程 |
| ctrl 结束 | `ctrl_done: &AtomicBool` | 一次尝试 |

`Rx` 既是 Takion 的输出端，又拥有 AV 涉及的一切，因为 `Takion` 在回调期间被可变借用（`takion.rs:808-815`）。这也是 `Pending`（928）存在的原因。

### 3.3 所有退出路径

进入循环之前用 `?` 是安全的，因为还没有任何连接：1226、1239（探测后的 `Stopped`）、1246、1248、1274、1278、1279、1293、1294、1297。自 e462720 起，其中两类是 `fatal(..)`：`random()`（139）和 `Takion::new`（1298，`fatal("takion: ..")`）。套接字相关的仍然是 `other(..)`。

在循环内部，每个退出都会设置 `result` 并 break，以便执行拆除（`try_break!`，1360-1370；1358 处的 TODO 要求把循环体改成函数）。

| # | 行 | 原因 | 已连接时的结果 | 连接前的结果 | DISCONNECT |
| --- | --- | --- | --- | --- | --- |
| 1 | 1374 | ctrl 线程结束 | `ConnectionLost` | `other("ctrl ended during the stream handshake")` | 已连接时发送 |
| 2 | 1382 | 握手截止时间（10 s） | 不适用 | `Rejected` | 否 |
| 3 | 1389 | 1080p 以上 3 s 内无视频 | `NoVideo` | 不适用 | 是 |
| 4 | 1393 | 停止 | `Ok(())` | `Stopped` | 已连接时发送 |
| 5 | 1400 | 画面变更（仅 LAN） | `NewPicture` | `NewPicture` | 已连接时发送 |
| 6 | 1415 | 丢包监视 | `StepDown` | 不适用 | 是 |
| 7 | 1423 | 心跳发送错误 | `other("takion send: ..")` | 不适用 | 是 |
| 8 | 1492 | `set_read_timeout` 错误 | `other` | `other` | 已连接时发送 |
| 9 | 1503 | recv 超时时已静默 3 s | `ConnectionLost` | 不适用 | 是 |
| 10 | 1510 | recv 错误 | `ConnectionLost` | `other("udp receive: ..")` | 从不（`sock_failed`） |
| 11a | 1524 | BIG 构建错误（`hs.start()`） | 不适用 | `fatal(..)` | 否 |
| 11b | 1529 | BIG 发送错误 | 不适用 | `other("send BIG: ..")` | 否 |
| 12 | 1534 | Takion 断开 | `ConnectionLost` | `Rejected` | 已连接时发送 |
| 13 | 1541, 1545 | corrupt 或 IDR 发送错误 | `other` | `other` | 已连接时发送 |
| 14 | 1550 | 主机发来 DISCONNECT | `other("the console ended the stream: ..")` | `Rejected` | 从不（`ended_by_console`） |
| 15 | 1561 | 握手错误（经 `on_bang` 收到错误的 BANG，`rp-proto/src/stream.rs:277`）。无法解码的消息不算退出：它会被丢弃（`rp-proto/src/stream.rs:259-262`） | `Rejected` | `Rejected` | 已连接时发送 |
| 16 | 1586, 1605 | 握手回复或首个关键帧请求发送错误 | `other` | `other` | 已连接时发送 |

DISCONNECT 规则只有一行：`connected && !ended_by_console && !sock_failed`（1644）。c0c3e6d 之后，发送错误不再意味着重传缓冲区已满；它意味着 Takion 已关闭或 MAC 校验失败。

“已连接”指串流握手完成（`StreamEvent::Connected`，1593）。一个通过了 Takion INIT 和 COOKIE 并发送了 BIG、但从未收到 BANG 的串流，退出时不发送 DISCONNECT。本规格保留这一行为（第 13 节）。

### 3.4 当前与提议

```mermaid
flowchart TB
  subgraph Now["Now: engine.rs stream(), 445 lines, no test calls it"]
    S["stream(): socket + clock + 20 locals + loop + teardown"]
    S --> TK["Takion, StreamHandshake, CongestionControl (rp-proto)"]
    S --> RX["Rx / Out / AvAudio / Pending"]
    S --> MT["Meter"]
    RX --> PIPE["Pipeline"]
    RX --> AS["AudioSink, HapticsOut"]
    RX --> EB["EventBatch"]
    S --> IN["Inner: stop, picture, mic, pad, link"]
    MT --> PIPE
  end
```

```mermaid
flowchart TB
  subgraph Shell["IO shell (engine.rs, engine/live_io.rs)"]
    SETUP["stream(): probe, keys, socket adoption (rp-net)"]
    DRV["drive(): clock, halts, ReadTimeout, recv, flush, 50 ms linger"]
    LIVE["LiveIo: Pipeline, AudioSink, HapticsOut, EventBatch, MicIn + packetizer, session Meter, rp-input thread"]
  end
  subgraph Core["Stream (crates/rp-core/src/stream/), no IO, no clock"]
    ST["Stream::step(now_us, Input) -> Step, with a private Watchdog"]
    ST --> LK["Link: Takion, handshake, heartbeat, congestion send, DISCONNECT"]
    ST --> MR["MediaRx: assembly, FEC, audio and haptics split, IDR and corrupt asks, counters"]
    ST -. tap .-> REC["recording::Writer"]
  end
  DRV -->|"Tick / Datagram / Halt"| ST
  LK -->|"decrypted AV, StreamInfo"| MR
  ST -->|StreamIo| LIVE
  RB["rp-bench: recording::Reader"] -->|"decrypted AV, StreamInfo, needs_idr"| MR
  MR -->|StreamIo| CNT["CountIo (rp-bench) / ScriptIo (tests)"]
```

## 4. 模块布局

```
crates/rp-core/src/stream/mod.rs        Stream, Input, Halt, Step, End, Watchdog (private)
crates/rp-core/src/stream/io.rs         StreamIo, Configure, NetSample, InputTx
crates/rp-core/src/stream/link.rs       Link, LinkConfig, LinkEvent
crates/rp-core/src/stream/media_rx.rs   MediaRx, MediaConfig, Ask
crates/rp-core/src/stream/recording.rs  Writer, Reader, Record, replay
crates/rp-core/src/engine/live_io.rs    LiveIo, drive(), the rp-input thread and its InputGuard
crates/rp-bench/                        replay binary, CountIo, generator, golden counters
```

引入时要处理两处命名冲突。`engine.rs` 把 `rp_proto::stream` 导入为 `stream`；在那里改名为 `proto_stream`。`Link` 已经是 rp-core 公开的有线/Wi-Fi 枚举（`netcheck.rs:8`，在 `engine.rs:1448` 读取）；新类型一律写作 `stream::Link`，从不通配导入。

`log!` 宏（`engine.rs:71`）移到 crate 根，以便 `stream/` 使用。

## 5. 接口

### 5.1 Stream

```rust
pub(crate) struct Stream { /* link, media, watchdog, loss watch, timers, recorder tap, state */ }

pub(crate) struct StreamConfig {
    pub link: LinkConfig,
    pub media: MediaConfig,
    /// Some(NO_VIDEO_US) above 1080p.
    pub no_video_us: Option<u64>,
    /// A LossWatch runs: LAN, a lower level exists, the login needed no passcode.
    pub step_down: bool,
    /// Size to announce when STREAMINFO carried no profile.
    pub asked: (u32, u32),
    pub hdr: bool,
}

pub(crate) enum Input<'a> {
    /// Run whatever is due. `idle`: the wait before this Tick ended with nothing received.
    Tick { idle: bool },
    /// One datagram from the stream socket. Decrypted in place.
    Datagram(&'a mut [u8]),
    /// The world outside asks the stream to end.
    Halt(Halt),
}

#[derive(Clone)]
pub(crate) enum Halt { Stop, NewPicture, CtrlEnded, RecvFailed(String), Shell(String) }

pub(crate) enum Step {
    /// Call again with Tick at this time, or sooner with a Datagram.
    Wake(u64),
    /// Terminal. The teardown has already run through `io`.
    Ended(Ended),
}

#[derive(Clone)]
pub(crate) struct Ended { pub end: End, pub disconnect_sent: bool }

impl Stream {
    /// No IO and no randomness: keys, tag and MTU arrive in the config.
    pub(crate) fn new(cfg: StreamConfig, tap: Option<recording::Writer>) -> Result<Self, End>;
    /// Sends INIT.
    pub(crate) fn start(&mut self, now_us: u64, io: &mut impl StreamIo);
    pub(crate) fn step(&mut self, now_us: u64, input: Input<'_>, io: &mut impl StreamIo) -> Step;
}
```

`now_us` 是一个不透明的单调 µs 值。Stream 只对它做比较和减法。

`Stream::new` 只在 `Link::new` 失败时失败，而后者只会因 `Takion::new`（`engine.rs:1298`）失败。错误是 `End::Setup("takion: ..")`，和现在一样映射为 `Fail::Fatal`。

它隐藏的东西：一轮内的工作顺序、七个截止时间及其最小值、5 ms 麦克风上限、何时宣告 `Streaming`（1080p 及以下在连接时，更高分辨率在第一帧（frame）时，每个串流一次）、丢包监视、Watchdog、同时发生的退出之间的优先级、`End` 到 `Fail` 的映射表，以及拆除。

每个 `Tick` 一次，Stream 读取 `io.needs_idr()`，在值变化时把这个边沿写入录制分接点（tap），并把值传给 `MediaRx::poll`。MediaRx 自己从不调用 `needs_idr`。

删除测试：没有 `Stream`，驱动就必须自己按正确顺序调用 Link 和 MediaRx，退出和拆除规则又回到那个持有套接字的函数里。那就是今天没有测试的 445 行。它值得存在。

#### Watchdog（`stream/mod.rs` 私有）

```rust
enum Trip { HandshakeTimeout, NoVideo, LinkSilent { quiet_us: u64 } }

impl Watchdog {
    fn new(now_us: u64, handshake_us: u64, silent_us: u64) -> Self;
    fn datagram(&mut self, now_us: u64);
    fn connected(&mut self, now_us: u64, no_video_us: Option<u64>);
    fn video(&mut self);
    /// Handshake and no-video deadlines. Every Tick.
    fn check(&self, now_us: u64) -> Option<Trip>;
    /// Silence. Only on `Tick { idle: true }`.
    fn idle(&self, now_us: u64) -> Option<Trip>;
    fn next_deadline(&self) -> Option<u64>;
}
```

静默规则，只说一次：只在 `Input::Tick { idle: true }` 上判定静默。驱动在上一次 `recv` 超时（timeout）时设置 `idle`，在第一个 Tick 和收到 Datagram 之后设为 false。这保留了线程被挂起时的现有行为：检查位于 recv 超时分支（1501-1507），所以在休眠超过 3 s、套接字里排着数据报（datagram）的情况下（iPad 从后台返回），下一次 `recv` 会成功，串流继续存活。如果每个 Tick 都判定静默，就会结束它。

它是一个类型而不是一个模块，因为它大约 40 行、只有一个调用者。它是一个类型而不是三个 `if`，因为它的退出可以写成不需要握手的表驱动测试，而且 `engine.rs:340` 处的 TODO（发送失败且 500 ms 内没有任何数据到达时快速失败）是同一规则的第四个输入。

### 5.2 StreamIo

```rust
pub trait StreamIo {
    // Out, per packet or per frame. No implementation may allocate, lock or log here.
    fn transmit(&mut self, datagram: &[u8]);
    /// A complete access unit, borrowed from the assembler. `first_unit_us` is on the step clock.
    fn frame(&mut self, f: &rp_proto::frame::Frame<'_>);
    fn audio(&mut self, frame_index: u16, opus: &[u8]);
    /// The pad's own actuators took the haptics frame. False: MediaRx turns it into rumble.
    fn haptics(&mut self, pcm: &[u8]) -> bool { false }

    // Out, rare.
    fn configure(&mut self, c: Configure<'_>);          // Video { codec, header } | Audio { header }
    fn event(&mut self, ev: SessionEvent);              // Rumble, Triggers, Streaming
    /// Network facts every 0.5 s and once at teardown.
    fn sample(&mut self, s: &NetSample);
    /// The stream handshake finished. `input` is the controller thread's send handle.
    fn connected(&mut self, now_us: u64, input: InputTx);
    /// Teardown starts: stop sending input. Called before the DISCONNECT.
    fn closing(&mut self);

    // In.
    /// The decoder side wants an IDR (sink request or a closed gate).
    fn needs_idr(&self) -> bool { false }
    /// Mic packets since the last call, ready to seal. True while the mic is open, so Stream
    /// polls again within 5 ms. Yields nothing while closed.
    fn mic(&mut self, out: &mut Vec<MicPacket>) -> bool;
}

pub struct NetSample {
    pub now_us: u64,
    /// The stream's last sample, sent from the teardown.
    pub stream_end: bool,
    /// Since the previous sample.
    pub net: Counters,
    pub rtt_us: Option<u64>,
    /// This stream so far.
    pub idr_requests: u64,
    pub asm_skipped: u64,
    pub untracked: u64,
    /// Loss % and jitter ms when the netcheck window closed in this sample.
    pub netcheck: Option<(f32, f32)>,
}

pub struct InputTx { pub feedback: FeedbackTx<GkCrypt>, pub version: StateVersion }
```

十一个方法：术语表里的五个（`frame`、`configure`、`audio`、`event`、`transmit`）再加六个。只有 `haptics` 和 `needs_idr` 有默认实现。`connected`、`closing` 和 `mic` 没有，所以适配器不会因为漏写而忘掉输入线程或麦克风。

关于这个 trait 的说明：

- 时钟不在 `StreamIo` 上。时间是 `step` 的参数，这就是 ADR-2 的显式时钟。今天的循环每轮读四次 `now()`（1372、1489、1497、1519）；Stream 每步只用一个值。差别是微秒级的。
- `connected()` 是输入经接缝进入的途径。`LiveIo` 用 `FeedbackTx` 启动 `rp-input`；`ScriptIo` 保留它并手动发送状态。`LiveIo::closing()` 停止并合并该线程，`InputGuard` 的 `Drop`（`engine.rs:1145`）留在 `LiveIo` 内部，作为 panic 或适配器未调用 `closing()` 就被丢弃时的兜底。
- `sample()`：`SessionStats` 把网络数字和 `fps_presented`、`decode_ms`、`glass_ms` 混在一起（`engine.rs:286-298`）。`LiveIo` 掌握输出端一侧（`Pipeline::stats()`、音频输出端、链路类型、VPN、探测 RTT、路径 MTU），所以由它合并。`stream_end: true` 的样本只把本串流最后的计数并入会话 Meter（即今天的 `counts_into_meter`，1650）。`LiveIo` 从不发出 `Report { last: true }`；那个留在 `run()`（414）中。
- `mic()` 产出的是包（packet），不是帧。分包器是会话状态（它的序号跨越静音和多个串流连续递增），每帧的 `is_open` 复查（1435）应该挨着 `MicIn`，所以两者都放在适配器里。
- `event()`：`LiveIo` 把事件推入它的 `EventBatch`，当事件是 `Streaming` 时写入 `cx.streaming_at`（今天在 1610 和 1636）。Stream 保留自己的每串流一次标志，这正是今天 `streaming_at.is_none()` 的作用，因为 `session()` 在每次尝试前会清空它（447）。

ADR-4 与热路径规则：`frame`、`audio`、`haptics` 和 `transmit` 传递借用的切片，并通过 `&mut impl StreamIo` 调用，因此会被单态化，不会增加复制、分配、锁（lock）或虚调用。现有的唯一一次复制——把访问单元复制进池化的解码缓冲区（`pipeline.rs:278-301`）——留在 `LiveIo::frame` 内。适配器每个串流一个对象，并且是唯一知道背后有 Pipeline 的东西。

它隐藏的东西：Pipeline、AudioSink、HapticsOut、EventBatch 及其刷新、MicIn、分包器、套接字及其发送错误计数器、rp-input 线程、输出端统计、链路类型、VPN、`streaming_at`。

删除测试：没有它，Stream 就要直接持有上述所有东西，也无法从脚本或文件运行。它值得存在。

### 5.3 Link

```rust
pub(crate) struct LinkConfig {
    pub session_id: String,
    pub launch_spec: LaunchSpec,
    pub rpcrypt: RpCrypt,
    pub handshake_key: [u8; 16],
    pub ecdh: Ecdh,
    pub tag: u32,
    pub takion_version: u8,
    pub path_mtu: usize,
    pub verbose: bool,
}

pub(crate) enum LinkEvent<'a> {
    /// Before any AV that the new keys release.
    StreamInfo(&'a StreamInfo),
    Connected,
    /// MAC checked and decrypted. Borrowed from the datagram.
    Av { header: &'a AvHeader, data: &'a [u8] },
    Rumble(Rumble),
    Triggers(TriggerEffects),
}

pub(crate) struct Loss { pub lost: u64, pub received: u64 }

impl Link {
    pub(crate) fn new(cfg: LinkConfig) -> Result<Self, End>;
    pub(crate) fn connect<I: StreamIo>(&mut self, now_us: u64, io: &mut I);
    pub(crate) fn datagram<I: StreamIo>(
        &mut self, now_us: u64, buf: &mut [u8], io: &mut I,
        up: &mut impl FnMut(LinkEvent<'_>, &mut I),
    ) -> Result<(), End>;
    /// Resends, the heartbeat, and the congestion report built from `loss`.
    pub(crate) fn poll<I: StreamIo>(&mut self, now_us: u64, loss: &mut PacketStats, io: &mut I)
        -> Result<Option<Loss>, End>;
    pub(crate) fn next_wake(&self) -> Option<u64>;
    pub(crate) fn ask<I: StreamIo>(&mut self, now_us: u64, ask: Ask, io: &mut I) -> Result<(), End>;
    pub(crate) fn mic<I: StreamIo>(&mut self, p: MicPacket, io: &mut I);
    /// Sends DISCONNECT when one is owed, then closes Takion. Idempotent. True if it was sent.
    /// Owed: the handshake finished, the console did not end the stream, and `socket_ok`.
    pub(crate) fn close<I: StreamIo>(&mut self, now_us: u64, socket_ok: bool, io: &mut I) -> bool;
    pub(crate) fn is_connected(&self) -> bool;
    pub(crate) fn rtt_us(&self) -> Option<u64>;
    pub(crate) fn untracked(&self) -> u64;
}
```

`Link::new` 只会因 `Takion::new` 失败，错误为 `End::Setup`。构建 BIG（`hs.start()`）失败为 `End::BigBuild`；发送失败为 `End::Send`。

Link 只使用 `io.transmit`。`up` 以参数形式接收 `io`，这样调用者的闭包可以把 AV 交给 MediaRx 而不需要第二个可变借用；这取代了 `Rx` 同时充当输出端和所有者的技巧。

`socket_ok` 是 Link 得知只有驱动才知道的事情的方式。Link 自己跟踪 `connected` 和 `ended_by_console`；`Stream::close` 对 `End::RecvFailed` 传 `socket_ok = false`，其他情况传 true。这复现了第 1644 行的全部三个条件。

`poll` 不接收 `up`。已核实：`Takion::handle_timeout`（`takion.rs:1020-1053`）只做发送（INIT 或 COOKIE 重试、来自 `SendBuffer::poll` 的重传），或在 Takion 握手放弃时发出 `Disconnected`。它从不递交 AV 或 DATA。`poll` 把这个 `Disconnected` 作为 `Err(End::TakionClosed)` 返回。

它隐藏的东西：`Takion<GkCrypt>` 及其私有的 `TakionSink` 适配器、`StreamHandshake`、延迟工作队列（queue）（今天的 `Pending::{Connected, Disconnected, Data}`）、按路径 MTU 对 BIG 分片、安装加密及其释放的延后 AV、profiles 先于这些 AV 递交的规则、心跳定时器及其 RTT 配对（`Meter::hb_sent`）、`CongestionControl`、三个控制消息编码器、`ended_by_console`，以及是否欠一个 DISCONNECT。

删除测试：只有一个调用者（Stream），所以这里考察的是集中度而不是复用。没有 Link，大约 200 行握手和 Takion 管道代码（1405-1426、1518-1631、1644-1649）会留在 `Stream::pass` 里，而且无法在不同时运行媒体的情况下脚本化握手。它值得存在，但理由不如 MediaRx 强。

### 5.4 MediaRx

对 H.265，MediaRx 的帧路径会在 `frame` 之前让每个组装好的帧经过 `RefGate`。
丢包（loss）之后，它只扣下那些从丢失画面预测的帧，并在这种情况持续 150 ms 后通过节流器请求关键帧（IDR）。见
[video-loss-concealment.md](video-loss-concealment.md)。

```rust
pub struct MediaConfig { pub codec: Codec, pub fps: u32, pub deadline_us: u64, pub verbose: bool }

pub enum Ask { Corrupt { from: u16, to: u16 }, Idr }

impl MediaRx {
    pub fn new(cfg: MediaConfig) -> Self;
    /// STREAMINFO: profiles and the audio header. Configures the decoder for profile 0.
    pub fn configure(&mut self, info: &StreamInfo, io: &mut impl StreamIo);
    /// The stream connected: queues the connect-time IDR ask.
    pub fn connected(&mut self, now_us: u64);
    /// One decrypted AV packet: video unit, audio or haptics.
    pub fn av(&mut self, now_us: u64, h: &AvHeader, data: &[u8], io: &mut impl StreamIo);
    /// The assembly deadline, IDR pacing against `needs_idr`, the end of a rumble.
    pub fn poll(&mut self, now_us: u64, needs_idr: bool, io: &mut impl StreamIo);
    pub fn next_deadline(&self) -> Option<u64>;
    /// What MediaRx wants sent to the console, in the order it decided.
    pub fn asks(&mut self) -> std::vec::Drain<'_, Ask>;
    /// Loss tracking, read by Link's congestion report.
    pub fn loss(&mut self) -> &mut PacketStats;
    pub fn counted(&mut self, loss: &Loss);
    /// Counters since the last call, and the netcheck window if it closed.
    pub fn sample(&mut self, now_us: u64) -> MediaSample;
    pub fn first_video(&self) -> Option<(u32, u32)>;
}
```

`needs_idr` 是参数，这样 MediaRx 在两种场景下都只有一个来源：Stream 传入本轮从 `io` 读到的值，回放传入录制的值。MediaRx 在 `io` 上只调用 `frame`、`audio`、`haptics`、`configure` 和 `event`。

网络检测窗口随其输入一起搬进来。已核实：`netcheck::Window::poll`（`netcheck.rs:162-173`）接收累计的丢失与接收计数，从窗口打开后的第一次 poll 起保留自己的基线（`base.get_or_insert`），然后报告差值。今天给它喂的是会话总数（`meter.total_packets()`，`engine.rs:1442`）。MediaRx 喂给它的是串流内的累计计数，这些计数由 `counted()` 维护。结果相同，因为只用到差值。

它隐藏的东西：`FrameAssembler` 和前向纠错（FEC）、两个 `AudioReceiver` 以及为什么有两个、`HapticsRumble`、触觉反馈（haptics）还是震动（rumble）的选择、profile 切换以及每次切换时的编解码器头、`header_ready`、`IdrPacer`、按区间的 `Counters`、`netcheck::Window`，以及请求队列（今天的 `Pending::{Corrupt, RequestIdr}`）。请求队列是预分配的 `Vec`，只排空、从不取走；今天的 `std::mem::take(&mut rx.out.pending)`（1520）会丢掉容量，因此每个产生工作的数据报都会重新分配。

删除测试：两个调用者（Stream 和 rp-bench）。没有它，`Out`、`AvAudio`、`Rx::on_av` 和节流器都要写两遍。它是最显然值得存在的一个。

### 5.5 Recording

```rust
pub mod recording {
    pub const VERSION: u16 = 1;

    pub enum Record<'a> {
        Info { media: MediaConfig, info: StreamInfoRef<'a> },
        Av { header: AvHeader, data: &'a [u8] },
        NeedsIdr(bool),
        Ask(Ask),
        End { frames: u64, corrupt: u64, recorder_dropped: u64 },
    }

    /// The rx-thread half: a memcpy into a preallocated ring. Never blocks, allocates or logs.
    pub struct Writer { /* SPSC byte ring producer, dropped counter */ }
    impl Writer {
        pub fn create(path: &Path, ring_bytes: usize) -> io::Result<Writer>;   // spawns rp-record
        pub fn push(&mut self, t_us: u64, r: &Record<'_>);
    }

    pub struct Reader { /* BufReader, reused record buffer */ }
    impl Reader {
        pub fn open(path: &Path) -> io::Result<Reader>;      // rejects another VERSION
        pub fn next(&mut self) -> io::Result<Option<(u64, Record<'_>)>>;
    }

    /// Drives `media` from `rec` on virtual time. `pace` sleeps to the record's timestamp.
    pub fn replay(rec: &mut Reader, media: &mut MediaRx, io: &mut impl StreamIo, pace: bool)
        -> io::Result<ReplayStats>;
}
```

它隐藏的东西：文件布局、环形缓冲区及其写线程、丢弃计数、版本检查，以及回放时何时调用 `poll`、用哪个 `needs_idr` 的规则。

删除测试：两个使用者（Stream 里的分接点、rp-bench 里的读取器）。没有它，rp-bench 就没有东西可读。它值得存在。

### 5.6 接缝与适配器

| 接缝 | 形式 | 生产环境 | 测试或回放 |
| --- | --- | --- | --- |
| Stream 到外部世界 | `trait StreamIo` | `LiveIo`（`engine/live_io.rs`） | `ScriptIo`（rp-core 测试：记录调用，脚本化 `needs_idr` 和 `mic`），`CountIo`（rp-bench） |
| 外部世界到 Stream | `Stream::step(now_us, Input)` | `drive()`：套接字、`Instant`、原子变量 | 测试脚本：`(now_us, Input)` 数组 |
| Link 到 MediaRx | `MediaRx::{configure, av, poll}` | Stream，由 Link 喂入 | `recording::replay`，由文件喂入 |

每个接缝在合入当天都有两个真实使用者。Link、MediaRx 和 Recording 是没有 trait 的具体类型：每个只有一个实现，加 trait 就是假想的接缝。现有接缝（`TakionSink`、`VideoSink`、`AudioSink`、`EventSink`）不变；`TakionSink` 变为 Link 私有。

测试适配器接在 `StreamIo` 处。一个脚本化的对端（`FakeConsole`，用 `rp-proto/src/stream.rs:392-440` 已经用来生成 BANG 和 STREAMINFO 的辅助函数，加上 `encode_init_ack` 和 `encode_cookie_ack` 构建）产生测试喂给 `step` 的数据报。

### 5.7 日志

`log!` 仍由 verbose 标志控制，且从不按包运行。今天每一行日志的去向：

| 今天 | 行 | 之后 |
| --- | --- | --- |
| senkusha 结果、失败、提前中止 | 1229, 1233, 1236 | `stream()` 初始化，不变 |
| 未设置 Wi-Fi 优先级；VPN 接口 | 1284, 1291 | `stream()` 初始化，不变 |
| `stream: WxH@fps codec kbps` | 1330 | `stream()` 初始化，不变 |
| 请求停止；请求变更画面 | 1397, 1401 | `drive()`，在看到中止的地方 |
| N ms 内没有收到主机任何数据 | 1504 | `drive()`，来自 `End::LinkSilent { quiet_us }` |
| udp receive: e | 1511 | `drive()`，在 `recv` 失败处 |
| takion disconnected: e；主机断开了串流 | 1536, 1551 | Link（`LinkConfig::verbose`） |
| takion 已连接，发送 BIG；BANG 已接受 | 1523, 1589 | Link |
| takion 启动后 N ms 串流连接 | 1594 | Link，减去它自己的启动时间 |
| 串流消息类型 N | 1625 | Link |
| STREAMINFO profile i | 1571 | `MediaRx::configure`（`MediaConfig::verbose`） |
| 视频 profile idx WxH | 962 | MediaRx |
| 第一帧在 N ms 组装完成 | 977 | MediaRx，减去串流的启动时间 |
| 解码队列满，视频头被丢弃 | 964 | `LiveIo::configure`，它能看到 `Pipeline::configure` 的结果 |
| STREAMINFO 音频；音频配置失败时的 `eprintln!` | 1578, 1579 | `LiveIo::configure` |
| 网络检测结论 | 1453 | `LiveIo::sample`，由它生成结论 |
| 每秒一次的音频统计 | 1464 | `LiveIo::sample` |
| 输入线程启动错误 | 1619 | `LiveIo::connected` |

全部保留。`LiveIo` 和 `drive()` 使用 `cx.v`。rp-bench 传入 `verbose: false`。

## 6. 线程与时间

线程（thread）不变（ADR-3）：

| 线程 | 运行什么 | 改动之后 |
| --- | --- | --- |
| 会话线程（串流期间即 rx 线程） | 初始化、`drive()`、`Stream::step`，因此也包括 Link、MediaRx 和每个 `LiveIo` 方法 | 同一线程，同一优先级 |
| `rp-input` | `FeedbackSender`，通过克隆的套接字上的 `FeedbackTx` 发送 | 由 `LiveIo::connected` 启动，由 `LiveIo::closing` 或其守卫的 `Drop` 合并 |
| ctrl 线程 | TCP ctrl，设置 `ctrl_done` | 不变；驱动把该标志转成 `Halt::CtrlEnded` |
| `rp-decode` | Pipeline，输出端 | 不变，位于 `LiveIo::frame` 之后 |
| `rp-events` | `EventSink::on_event` | 不变，位于 `LiveIo::event` 和 `LiveIo::flush` 之后 |
| `rp-record`（新增，仅在 `--record` 时） | 把录制环形缓冲区排空写入磁盘 | 默认关闭 |

驱动的完整内容：

```
stream.start(now, io)
idle = false
loop:
    if a halt is pending (ctrl_done, stop, picture):  step(now, Halt(..))        -> Ended
    step(now, Tick { idle })                          -> Wake(at) | Ended
    io.flush()                                        # the per-pass event flush
    set the read timeout if ReadTimeout says so (failure: step(now, Halt(Shell(msg))) -> Ended)
    recv:
      Ok(n):        idle = false; step(now, Datagram(&mut buf[..n]))  -> Wake | Ended
      timed out:    idle = true
      other error:  step(now, Halt(RecvFailed(e.to_string())))        -> Ended
on Ended: if disconnect_sent, sleep 50 ms; io.flush(); log and map End to Fail
```

这就是今天的每轮顺序：中止与截止时间、定时器工作、刷新、recv、数据报工作。`Tick` 是循环的上半部，`Datagram` 是下半部。有两处变动；都列在第 13 节。

每轮事件刷新：`LiveIo::flush()`，一个不在 trait 上的固有方法，由驱动在今天 1488 调用它的位置调用，并在 `Ended` 之后再调用一次（今天在 1652）。`EventBatch` 在 drop 时的刷新（`events.rs:168`）仍作为兜底。Stream 没有“会休眠的一轮”这个概念，测试和回放适配器也没有东西需要刷新。

时间注入：测试传入 `now_us` 字面量。`stream/` 下的任何代码都不得调用 `Instant::now()`；测试套件里用一个 grep 强制执行，和 ADR-2 对 rp-proto 的做法一样。

每个会话一个时钟。今天 `t0` 是每个串流一个（1301），而 `Meter` 是每个会话一个并持有 `Instant`（`half_start`、`sec_start`，181-182），最终报告用串流之外的 `Instant::now()` 打时间戳（414）。如果用每串流时钟上的 µs，就会比较来自不同纪元的时间戳。PR 1 添加 `Ctx::base: Instant`，也就是 `run()` 已经在 390 创建并交给 `Pipeline::new` 的那个时刻。它不添加 `Pipeline::now_us()`：`Shared::us` 是私有的（`pipeline.rs:172`）并保持私有，rp-input 线程需要一个它能拥有的 `Copy` 值，而且不改动 `pipeline.rs`。`stream()` 和 `spawn_input` 以 µs 读取 `base.elapsed()`；`LiveIo` 为 `Pipeline::frame` 和 `Pipeline::mark_connected` 把 µs 转回 `base + Duration`。Takion、组装器、拥塞控制、丢包监视和反馈发送器只使用差值和传给它们的起始值。两条“takion 启动后 N ms”日志（977、1594）减去串流的起始时间。

读超时与套接字：`ReadTimeout`（`engine/read_timeout.rs`）和 `recv` 留在 `drive()` 中。Stream 返回一个唤醒（wake）时间；驱动把它钳制到 `[FLOOR_US, 100 ms]`，并询问 `ReadTimeout` 是否需要 `setsockopt`。`timeout_sets` 计数器由驱动直接写入会话 Meter。套接字接管不移动：绑定或 `take_data`，然后调用 rp-net 的策略，位于 ADR-2 指定的那一处（1271-1293）。Stream 从不接触套接字；它看到的是作为值的数据报。

## 7. 退出与拆除

```rust
impl Stream {
    pub(crate) fn step(&mut self, now_us: u64, input: Input<'_>, io: &mut impl StreamIo) -> Step {
        if let Some(e) = &self.ended { return Step::Ended(e.clone()); }
        match self.pass(now_us, input, io) {
            Ok(wake) => Step::Wake(wake),
            Err(end) => Step::Ended(self.close(now_us, end, io)),
        }
    }
    fn pass(&mut self, now_us: u64, input: Input<'_>, io: &mut impl StreamIo) -> Result<u64, End>;
    fn close(&mut self, now_us: u64, end: End, io: &mut impl StreamIo) -> Ended;
}
```

`close` 依次执行：`io.closing()`（停止并合并输入线程，今天在 1641）；`link.close(now_us, socket_ok, io)`，其中 `socket_ok = !matches!(end, End::RecvFailed { .. })`（需要时发送 DISCONNECT，然后 `takion.close()`）；以 `stream_end: true` 调用 `io.sample()`。50 ms 休眠属于 IO，所以由驱动在 `disconnect_sent` 为 true 时执行。

为什么每个退出都会到达这里：

1. `Step::Ended` 只在一个地方构造，即 `close` 之后。
2. `pass`、Link 和 MediaRx 返回 `Result<_, End>`。`?` 在结构上就是正确的；`try_break!` 及其标签被删除。620e1e4 中那一类 bug（一个直接离开函数的 `?`）无法再写出来，因为离开 `pass` 正是到达 `close` 的途径。
3. 驱动在 `start` 和 `Ended` 之间没有 `?`，也没有 `return`。它自己的两种失败（`recv`、`set_read_timeout`）以 `Halt` 的形式送回。
4. `Drop for Stream` 里有 `debug_assert!(self.ended.is_some() || !self.started || std::thread::panicking())`。任何丢下已启动串流不管的测试都会失败。

`End` 保留带类型的原因。它是 `Clone`，因为重复调用 `step` 会返回存储的值，所以它不能持有 `io::Error`；今天只用到该错误的 `{e}`（1511、1512），所以它以 `String` 传递。`TakionError`、`TakionState` 和 `StreamError` 已经 derive 了 `Clone`。

```rust
#[derive(Clone)]
pub(crate) enum End {
    Stopped { connected: bool },
    NewPicture,
    StepDown,
    NoVideo,
    HandshakeTimeout(TakionState),
    CtrlEnded { connected: bool },
    LinkSilent { quiet_us: u64 },
    TakionClosed { err: TakionError, connected: bool },
    ConsoleClosed { reason: String, connected: bool },
    Handshake(StreamError),
    /// `hs.start()` could not build BIG from the session's fixed inputs.
    BigBuild(StreamError),
    Send { what: &'static str, err: TakionError },
    RecvFailed { msg: String, connected: bool },
    Shell(String),
    /// `Stream::new` or `Link::new`: Takion would not construct.
    Setup(String),
}

impl End { pub(crate) fn into_result(self) -> Result<(), Fail>; }
```

`into_result` 逐值、逐字符串地复现 3.3 中的表。它是 `stream/` 下唯一调用 `other()` 或 `fatal()` 的地方：

| `End` | 已连接 | 连接前 |
| --- | --- | --- |
| `Stopped` | `Ok(())` | `Fail::Stopped` |
| `NewPicture`、`StepDown`、`NoVideo` | 同名的 `Fail` | 同名的 `Fail` |
| `HandshakeTimeout(state)` | 不适用 | `Fail::Rejected("stream handshake timed out (takion ..)")` |
| `CtrlEnded` | `ConnectionLost` | `other("ctrl ended during the stream handshake")` |
| `LinkSilent` | `ConnectionLost` | 不适用 |
| `TakionClosed` | `ConnectionLost` | `Fail::Rejected("takion disconnected: ..")` |
| `ConsoleClosed` | `other("the console ended the stream: ..")` | `Fail::Rejected("console disconnected: ..")` |
| `Handshake(e)` | `Fail::Rejected(e)` | `Fail::Rejected(e)` |
| `BigBuild(e)` | 不适用 | `fatal(e)` |
| `Send { what, err }` | `other("{what}: {err}")` | `other("{what}: {err}")` |
| `RecvFailed` | `ConnectionLost` | `other("udp receive: ..")` |
| `Shell(msg)` | `other(msg)` | `other(msg)` |
| `Setup(msg)` | 不适用 | `fatal(msg)` |

有两个分支是致命的，即因会话固定输入而失败的两个：`BigBuild` 和 `Setup`。其他原来是 `other()` 的仍是 `other()`，因此重连预算可以重试它们。留在 `stream()` 中的初始化位置保持 e462720 赋予它们的处理：`random()` 是致命的，套接字调用是 `other`。

同一轮中多个退出条件同时成立时的优先级，由一个表驱动测试固定：

1. ctrl 结束
2. 握手截止时间
3. 无视频，但仅当链路没有静默时
4. 停止
5. 画面变更
6. 静默
7. 定时器驱动的退出（丢包监视、发送错误）

`Halt::Stop` 和 `Halt::NewPicture` 先检查 2 和 3，与今天的循环一样。有两点与今天不同。

静默排在中止之后。今天它在 `recv` 失败处判定，早于下一轮的中止；有了 `Tick { idle }`，下一轮的中止先处理。在最后一次静默等待期间到达的停止，今天得到 `ConnectionLost`，之后得到 `Ok(())`。ctrl 结束和画面变更也以同样方式优先于静默。

静默优先于无视频。两个时限都是 3 s，主机若在连接时就沉默，两者会在几微秒之内相继到期。`NoVideo` 会让策略以 1080p 重启（`engine/policy.rs:178`）；而已经断掉的链路必须以 `ConnectionLost` 结束。所以 Watchdog 只在距上一个数据报的时间低于静默时限时才报告 `NoVideo`，否则在空闲 Tick 上报告 `LinkSilent`。

## 8. 录制格式与 rp-bench

### 8.1 录制什么

分接点位于 Link 把消息交给 MediaRx 的地方：MAC 校验之后、解密之后、AV 头解析之后。它记录 MediaRx 消费了什么，以及 MediaRx 做了什么决定。

| 记录 | 方向 | 内容 | 是否驱动回放 |
| --- | --- | --- | --- |
| `Info` | 入 | 编解码器、fps、组装截止时间、每个视频 profile（宽、高、头）、音频头 | 是，第一条记录 |
| `Av` | 入 | 以固定显式布局写出的 `AvHeader` 字段（不是结构体的内存；`key_pos` 写为 0），载荷 | 是 |
| `NeedsIdr` | 入 | Stream 从 `io.needs_idr()` 读到的值，在其变化时记录 | 是：传给 `MediaRx::poll` |
| `Ask` | 出 | `Corrupt { from, to }` 或 `Idr` | 否；用于比对 |
| `End` | 不适用 | 实时运行的帧数、损坏帧数，以及录制器丢弃的记录数 | 否；用于比对 |

不录制：原始数据报、MAC、密钥、握手、心跳、震动和扳机 DATA 消息、麦克风、手柄输入。录制中永远不含密钥材料。但它确实包含解密后的游戏视频和音频，所以属于用户的内容：只能用 `rp play --record <path>` 生成，是本地文件，永不提交。

每条记录都有一个方向字节，这样添加出站类型时不需要新版本。

### 8.2 布局与版本

小端序。文件头：魔数 `RPREC\0`（6 字节）、`version: u16`、`flags: u32`、`start_unix_ms: u64`（仅供参考）。然后是记录：`len: u32, kind: u8, dir: u8, reserved: u16, t_us: u64, body[len]`。`t_us` 从串流开始计时。

读取器按 `len` 跳过不认识的 `kind`，所以新增记录类型不需要升版本号。修改已有内容的布局或含义则需要。读取器拒绝其他任何版本，错误信息会同时写出两个版本号；没有迁移，因为重新抓取一次很便宜，而 CI 的测试数据是生成的。

### 8.3 写入器与热路径

关闭录制时，代价是每个 AV 包一次 `Option` 分支。开启时，rx 线程把头和载荷复制到一个预分配的 SPSC 字节环形缓冲区（默认 8 MiB）后返回；由 `rp-record` 写文件。环形缓冲区满时丢弃该记录并计数。计数写入 `End`，rp-bench 拒绝用有丢弃的录制做闸门判定。这是只在录制时存在的、每包多一次的复制。

### 8.4 rp-bench 如何驱动 MediaRx

`recording::replay` 保留最近一次的 `NeedsIdr` 值（初始为 false）。在时刻 `t` 的每条 `Av` 记录之前，它对每个不晚于 `t` 的 `media.next_deadline()` 调用 `media.poll(d, needs_idr, io)`，然后调用 `media.poll(t, needs_idr, io)`，再调用 `media.av(t, ..)`，最后排空 `media.asks()`。这就是去掉套接字后的实时每轮顺序。不读取挂钟时间，解码器（decoder）的需求来自文件，所以同一个文件在任何机器上都给出相同的计数。

将回放产生的请求与录制的 `Ask` 记录比对：损坏帧请求必须完全一致，顺序和范围都一致，因为它们只由 AV 记录及其时间戳决定。关键帧请求只比较数量。节流器在 Tick 上触发，而实时运行的 Tick 时刻没有被录制；回放在记录时刻和组装截止时间上 poll，所以一个关键帧请求可能落在与实时运行不同的那次 poll 上。

两种模式：

- `rp-bench count <file>`：`CountIo`，虚拟时间，读多快就跑多快。这是 CI 闸门。
- `rp-bench decode <file>`：带真实 `VideoSink` 的 Pipeline，按 `t_us` 控速。只在专用机器上跑。是第一个 rp-bench PR 的后续工作。

### 8.5 测量什么

确定性指标，在 CI 中以与已提交的黄金文件完全相等为闸门：

- 输出的帧、经前向纠错恢复的帧、失败的帧、因等待关键帧而跳过的帧、被拒绝的分片（unit）（`FrameStats`）；
- 发出的请求：损坏报告和关键帧请求。与录制的请求相比，损坏报告必须一一相等，关键帧请求数量相等（8.4）；
- 音频帧、触觉反馈帧、震动事件；
- 每帧的组装延迟（latency），以录制的 µs 计（从第一个分片到完成）：p50、p99、最大值；
- 预热之后 `av` 和 `poll` 内部的分配次数，用 `rp-proto/tests/zero_alloc.rs` 中的分配器统计：必须为 0；
- 交给 `io.frame` 的字节数与接收字节数之比，即这一阶段的复制次数。

挂钟时间指标，专用机器，退化超过 10% 则阻止发布（ADR-6）：count 模式下每次 `av()` 调用的 ns 的 p50 和 p99；decode 模式下的解码与上屏延迟、队列深度和丢帧数（池，闸门判定）。

CI 测试数据是合成的：rp-bench 中的生成器用 `rp_proto::fec::encode` 和带种子的丢包、乱序与延迟模式构建 AV 包，并写出一个录制。真实抓取留在抓取它的机器上。

## 9. 接口带来的测试

全部在 `cargo test --workspace` 中运行，不需要套接字、线程或休眠。每个回归测试都用 `.harness/bin/prove-test.sh` 针对回退其修复的版本加以证明。

| Bug | 测试 | 为什么以前不可能有 |
| --- | --- | --- |
| 发送错误时跳过 DISCONNECT（620e1e4） | `every_exit_after_connect_tears_down`：对握手后可达的每个 `End`，脚本化一个已连接的串流，注入原因，断言 `closing()` 最先发生、`FakeConsole` 解码出的最后一个数据报是 DISCONNECT、且 `Ended.disconnect_sent` 为 true。`ConsoleClosed` 和 `RecvFailed` 断言相反的结果。第二张表在握手完成之前做同样的事（无 DISCONNECT，Takion 已关闭）。 | 没有测试能调用 `stream()`。那七个 `?` 退出是靠读代码找出来的。 |
| 溢出被当作致命错误（由 c0c3e6d 修复） | `a_console_that_stops_acking_does_not_end_the_stream`：`FakeConsole` 停止确认；Tick 让串流在心跳和关键帧请求上超出重传缓冲区的容量。断言全程为 `Step::Wake`、`NetSample::untracked` 递增，且串流只会因 `LinkSilent` 结束并尝试发送 DISCONNECT。 | 停止确认的对端是最简单的丢包脚本，但以前需要真实主机才能跑。 |
| 麦克风帧在静音后仍被发出（582d083） | 两个测试，`StreamIo::mic` 两侧各一个。Stream 侧：`stream_sends_what_mic_yields_and_keeps_nothing`：`ScriptIo` 产出一个包，然后报告已关闭，然后再产出一个；发送的恰好是这两个、只在连接之后，且打开期间唤醒间隔最多 5 ms。适配器侧：在真实 `MicIn` 上运行 `LiveIo::mic`，带一个推送线程和一个静音线程；静音之前推入的帧都不会在静音之后出来。 | 见下方说明。 |

关于麦克风竞态的说明：竞态本身在 `MicIn` 内部（先检查，再加锁），`mic.rs:141` 已经复现了它。Stream 测试无法制造那种交错。缺少的是循环这一侧的约定。当循环不再排空已关闭麦克风的队列时，竞态就变得可观察；这个假设（“已关闭即为空”）写在 1431 处的注释里。有了 `StreamIo::mic`，它就成了一个方法上的契约，两侧各有一个测试。

顺带得到的其他测试：

- 退出优先级以及 `End` 到 `Fail` 的映射表（第 7 节），逐行测试，包括静默与无视频的对比；
- Watchdog：三种触发写成表；长时间间隔后在 `Tick { idle: false }` 上不触发静默；
- 握手：BIG 按 MTU 分片，profiles 先于新密钥释放的 AV 到达 MediaRx，错误的 BANG 得到 `Rejected`；
- `Streaming`：1080p 及以下在连接时、更高分辨率在第一帧时发出，每个串流一次；
- 心跳 1 Hz，从其确认得到 RTT；
- IDR：连接时一个请求，之后在 `needs_idr` 为 true 期间每 250 ms 最多一个；
- MediaRx：预热后 `av` 和 `poll` 不分配；现有的两个引擎（engine）测试（`audio_and_haptics_indexes_do_not_interfere`、`untracked_sends_add_up_across_streams`）移到这里；
- 回放确定性：同一个录制跑两次得到完全相同的计数。

## 10. PR 计划

相对本规格第一版的编号：旧 1 即 1；旧 2 和 3 合为 2；旧 4 拆为 3a 和 3b；旧 5 即 4；旧 6 即 5；旧 7 即 6。

每个 PR：最后一次修改之后运行 `.harness/bin/gates.sh` 和 `.harness/bin/smoke.sh`，并引用结论行。实机检查需要在设备队列中拿到一个时段、`RP_MEDIA_MAX_DRAWABLES=3`、两次连接间隔 15 s，并需要一个人检查画面、声音和震动。

除了工作区 `Cargo.toml` 中 rp-bench 那一行，所有文件都在 rp-proto/rp-cli/rp-core 会话负责的 crate 里。

| PR | 范围 | 文件 | 必须保持不变 | 验证 | 风险 |
| --- | --- | --- | --- | --- | --- |
| 1. 会话 µs 时钟 | `Ctx::base`。串流时钟变为自该时刻起的 µs。`IdrPacer` 和 `Meter` 接收 `now_us`。 | `engine.rs`（Ctx、Meter、`stream()` 和 `spawn_input` 中的时钟、`run()` 中的最终报告），`idr.rs`（仅 IdrPacer）。不动 `pipeline.rs`。 | 每个 `SessionStats` 和 `Report` 值、关键帧节奏、帧到达时刻。 | 改写后的 IdrPacer 和 Meter 测试；一个验证 Meter 区间跨两个串流仍正确的新测试；一次 30 s 实机运行并阅读报告行。 | 低。任何假设串流时钟从接近 0 开始的地方。 |
| 2. 安全退出与 Watchdog | 循环的局部变量变成一个结构体，循环体变成返回 `Result<_, End>` 的方法，拆除变成一个函数。删除 `try_break!`。`End` 和 Watchdog 在新的 `stream/mod.rs` 中声明；循环仍留在 `engine.rs`。 | `engine.rs`，新增 `stream/mod.rs`，`lib.rs`（`mod` 行、`log!`） | 3.3 的每一行、唤醒时间和退出优先级：静默检查留在 recv 超时分支，在那里调用 Watchdog。拆除保持今天的顺序：DISCONNECT、休眠 50 ms、`takion.close()`。无行为变化。 | `End::into_result` 表驱动测试；Watchdog 表驱动测试，包括线程被挂起的情形；实机：停止、等待 15 s、首次尝试即重连成功；一次画面变更。 | 低到中。在唯一还没有测试的函数里做一次大规模机械改动。 |
| 3a. 拆分 Meter | `NetSample` 作为普通结构体。`Meter` 拆成产生样本的每串流计数器，以及把样本与 `PipeStats` 和音频统计合并成 `Stats`、`Report` 和 `NetCheck` 的会话 Meter。全部在 `engine.rs` 内；还没有 trait。 | `engine.rs` | 每个 `Stats`、`Report` 和 `NetCheck` 值，按今天的 NetCheck、Stats、Report 顺序发出。例外：报告总是和每第二个统计样本落在同一轮（第 13 节，变化 5）。 | 把一次 30 s 实机运行的报告行与上一个提交的运行逐字段比较；Meter 测试。 | 中。这里是数字可能偏移的地方。单独做能让偏移有据可查。 |
| 3b. MediaRx 与 LiveIo | `MediaRx`、`LiveIo`、`ScriptIo`，以及只包含 MediaRx 所调用方法的 `StreamIo`：`frame`、`audio`、`haptics`、`configure`、`event`。循环自己把 `pipe.needs_idr()` 传给 `MediaRx::poll`。`streaming_at` 在 `LiveIo::event` 中写入。 | 新增 `stream/media_rx.rs`、`stream/io.rs`、`engine/live_io.rs`；`engine.rs` 去掉 `Out`、`AvAudio`、`Rx::on_av`、节流器 | 帧（字节、序号、IDR 标志、到达时刻）、音频推送、震动、profile 切换时的 configure 调用、请求顺序。 | 用 `ScriptIo` 的 MediaRx 测试；一个零分配单元测试；实机 30 s：0 丢帧；由人检查画面、声音、震动。 | 对热路径而言最高。静态分派必须保持。 |
| 4. Link | `Link` 接管 Takion、握手、心跳、拥塞报告发送和 DISCONNECT。`StreamIo::transmit` 在此加入。`FakeConsole` 测试对端。 | 新增 `stream/link.rs`；`stream/io.rs`；`engine.rs` 去掉 `Pending`、`send()`、握手分支 | 握手的消息序列；退出 7 以及 11a 到 16；RTT。例外：放弃的 Takion 握手在该轮的上半部结束串流（第 13 节，变化 4）。 | 针对 `FakeConsole` 的 Link 测试；实机连接、停止、重连；如果有人能提供，再跑一次 PS4 和一次 PSN。 | 中到高。握手顺序，以及 CI 覆盖不到的两条路径（PS4、PSN）。 |
| 5. Stream::step 与驱动 | `Input`、`Step`、`Stream::step`、`drive()`。循环结构体移入 `stream/mod.rs`，Watchdog 变为私有。`StreamIo` 增加 `connected`、`closing`、`mic`、`sample` 和 `needs_idr`；输入线程及其守卫移入 `LiveIo`。`stream()` 变成初始化加 `drive()`。 | `stream/mod.rs`、`stream/io.rs`、`engine.rs`、`engine/live_io.rs` | 每轮顺序、唤醒钳制、每秒 `timeout_sets`、拆除。例外三处变化：静默在下一个 Tick、中止之后判定（第 13 节，变化 1），Tick 中产生的请求在该 Tick 内发送（变化 2），`takion.close()` 移到 50 ms 休眠之前，休眠现在由驱动执行（变化 3）。 | 第 9 节的三个 bug 测试和优先级表；实机：30 s 0 丢帧、停止并重连、画面变更、麦克风、关闭 Wi-Fi 5 s（需要人）。 | 中。每轮的时序。 |
| 6. 录制与 rp-bench | 格式、写入分接点、读取器、`replay`、`rp play --record`、带 count 模式的 rp-bench crate、生成器和黄金文件。`rp_core::stream::{MediaRx, StreamIo, recording}` 的 `pub`、`#[doc(hidden)]` 导出在此加入。 | 新增 `stream/recording.rs`、`crates/rp-bench/`；`stream/mod.rs`（分接点）、`lib.rs`（导出）、`rp-cli`、工作区 `Cargo.toml`、`GLOSSARY.md`、`docs/architecture.md` 中 ADR-6 的状态 | 不带 `--record` 的串流：每个 AV 包一次分支，此外无任何变化。 | 往返与确定性测试；通过公开接口做零分配检查；带 `--record` 实机 30 s：录制器 0 丢弃、丢帧数不变；该文件的回放与其 `End` 记录一致。 | 对引擎而言低。范围：decode 模式是后续工作。 |

为什么顺序与五步计划不同：

- PR 1 变大了。`Meter` 不能在每串流时钟上改用 µs（第 6 节），所以时钟变更随它一起做。
- PR 2 提前并承担更多。`try_break!` 使用循环标签，而标签不能跨越函数边界。PR 3b 和 4 移入方法中的每个可能失败的发送，都需要把错误带回宏内部的某个调用点。循环体已经是返回 `End` 的函数后，这些移动就可以用 `?`，并且在高风险移动开始之前就杜绝了 620e1e4 那一类问题。Watchdog 顺带加入，因为它的三种触发正是要改写的退出中的三个。
- 旧 PR 4 被拆分。拆分 Meter 是统计可能漂移的地方，MediaRx 是热路径可能变慢的地方。分开后，一次退化只指向一个原因。
- PR 5 是新增的。五步计划里没有 `Stream` 本身和驱动出现的那一步。它与 Link 分开，因为它是改变“何时运行”的那个。
- MediaRx 仍在 Link 之前，按原计划：它有两个调用者，而且正是 rp-bench 需要的。
- rp-bench 仍在最后。它只依赖 3b，所以如果想更早获益，可以与 4 和 5 并行构建；那时它的分接点放在 `Rx::event` 的 AV 分支里，直到 PR 5 把它移走。

## 11. 术语表变更

- **Stream**：补充 `step` 接收 `Tick`、`Datagram` 或 `Halt`，返回下一个唤醒时间或 `Ended`，并且每个退出都经过同一个 close。
- **Link**：补充 DISCONNECT 以及“向上递交解密后的 AV 和 STREAMINFO”。注明它与公开的 `Link` 枚举（有线或 Wi-Fi）无关。
- **MediaRx**：补充 IDR 节流，以及损坏报告和关键帧请求作为请求离开、由 Stream 交给 Link。把“每秒统计”改为“网络计数器”；与输出端统计的合并归实时适配器负责。
- **StreamIo**：列出十一个方法，并说明其中三个是入站的（`needs_idr`、`mic`，以及在 `connected` 中给出的输入句柄）。
- **Recording**：“在 Link 把消息交给 MediaRx 的地方抓取”，并补充 STREAMINFO、请求和 `needs_idr` 边沿。

## 12. 待定问题

无。第一版中的五个问题已成为第 2 节的决定 4 到 8。

## 13. 行为变化、什么会改变本设计、残余风险

行为变化。每一项都是有意为之且很小，每一项都属于某一个 PR：

| # | PR | 变化 |
| --- | --- | --- |
| 1 | 5 | 停止、ctrl 结束和画面变更优先于静默（第 7 节）。静默检查从 `recv` 失败处移到下一个 Tick，位于该轮的中止之后。它最早只能在这里移动，因为 `Tick { idle }` 在这里才出现；在此之前它留在 recv 超时分支。从这个 PR 起，静默也优先于无视频。 |
| 2 | 5 | 节流后的关键帧请求在同一步内发出。今天 `pacer.poll` 在上半部（1428）把 `Pending::RequestIdr` 放入队列，在下半部、`recv` 返回之后才发送，因此最多晚一次等待（麦克风打开时 5 ms，否则直到下一个定时器或数据报）。现在 Stream 在 Tick 末尾排空 `media.asks()`。组装器截止时间（1408）引发的损坏报告也一样。 |
| 3 | 5 | `takion.close()` 在 50 ms 逗留之前运行，而不是之后（今天：1647 休眠，1649 关闭）。今天两者之间不收发任何东西，所以只改变两个本地步骤的顺序。它在这里移动，是因为休眠变成了驱动的职责。 |
| 4 | 4 | 在 `handle_timeout` 中放弃的 Takion 握手会立即结束串流。今天它放入队列的 `Disconnected`（1406）要等到该轮的下半部。 |
| 5 | 3a | 1 Hz 的报告和 2 Hz 的统计来自同一个 0.5 s 样本，所以它们总是落在同一轮，顺序为 NetCheck、Stats、Report。今天它们是两个启动时刻相差几微秒的定时器（1338、1340），恰好重合时按同样顺序发出。在卡顿后的追赶期间（某一轮晚了 0.5 s 或更多），报告现在跟随偶数样本，所以可能比旧的报告定时器触发晚一轮；报告的数量及其区间之和保持不变（`after_a_stall_the_report_rides_the_even_sample`）。 |

PR 1、2、3b 和 6 不改变行为。

什么会改变本设计：

- 测量表明 `&mut impl StreamIo` 在 AV 路径上没有被内联（PR 3b 的零分配和每包 ns 数字）。那样的话，MediaRx 改为把适配器作为结构体的类型参数。
- 放弃 `engine.rs:340` 处的快速失败 TODO。那样的话，Watchdog 缩减为 `Stream::pass` 里的三个 `if`。
- 需要回放 Link（从抓取中复现握手或重传 bug）。这需要带密钥的原始数据报录制，而这已被排除；Link 只由 `FakeConsole` 脚本覆盖。

残余风险：

- PS4（Takion v9）和 PSN 串流走同一套 Link 代码，但没有自动化覆盖；PR 4 和 5 需要有人测试这两者，否则这两条路径就是未经验证地发布。
- 3.3 中的半开情形（Takion 已建立、握手未完成、无 DISCONNECT）被保留，没有修复。
- `StreamHandshake::handle_data` 返回一个 `Vec`，`Pending::Data` 复制每条 protobuf 消息（1104）。两者都是控制路径上的分配，来自心跳，约 1 Hz。它们原样移入 Link。`MicPacket` 每帧持有一个 `Vec`（麦克风打开时约 100 Hz）；同样不变。
- PR 3a 只有在每串流那一半仅交出一个 `NetSample`、别无其他时，才能消除 `.harness/deslop-allow.txt` 中六处 `Meter` 字段泄漏（第 20-25 行：`asm_skipped`、`half`、`idr_requests`、`rtt_us`、`sec`、`total`）。基线文件必须在那个 PR 中重新生成。
- 目前没有已知的实机检查能证明 DISCONNECT 已发送：无论哪种方式，主机在任何断开之后都会忙 10 到 14 s。“15 s 后首次尝试即重连成功”是弱证据；脚本化的拆除测试才是强证据。

## 14. PR 3b 的说明

代码与第 5.4 节的不同之处及原因。这些都不改变行为。

- `MediaRx::poll` 不结束震动。今天震动只在下一个 AV 包时结束（AV 路径中的 `HapticsRumble::tick`），如果在 `poll` 里驱动它，就会改为按定时器结束，这是行为变化。`av` 在每个包上驱动它，包括视频包，和以前一样。如果需要这个变化，它应与 PR 5 的其他时序变化放在一起。
- PR 3a 中的每串流 `NetMeter` 整体移入 `MediaRx`，所以 `the_split_meter_composes_what_the_old_one_did` 仍然原样运行它。它包括心跳 RTT 配对和已发送关键帧请求的计数，在 PR 4 把心跳交给 Link 之前，由循环通过 `MediaRx::net()` 喂入。关键帧请求仍在发送时计数，而不是在 MediaRx 请求时计数，所以在一批工作中途结束的串流报告的计数与以前相同。
- `loss()` 和 `counted(&Loss)` 合并为一个方法 `congestion(now_us, &mut CongestionControl) -> Option<CongestionPacket>`：它在 MediaRx 的丢包跟踪上 poll 拥塞控制，并记录它报告的内容。交出 `&mut PacketStats` 是一处字段泄漏（deslop），而且计数总是紧跟着 poll。
- 用 `sample(now_us, stream_end, untracked) -> NetSample` 代替 `sample(now_us) -> MediaSample`：在 Link 出现之前，untracked 计数来自循环中的 Takion。
- `MediaConfig` 带有 `start_us`，用于“takion 启动后 N ms 组装出第一帧”那条日志。
- 请求保留原来的位置。每次 `av` 和 `poll` 之后，循环把 `asks()` 移入它的 `Pending` 队列，所以损坏报告或关键帧请求在该数据报的其他工作中以与以前相同的顺序发送。连接时的关键帧请求在连接处理内部立即发出，和以前一样。
- 除 trait 之外，`LiveIo` 有三个固有方法：`flush`、`sample`（像 `on_sample` 那样通过会话 Meter 组装）和 `read_timeout_set`（Meter 现在归 LiveIo 所有）。循环保留自己的每串流一次 `Streaming` 标志；`LiveIo::event` 写入 `streaming_at`。
- `log!` 在这里移到了 crate 根，而不是 PR 2。
- 循环在每个节拍（Tick）都读取 `pipe.needs_idr()`，连接之前也读，以便传给 `poll`。这是两次 relaxed 原子加载，连接之前结果被忽略。
- 循环自己的 `Pending` 队列仍然每个数据报用 `mem::take` 取走，所以和以前一样重新分配。只有 MediaRx 的请求队列是预分配的；消除循环的重新分配推迟到 PR 5，届时循环移入 `stream/`。
- `audio_and_haptics_indexes_do_not_interfere` 随 `AvAudio` 移到 MediaRx 测试中。`untracked_sends_add_up_across_streams` 留在引擎测试中：自 PR 3a 起它测试的是会话 Meter，而不是 MediaRx。
- deslop 对 `rp_core::stream` 报告 `shallow-module`（35 个函数中有 22 个从外部调用）。在这个 PR 之前，该模块已经暴露了它的 Watchdog（8 个）和 `End::owes_disconnect`。MediaRx 增加 10 个，另有三个 NetMeter 事实经 `net()` 到达它。这一发现是 PR 3b 与 PR 5 之间的过渡状态：PR 4 把心跳事实移入 Link，PR 5 把循环移入 `stream/` 并让 Watchdog 变为私有。

## 15. PR 4 的说明

代码与第 5.3 节的不同之处及原因。一处行为变化，即第 13 节的变化 4：当 Takion 握手在 `handle_timeout` 中放弃时，`Link::poll` 返回 `End::TakionClosed`，因此串流在该轮的上半部结束。以前，`Disconnected` 在循环的 `Pending` 队列里一直等到 `recv` 之后（最多晚 100 ms，而且这段等待中的 recv 错误可能让它改为以 `RecvFailed` 结束）。`End` 及其 `Fail` 不变。`a_takion_handshake_that_gives_up_ends_the_stream_in_poll` 固定了这一点，在旧的排队方式下会失败。除此之外没有行为变化，只有连接时的一处重排：`Streaming` 现在在 `up(Connected)` 内部宣告，比连接时的关键帧请求发出早一次 `sendto`（以前请求先发）。事件是批量的、稍后才刷新，而且那次发送只会在 Takion 未连接时失败，所以外部看不到任何差别。

- 心跳 RTT 配对和关键帧计数留在 `NetMeter` 中。把它们移入 Link 会改变 `the_split_meter_composes_what_the_old_one_did`（它驱动 `NetMeter::heartbeat_sent`、`acked` 和 `idr_requested`）和 `the_sample_counts_bytes_frames_and_assembly_latency`（它使用 `MediaRx::net()`），而这个 PR 保持所有现有测试不变。Link 拥有心跳定时器及其发送，并报告三个事实：`heartbeat()` 返回它发送的 seq，`LinkEvent::Acked { seq }` 携带每个数据确认，`LinkEvent::Sending(Ask)` 在请求发出之前出现，所以关键帧请求仍在发送时计数。循环把它们喂给 `MediaRx::net()`。因此 `net()` 保留，`.harness/deslop-allow.txt` 中的 `shallow-module rp_core::stream` 一行也保留。按第 5.3 节的写法把配对移入 Link 并提供 `Link::rtt_us()`，需要修改那两个测试。这适合放在 PR 5，反正它要重写样本路径。
- `poll` 被拆成 `poll`（Takion 的定时器）、`congestion(io, report)` 和 `heartbeat(now, io)`。循环在 Takion 定时器和拥塞报告之间调用 MediaRx 的 `poll`，丢包监视可能在报告和心跳之间结束串流。只用一个 `poll` 会打乱这些顺序。`congestion` 接收一个构建报告的闭包（来自 PR 3b 的 `MediaRx::congestion`）并返回 `Loss`。
- 延迟队列仍然存放请求。上半部来自 MediaRx 的请求通过 `Link::queue` 放入，`handle_datagram` 期间 AV 引发的请求通过 `up` 收到的 `&mut Vec<Ask>` 推入。两者都在 `Link::work` 中、按今天的顺序与该数据报的其他工作一起发送。在 `LinkEvent::Connected` 上引发的请求立即发出，和连接时的关键帧请求一样。`up` 是 `FnMut(LinkEvent, &mut I, &mut Vec<Ask>)`，第三个参数正是为此。PR 5 在 Tick 末尾排空请求（变化 2）。
- `datagram` 只喂 Takion。排队的工作在 `work` 中运行，循环在每次 `recv` 之后调用它，包括超时的那次，和旧的下半部一样。`work` 对整个队列只用一个 `now_us`。旧循环在队列的每一轮重新读时钟，被密钥释放的延后 AV 用接收时间而不是工作时间打戳。两者相差几微秒。
- `close` 被拆成 `disconnect(now, &End, io) -> bool` 和 `close()`。50 ms 逗留仍在两者之间，因为把 `takion.close()` 移到它前面是变化 3（PR 5）。`disconnect` 用 `End::owes_disconnect(connected)` 做决定，即 `every_end_maps_to_the_fail_and_disconnect_it_had_before` 固定的规则，而不是用 `socket_ok` 标志。当欠一个 DISCONNECT 并且已尝试发送时它返回 true，所以即使发送失败，循环也和以前一样休眠。
- 输入线程在 `Link::work` 返回后、从 `Link::feedback_tx()` 启动，而不是在连接处理内部。它仍在连接时的关键帧请求发送之后启动。以前它在该数据报其余排队工作之前启动。它的第一次发送本来就和 rx 线程的发送存在竞争，所以这不引入新的顺序约束。如果同一队列中后面的工作结束了串流，线程就根本不会启动，而不是启动后再合并。
- `LinkConfig` 接收原始随机 tag。`Link::new` 设置最低位。它还接收 `takion_version: u8` 和 `path_mtu: usize`。
- `Link::state()` 保留，用于握手超时的消息。`Watchdog::is_connected` 已删除：循环读取 `Link::is_connected`。
- `StreamIo::transmit` 是必需的，与第 5.2 节一致。两个 MediaRx 测试适配器（`ScriptIo`、`CountIo`）增加了空的 `transmit`；没有改动任何测试体。`LiveIo` 持有 `&UdpSocket` 和会话的 `SendErrors`，循环保留同一个套接字用于 `recv` 和读超时。
- `FakeConsole`（在 `stream/link/tests.rs` 中）应答 INIT 和 COOKIE，用主机那一半密钥发送 BANG 和 STREAMINFO，为它的 DATA 和确认计算 MAC，并按消息类型读回 Link 的数据报，重组 BIG。rp-core 增加 `prost` 作为 dev-dependency（与 rp-proto 使用的版本相同），用来构建和读取这些消息。它不发送 AV，所以“profiles 先于新密钥释放的 AV 到达 MediaRx”只由 `up` 事件的顺序（STREAMINFO 先于 `Connected`）覆盖，而没有用延后 AV 覆盖。

## 16. PR 5 的说明

`Stream::step` 与驱动。循环离开了 `engine.rs`：`Stream`（在 `stream/mod.rs` 中）拥有 Link、MediaRx、Watchdog（现为私有）、丢包监视和样本定时器；`engine::drive` 拥有套接字、时钟、中止、读超时、每轮刷新和 50 ms 逗留。`stream()` 是初始化、`Stream::new`、`LiveIo::new`、`drive`、结束时的日志行、逗留和刷新。

第 13 节的三处行为变化，每一处都由一个测试固定，把代码改回旧方式时该测试会失败（通过变异检查，因为旧循环无法从测试中调用）：

| # | 变化 | 测试 |
| --- | --- | --- |
| 1 | 静默在下一个 `Tick { idle: true }`、该轮的中止之后判定，所以在最后一次静默等待期间发生的停止、画面变更或 ctrl 结束会胜出。静默也优先于无视频：链路静默时，`Stream` 忽略 Watchdog 的无视频触发。 | `a_stop_after_a_silent_wait_ends_as_stopped_not_lost`、`silence_beats_no_video`（以及 `exit_precedence` 的各行） |
| 2 | Tick 中引发的请求（IDR 节流器、组装器截止时间）在该 Tick 末尾发送（先 `Link::queue` 再 `Link::work`），而不是在下一次 `recv` 之后。 | `a_paced_idr_ask_goes_out_in_the_same_tick` |
| 3 | `takion.close()` 在 `Stream::close` 中运行，早于驱动的 50 ms 逗留。`stream_end` 样本随之移到逗留之前；它不组装任何东西，所以外部看不到。 | `takion_is_closed_before_the_linger` |

代码与第 5 到 7 节的不同之处及原因。这些都不改变行为。

- 优先级放在 `Stream` 中，而不是 Watchdog。`Watchdog::check` 仍然不论是否静默都报告无视频（它在 PR 2 的测试 `precedence_handshake_before_no_video_and_silence_is_separate` 不变）；在 `Watchdog::silent` 成立时，`Stream::deadlines` 丢弃该触发。`Halt::Stop` 和 `Halt::NewPicture` 先运行截止时间检查；`CtrlEnded`、`RecvFailed` 和 `Shell` 不运行，和以前一样。
- 驱动根据 step 返回的 `End` 记录“请求停止”“请求变更画面”和“没有收到主机任何数据”，在拆除之后而不是之前记录。它只在该结束原因是胜出的那个时才记录，和以前一样。
- `io.connected(t, InputTx)` 在数据报的工作之后、以连接时刻 `t` 调用，与 PR 4 对输入线程的处理一致。`LiveIo::connected` 还执行 `Pipeline::mark_connected(t)`，以前它在连接处理内部运行。时刻相同；唯一的区别在于被同一数据报后续工作结束的串流：它不再被标记为已连接。这样的串流在任何帧之前就结束了，所以只有最后一个串流以这种方式结束的会话，其最终报告的 `first_*_ms` 可能不同。
- 心跳 RTT 配对和关键帧计数从 `NetMeter` 移入 `link::LinkMeter`，通过 `Link::facts() -> LinkFacts { rtt_us, idr_requests, untracked }` 读取，由 `MediaRx::sample` 接收。`MediaRx::net()` 已删除。`LinkEvent::Acked` 和 `LinkEvent::Sending` 仍然向上传递，因为 PR 4 的三个 Link 测试会观察它们；`Stream` 忽略两者，所以在测试之外它们被标记为 `expect(dead_code)`。删除它们是留给以后 PR 的纯测试改动（PR 6 的分接点可能需要 `Sending`）。
- 本 PR 允许的测试改动：`the_split_meter_composes_what_the_old_one_did` 在 `NetMeter` 旁驱动一个 `LinkMeter`（断言的行不变）；`the_sample_counts_bytes_frames_and_assembly_latency` 通过 `m.out.net` 喂入 `packets` 并传入链路的事实。`a_gap_asks_for_a_corrupt_report_then_an_idr_and_skips_until_one_comes` 只改了它的 `sample` 参数（用 `LinkFacts::default()` 代替 `0`）。
- `LossWatch` 连同它的五个测试从 `engine/resilience.rs` 原样移到 `stream/loss_watch.rs`，这样 `stream` 不依赖 `engine`（否则是模块循环）。
- `FakeConsole` 从 `stream/link/tests.rs` 移到 `stream/fake_console.rs`（仅测试），以便 Stream 测试共用；它增加了 `audio()` 和 `streaminfo_of()`。Link 测试的测试体不变。
- 工作队列按数据报重新分配的问题已消除：`Link::work` 把队列与保留的批次 `Vec` 交换，两者都保住容量。`Work::Data` 仍然复制每条 protobuf 消息（第 13 节的残余风险）。
- `LiveIo::new` 接收两个结构体（本串流的部件、会话的借用）和输入套接字。`sample` 移到 trait 上；`flush`、`read_timeout_set` 和 `verbose` 保持为固有方法。
- 延后 AV 现在有测试了：`postponed_av_is_released_by_the_keys_in_the_bang_step` 发送一个抢在 BANG 之前到达的音频，并看到它在 BANG 那一步到达 `io.audio`。发现：只有当 BANG 先于 STREAMINFO 到达时，延后的视频才会被丢弃：BANG 的密钥释放它时 `header_ready` 仍为 false，所以 MediaRx 丢弃它（与 main 上一样；连接时的关键帧请求和 250 ms 节流器会再次请求，所以丢失的首个关键帧会自愈）。当 STREAMINFO 抢在 BANG 之前时，rp-proto 把它暂存并在 BANG 自己的批次中返回（`handshake_with_early_streaminfo`），而 `Link::on_data` 中先递交 profiles 的循环正是让被释放的视频能够组装的原因。那个循环是承重的；保留它。这里不改动。
- `step` 脚本无法到达以下几种，因此 `every_reachable_end_tears_down_in_order` 缺少它们：`StepDown`（需要几秒有丢包的 AV）、`BigBuild`、`Send` 和 `TakionClosed`（Takion 在 15 s 时放弃，晚于 10 s 的握手截止时间；由 Link 自己的测试覆盖）。它们到 `Fail` 的映射在 `every_end_maps_to_the_fail_and_disconnect_it_had_before` 中，不变。
- 第 11 节的术语表修改留给 PR 6，反正它会改 `GLOSSARY.md`。

## 17. PR 6 的说明

录制与 rp-bench。对不带 `--record` 的串流没有行为变化：分接点是 `Stream` 上半部中的 `Option<Tap>`，除非设置了 `Tuning::record` 否则为 `None`，所以代价是每个 AV 包、每次请求排空、每个 Tick 的 `needs_idr` 读取各一次分支。现有测试不变。

代码与第 5.5 节和第 8 节的不同之处及原因：

- 回放驱动的是 `MediaRx`（如 8.4 所述），而不是 `Stream::step`。经 `step` 回放需要数据报，而数据报需要密钥（决定 3，以及第 13 节：Link 只由 `FakeConsole` 覆盖）。
- 除 8.1 的类型外还有两种记录类型。`Start` 最先出现，携带媒体设置（编解码器、fps、组装截止时间，以及自丢包掩盖（loss concealment）工作以来的 `drop_frame_every` 和 `idr_wait_on_loss`），因为 AV 可能先于 STREAMINFO 到达，而回放在 `Info` 之前就需要它的 `MediaRx`。`Info` 只携带 STREAMINFO。`Connected` 标记连接时刻：没有它，回放的 IDR 节流器永远不会启动，关键帧计数也就不可能一致。类型编号：Start 1、Info 2、Connected 3、Av 4、NeedsIdr 5、Ask 6、End 7。
- 丢包掩盖（RefGate）不需要单独的记录：它位于 MediaRx 的帧路径上，所以相同的 AV 和相同的两项设置在回放时给出相同的跳过。它的 150 ms 关键帧兜底按 `poll` 时间运行，所以和节流器一样计入关键帧请求，而关键帧请求只比较数量。
- `replay(rec, io)` 从 `Start` 构建自己的 `MediaRx` 而不是接收一个，并且没有 `pace` 参数（decode 模式是后续工作）。它在每条记录的时刻之前（含该时刻）poll 每个组装截止时间，而不只是在 `Av` 之前，这样在实时 Tick 上录制的截止时间报告能与回放产生的配对。`NeedsIdr` 边沿之后紧跟一次用新值的 `poll(t)`：实时运行时，Tick 写入边沿后紧接着 poll，所以节流器在值变化时就看到它，而不是等到下一个 AV 包。
- `Reader::next` 改名为 `next_record`（clippy：容易与 `Iterator::next` 混淆；记录借用了读取器，所以它不能是迭代器）。
- `Writer::create(path, ring_bytes, start_unix_ms)`：由调用者传入仅供参考的挂钟时间，所以 `stream/` 下没有任何代码读取挂钟（`the_recorder_reads_no_clock`）。它用 `create_new` 打开，在 Unix 上权限为 0600：已存在的文件永远不会被覆盖（`an_existing_file_is_never_overwritten`），并且 `rp` 的 `--record` 只接受 `.rprec` 路径（`record_takes_only_an_rprec_path`），所以输错的路径永远不会截断配对（pairing）文件或其他任何文件。
- `--record` 仅限 CLI（`Tuning::record`；FFI 从不设置它）。无论 verbose 标志如何，rp-core 都用 `eprintln!` 报告录制失败或丢弃，因为是有人要求生成这个文件的。`Tap::finish` 在 `Stream::close` 内、`link.close()` 之后，于串流线程上合并 `rp-record`，所以磁盘卡住会卡住该串流的拆除（仅在 `--record` 时）。
- 环形缓冲区是基于两个有界 std 通道的 64 KiB 块池（共 8 MiB），而不是手写的字节环。`push` 复制到当前块；满的块交给 `rp-record`，空块被送回。没有分配（`push_allocates_nothing`）；`rp-record` 休眠时，交出一个块可能会短暂占用 std 的唤醒器互斥锁。没有空闲块，或记录大于一个块时：丢弃并计入 `End`。拆除时写入 `End` 并合并 `rp-record`，这只在 `--record` 时发生。
- 会话中的每个串流都有自己的文件：第一个在给定路径，第 n 个在 `<stem>-<n>.<ext>`。无法创建的文件会在 stderr 上报告，串流继续进行。
- `rp_core::stream` 是 `pub` 且 `#[doc(hidden)]`；其中的 `io`、`media_rx` 和 `recording` 是 `pub`，`link`、`ref_gate` 和 `Stream` 保持 crate 私有。`StreamIo` 公开使得 `Configure`、`InputTx`、`NetSample` 和 `LinkFacts` 也必须公开；`InputTx` 的字段保持 crate 私有，因为只有 rp-core 会构建它。
- rp-bench 以总和与平均值报告组装延迟，而不是 p50/p99/max：`CountIo` 看不到回放的时间。CI 也回放一个 H.265 用例（`h265_loss_replays_with_and_without_concealment`）：rp-proto 的 `testdata/phase0_cut.h265`（已在仓库中，在每个 slice header 之后切开）的访问单元，带种子化的分片丢失和整帧丢失，分别在 RefGate 开启和 `idr_wait_on_loss` 下运行，各自带与不带 `drop_frame_every: Some(7)`。四种都与其实时一侧一致，损坏请求一一对应，关键帧请求数量一致；只有 RefGate 开启时跳过才归于 RefGate（`concealed`）。给丢包掩盖负责人的观察，这里不做修改：在这份切开的抓取上、带 `drop_frame_every: Some(7)` 时，RefGate 开启送出 11 帧，`idr_wait_on_loss` 送出 61 帧；不带这个开关时两者都送出 70 帧。
- 合成录制的实时一侧是按实时串流的时间表运行的 `MediaRx`（每次唤醒一个 Tick：截止时间或 5 ms），所以回放和录制在不同时刻 poll，比对是真实的。它的 `needs_idr` 窗口短于 250 ms 的节流间隔，所以两边每个窗口都只触发一次。
- 测试：`a_recording_holds_no_key_material_and_no_raw_datagrams`（在一个携带音频和非零视频分片（文件中以解密形式保存）的脚本化会话的录制中，不存在握手密钥、任一 ECDH 私钥、共享密钥、rpcrypt 输入，或任一方向 GkCrypt 的密钥基、IV 和首个 GMAC 密钥的任何 8 字节窗口，也不存在任何原始或加密的主机数据报）、`a_recorded_session_replays_to_what_it_did_live`、`stream/recording/tests.rs` 中的格式测试，以及 rp-bench 中通过公开接口进行的黄金计数、确定性和 `av_and_poll_allocate_nothing_after_warm_up` 测试。
- 这里没有做的：带 `--record` 的 30 s 实机运行（需要设备队列和一个人），以及 `rp-bench decode`。

## 18. PR 6 后续工作的说明

合并后对录制与回放的审查。录制格式版本 2。

- 回放保真度：实时运行时，组装截止时间和 IDR 节流器在下一个 Tick 触发，而不是在截止时间本身，所以在截止时间与那个 Tick 之间到达的分片仍能补全它的帧。旧的回放在每个截止时间和每个 `Av` 之前都 poll，于是报告了实时运行从未出现过的损坏帧。现在，`MediaRx::poll` 触发了某些动作的 Tick（此时它返回 true）会写一条 `Poll` 记录（类型 8，无内容），回放只在 `Poll` 记录处、用最近一次的 `NeedsIdr` 值 poll。没有触发任何动作的 poll 什么也没改变，所以不把它写入文件是精确的。这取代了 8.4 的规则和第 17 节中的回放规则。节流器现在也在实时 Tick 时刻 poll，所以在长于 250 ms 且没有 AV 的 `needs_idr` 窗口中，关键帧请求也能一致。测试：`a_unit_after_the_deadline_but_before_the_tick_completes_its_frame_on_replay_too` 和 `idr_asks_match_through_a_long_needs_idr_window_with_no_av`（两者在旧规则下都以所报告的信息失败）。
- 版本 2 还把 `Info` 的 profile 数量写成 `u16` 而不是 `u8`。大于一个 64 KiB 块的记录会被丢弃并计数，所以最多只有 5461 个 profile 会到达 `encode`，一个编译期断言保证它低于 `u16::MAX`。版本 1 的文件会被拒绝，错误信息说明原因并要求重新抓取。为它们保留旧的回放规则就等于保留这个 bug。
- 各处都只接受 `.rprec`：`recording::check_path` 由 `Writer::create`（`InvalidInput`）调用，也由 `Session::start_*` 针对 `Tuning::record` 调用，后者会在接触网络之前以错误结束会话。CLI 保留自己的检查。
- `MediaConfig` 的字段、`LinkFacts` 的字段，以及除 `net` 之外的每个 `NetSample` 字段（rp-bench 的合成实时一侧会对 `net` 求和）都是 `pub(crate)`。
- 后续工作，这里没有做：rp-bench 的 `synth.rs` 仍然手工照抄 `Stream::tick` 的顺序，零分配测试只覆盖 H.264 用例，没有覆盖 H.265。
