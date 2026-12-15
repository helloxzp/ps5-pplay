# 架构

**前提假设：** 项目根目录即本仓库。目标平台：先做 macOS，再做 iPadOS 和 Android，最后做 Windows 和 Linux。目标：在所有 Remote Play 客户端（client）中附加延迟（latency）最低，并具备 Apple 水准的 UI。想法清单见 `ideas.md`。

## 1. 形态：Rust 引擎（engine）作为库，每个平台一套原生 UI

```mermaid
flowchart TB
  subgraph Shells["UI shells (thin, native)"]
    SW["SwiftUI app<br/>macOS + iPadOS (one codebase)"]
    AN["Jetpack Compose app<br/>Android"]
    DT["Desktop shell<br/>Windows + Linux (later)"]
  end

  subgraph Engine["Rust engine (static lib / .so / xcframework)"]
    FFI["ffi<br/>UniFFI bindings: commands in, events out"]
    CORE["engine<br/>session orchestration, pacing, adaptive bitrate, stats"]
    PROTO["proto (sans-IO)<br/>discovery · regist · session · takion · crypto · FEC"]
    NET["net<br/>UDP/TCP sockets, real-time threads"]
    subgraph PAL["Platform layer (one impl per OS, selected at compile time)"]
      DEC["VideoSink: decode<br/>VideoToolbox · MediaCodec · D3D11VA · VAAPI/Vulkan Video/NVDEC"]
      PRE["VideoSink: present<br/>Metal · MediaCodec→Surface · D3D11 · Vulkan"]
      AUD["AudioOut<br/>AudioUnit · AAudio · WASAPI · PipeWire"]
      PAD["Input<br/>GameController.framework · Android InputDevice · SDL3"]
    end
  end

  SW & AN & DT --> FFI --> CORE
  CORE --> PROTO
  CORE --> NET
  CORE --> DEC --> PRE
  CORE --> AUD
  PAD --> CORE
```

UI 从不接触视频帧（frame）。它把原生 surface 句柄（`CAMetalLayer`、`ANativeWindow`、HWND）交给引擎，此后像素由引擎全权负责。surface 句柄无法穿过 UniFFI，所以走一条小的原始旁路通道：Apple 平台上是一个 C 函数，Android 上是一个 JNI 函数。

## 2. 热路径：线程（thread）与队列

```mermaid
flowchart LR
  RX["net-rx thread<br/>recv → decrypt → reorder → FEC"] -- "SPSC ring (complete AUs)" --> DEC["decode thread<br/>HW decoder submit"]
  DEC -- "native frame handle (no copy)" --> PRE["present on decode-complete (VRR/ProMotion)<br/>display-link pacing only on fixed refresh"]
  RX -- "audio packets" --> AD["Opus decode (rx side)"] -- "PCM ring" --> AU["audio callback<br/>pull PCM + drift correction"]
  IN["input thread<br/>1 kHz poll, send on change"] --> TX["net-tx<br/>takion send + congestion report"]
  RX -- "loss / jitter stats" --> CC["rate controller<br/>200 ms tick"] --> TX
```

热路径规则：
- 热路径上不分配内存、不加锁、不写日志。使用预分配的环形缓冲区，日志事件发往无锁的输出端（sink）。
- 提高线程优先级：macOS/iOS 上对 rx、解码（decode）和音频线程使用 time-constraint 策略；Android 用 `THREAD_PRIORITY_URGENT_AUDIO` / `DISPLAY`；Windows 用 MMCSS。
- 每一帧都带时间戳（`rx_first`、`rx_complete`、`decoded`、`presented`）。统计数据顺带就有，性能回退也可以度量。
- 密钥流预生成在独立线程上运行，因此 rx 线程上的解密只是一次 XOR。

## 3. 决策（ADR）

### ADR-1 原生 UI 外壳层（shell）+ 单一 Rust 引擎（取代"先用 Slint"）
- **背景：** iPad 和 Android 现在都是目标平台。在 iPad 上"像 Apple"意味着触控、sheet、台前调度（Stage Manager）和系统手柄（controller）UI。跨平台 Rust UI 工具包在移动端看起来格格不入，而且它们对移动端的支持不如桌面端。
- **决策：** SwiftUI 用一套代码覆盖 macOS 和 iPadOS，Jetpack Compose 覆盖 Android。引擎通过 **UniFFI**（Mozilla 的 Swift 和 Kotlin 绑定生成器；引入前先核实当前版本和文档）暴露命令和事件。原生 surface 句柄走原始 C/JNI 旁路通道。FFI 传递生命周期事件（`suspend`、`resume`）；恢复时引擎重建解码器（decoder）并请求一个关键帧（IDR）。Windows 和 Linux 以后再做，届时再选外壳层。
- **后果：** 大约 3 套轻薄 UI（每套约 1–2k 行：主机列表、配对（pairing）、设置面板、浮层）。所有协议、媒体和延迟逻辑只用 Rust 写一次。

### ADR-2 无 IO（sans-IO）协议 crate
- **决策：** `proto` 只包含纯状态机：输入字节，输出字节和事件，外加一个显式时钟。它没有 socket、线程，也不调用 `std::time::Instant::now()`。`discovery.rs` 目前会做 I/O，将拆分为 `discovery`（编解码）和 `net`（socket）。
- **原因：** 测试可确定复现；可以对每个解析器做模糊测试；可以从 pcap 回放（replay）抓到的会话（session），离线复现卡顿问题；同一份代码不加修改即可在 iOS 和 Android 上运行。
- **Socket：** 引擎接管 socket 时由 `net` 应用 socket 策略。无论谁绑定 socket（局域网由 `engine`，打洞得到的 PSN socket 由 `psn`），引擎都在同一处接管它（`engine.rs` 的串流建立），并在那里应用 `net` 的策略（`mark_stream_socket`、`set_dont_fragment`、`tunnel_interface`、`on_physical_lan`）。状态机不关心 socket 从哪来，因为 PSN 远程游玩会打洞出一个 UDP socket，随后它就成为 Takion socket。

### ADR-2b 协议可插拔：通用接口包，每个协议一个包（2026-12-16）
- **背景：** 除了 PlayStation 的 Remote Play，还要接 PC 的 GameStream（Moonlight 讲的协议）。原先 App 直接依赖 `engine`、`proto`、`psn` 三个包，游戏窗口用到的事件、统计、手柄状态也都是这三个包里的类型，第二个协议只能反过来依赖 PlayStation 的包。
- **决策：**
  - `session`：零依赖的通用接口。`Stream`（停止、手柄、声音、换画面、休眠、是什么机器）、`SessionEvent`、`SessionStats`、`SessionError`、`EventSink`、`Picture`、手柄状态（`controller`）、震动和扳机效果（`feedback`）、连接评级（`netcheck`）。游戏窗口、手柄和声音只认它。
  - `playstation`：PlayStation 的全部，一个 crate。根上是会话引擎（原 `rp-core`），`playstation::proto` 是线上协议（原 `rp-proto`），`playstation::psn` 是账号和公网（原 `rp-psn`）。App 只依赖这一个包。
  - `moonlight`：GameStream（Moonlight 讲的协议），同样实现 `session` 的接口，不依赖任何 PlayStation 的包。按协议自己写的，不含 Moonlight 的代码。
  - `net`、`media`、`audio` 两边共用。
- **合并成了一个 crate（2026-12-16）：** 三个 crate 并成 `crates/playstation` 一个，`proto` 和 `psn` 是它的模块（`src/proto`、`src/psn`），测试数据在 `testdata/` 和 `tests/fixtures/`。代价：ADR-2 的无 IO 边界不再由编译器守着，变成约定：`proto` 里不开 socket、不起线程、不读时钟，也不引用引擎；`psn` 不引用引擎和 `proto`。改 `proto` 里一行也要重编整个 crate。
- **各协议自己管的：** 怎么发现、配对、启动一条串流，差别太大，不抽象。每个协议给 App 一个启动函数，返回 `Arc<dyn Stream>`。
- **已知不纯的地方：** `session::feedback` 里还留着 Remote Play 的两个载荷解析函数（`Rumble::parse`、`TriggerEffects::parse`）和把触觉音频转成震动的 `HapticsRumble`；`SessionEvent::PasscodeNeeded`、`SessionError::RemotePlayOff` 是 PlayStation 才有的。等 GameStream 的串流写出来，再按它实际需要的样子调整。
- **谁依赖什么：** `app`、`ffi`、`cli`、`bench` 都只通过 `playstation` 用 PlayStation 的东西。原来的 `mic`（麦克风的 Opus 编码器）也并进来了，是 `playstation::MicEncoder`；它用的 libopus 和 `audio` 解码游戏声音用的是同一份。

### ADR-3 热路径上不用异步运行时
- **决策：** 媒体和输入路径使用专用的操作系统线程加 SPSC 环形缓冲区。控制面（注册（registration）HTTP、会话握手（handshake）、以后的 PSN 打洞）如果划算，可以用一个小型异步运行时；这一点等 `net` 扩展时再定。
- **原因：** 异步执行器会在我们以微秒计的地方引入调度抖动（jitter）和唤醒延迟，而且无法为单个任务设置实时线程优先级。

### ADR-4 平台层在编译期选定，零拷贝由结构保证
- **决策：** 定义 trait `VideoSink`（提交访问单元、设置送显（present）策略、报告时间戳）、`AudioOut` 和 `Input`。每个平台把 `VideoSink` 实现为解码器和送显器合一的对象，帧永远不离开它。在 Android 上，这个对象是通过 `releaseOutputBuffer` 直接渲染到 Surface 的 MediaCodec。在 Apple 上是 VideoToolbox → `CVPixelBuffer` → 通过 IOSurface 得到的 Metal 纹理（texture）。在 Windows 上是 D3D11VA → 共享纹理。在 Linux 上是 VAAPI 或 Vulkan Video → DMA-BUF → Vulkan。
- **Android 低延迟：** API 30+ 使用 `KEY_LOW_LATENCY` 格式键，更低版本使用厂商私有键。
- **软件兜底：** FFmpeg 或 openh264 解码器输出 CPU 帧，只上传一次。这仅作为调试和恢复路径。

### ADR-5 加密使用经过审计的 Rust crate
- **决策：** **secp256k1** 上的 ECDH、AES 密钥流 + GMAC，以及注册用的 HMAC/SHA，全部来自 RustCrypto crate。注册密钥表作为数据保存。

### ADR-7 编解码器、位深和 HDR 从第一天起就进入接口
- 协议有 `H264`、`H265` 和 `H265_HDR` 三种编解码器。`VideoSink` 现在就携带编解码器、位深和色彩元数据：8 位 NV12 或 10 位 P010，BT.709 或 BT.2020 PQ。各后端：`CAMetalLayer` 上的 EDR、Windows 上的 HDR10 交换链、Android 上的 HDR `SurfaceView`。以后再加就意味着要改每个后端的像素格式。

### ADR-8 移动平台约束
- **iOS/iPadOS：**
  - 本地网络：Info.plist 中的 `NSLocalNetworkUsageDescription`，外加广播发现所需的 `com.apple.developer.networking.multicast` entitlement（需 Apple 批准）。如果 entitlement 被拒，退回到手动输入 IP。
  - 进入后台：会杀掉 socket 和 VideoToolbox 会话，所以引擎要处理 `suspend` 和 `resume`，并用一个关键帧快速重连。
- **Android：** 串流（stream）期间持有 `WIFI_MODE_FULL_LOW_LATENCY` WifiLock，会话使用前台服务，发现时持有组播锁。

### ADR-6 延迟是一项被测试的属性
- **决策：** 由 `bench` 测试工具把录制的会话按 rx → 前向纠错（FEC）→ 解码 → 送显的流程回放。CI 以确定性的分阶段计数器（内存分配、拷贝、队列深度、丢帧数）作为门禁，这样在共享 runner 上不会时好时坏。墙钟 p50/p99 数据来自专用机器，回退超过 10% 会阻止发布。
- **状态（串流 PR 6，2026-12）：** 第一阶段已完成。`bench count` 把一份录制（recording）（`rp play --record`，只含解密后的媒体，绝不含密钥）通过 `MediaRx`（rx → FEC → 组装、关键帧请求和损坏请求）回放，CI 以一份带种子的合成录制对照黄金计数器做门禁，并对 `av` 和 `poll` 做零分配检查。尚未完成：解码和送显（`bench decode`）、队列深度，以及专用机器上的墙钟数据。见 `docs/stream-design.md` §8 和 §17。

## 4. 平台矩阵

| | macOS | iPadOS | Android | Windows | Linux |
|---|---|---|---|---|---|
| UI | SwiftUI | SwiftUI（共享） | Compose | 以后 | 以后 |
| 解码 | VideoToolbox | VideoToolbox | MediaCodec（API 30+ 用 `KEY_LOW_LATENCY`） | D3D11VA | VAAPI · Vulkan Video · NVDEC |
| 送显 | Metal（`CAMetalLayer`，2 个绘制缓冲区（drawable），VRR） | Metal（ProMotion 120 Hz） | MediaCodec → Surface | D3D11 flip-model | Vulkan |
| 音频 | AudioUnit | AudioUnit | AAudio（低延迟模式） | WASAPI | PipeWire |
| 手柄 | GameController | GameController | InputDevice | SDL3 | SDL3 |
| 分发方式 | 直接分发 / 公证 | TestFlight → 见 ADR-5 | Play / APK | 直接分发 | Flatpak |

## 5. 构建顺序
1. `proto`：发现 ✅ → 拆分为无 IO → 注册 → 会话握手 → Takion → FEC。
2. `cli stream --dump out.h265`：第一个端到端里程碑，无 UI，原始视频写入磁盘。
3. `media`（macOS）：在一个裸窗口里跑 VideoToolbox → Metal。拿到第一批延迟数据。
4. `ffi` + SwiftUI 外壳层，同时得到 Mac 和 iPad 版本。
5. Android：MediaCodec + Compose。
6. Windows 和 Linux 外壳层。
