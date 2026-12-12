# 后续功能：延迟测试、连接检查、HDR、放大（upscaling）、画中画

状态：已商定的计划，2026-11-26。功能开发在 rp-core（c88ac52）和 rp-media 的 ProMotion 送显（presentation）重构完成后开始，第一项是延迟测试（它依赖上屏时间的修复）。目标平台为 `docs/architecture.md` §4 中的所有平台（macOS、iPadOS、Android、Windows、Linux）。

**五项功能的共同规则：** 测量和决策放在共享的 Rust 代码（`rp-core` / `rp-proto`）中，通过 `rp-ffi` 到达各平台 UI。只有与显示相关的工作按平台分别实现。每个平台在启动时以及显示设备变化时报告一次其显示能力：

```
DisplayCaps { hdr10: bool, edr_headroom: f32, upscaler: None | MetalFx | Fsr1, pip: None | Native | TopmostWindow }
```

引擎（engine）根据 `DisplayCaps` 和连接检查结果选择编解码器、分辨率和功能。UI 用通俗的语言显示结果。

标为 **[docs]** 的事实于 2026-11-26 在官方文档中读到（来源列在文末）。标为 **[verify]** 的事实来自记忆或二手来源，在据此开发前需要核实。

---

## 开发顺序

| # | 功能 | 为何排在这里 |
|---|---|---|
| 1 | 延迟测试 | 成本最低，因为计数器已经存在。它也是 2–4 项的测量工具。 |
| 2 | 连接检查 | 补上一个真实的缺口：MTU 硬编码为 1454，RTT 从未测量。它还负责选择码率。 |
| 3 | HDR | 引擎已能解码 10-bit PQ。主要是显示设置加能力检测。 |
| 4 | 放大 | 必须先证明其 GPU 耗时低于约 1 ms（用 #1 测量），才能默认开启发布。 |
| 5 | 画中画 | 在 Apple 平台上需要第二条送显路径。各平台工作量最大的一项。 |

---

## 1. 延迟测试

**用户看到的：** 所有地方都显示同一个数字和同一个标签：**“串流延迟（不含主机和手柄）：9 ms”**，点击后显示分项：网络、接收 + 解码、显示。当报告上屏时间的帧太少时（`frames_on_glass / frames_presented` < 0.9），显示“n/a”。按主机和按 App 版本保存的历史记录可以看出某次更新是否让情况变差。

**共享部分（rp-core）：**
- **新工作：** `SinkStats` 只保存 last/sum/max，因此计算百分位需要一个预分配的逐帧环形缓冲区（例如 1024 条各阶段时间戳），按 ADR-3 在热路径上无锁写入，在热路径之外汇总为 p50/p95。把它作为一项单独的任务来估算工作量。
- 得分 = RTT/2 +（首包到达 → 解码完成）+（解码完成 → 上屏）。这几项互不重叠：到达→解码完成已包含组装和提交，解码完成→上屏已包含送显。不要再单独加上组装或送显项。
- RTT 来自连接检查（#2），每个会话测一次。显示为“开始时测得”，而不是实时值。
- 不计入并在 UI 中说明的部分：主机端采集和编码（可能是最大的一项）以及手柄→主机的输入路径。客户端看不到这两者。
- 按主机和按构建版本保存结果，形成回归历史（支持 ADR-6）。

**各平台如何读取“上屏”时间：**

| 平台 | 来源 |
|---|---|
| macOS / iPadOS | `MTLDrawable.addPresentedHandler` → `presentedTime`（已接入）。**未解决的 bug：** 它在很长时间内读数为 0.0 ms；见下方 `rp play` 实测结果。修复前不要信任该得分。 |
| Android | `MediaCodec.OnFrameRenderedListener`（每帧的渲染时间戳）**[verify]** |
| Windows | flip 模型交换链上的 DXGI `GetFrameStatistics` **[verify]** |
| Linux | `VK_KHR_present_wait` / present-id，或在可用时使用 `VK_GOOGLE_display_timing` **[verify]** |

**导致暂不能信任它的实测结果（实时 `rp play`，MacBook 120 Hz ProMotion，窗口全程在前台）：** 第 3–11 秒，上屏读数为 0.0 ms，送显 60 fps。第 12–15 秒，上屏读数约 35 ms，每秒有 26–33 帧因 `no-drawable` 被丢弃。负责人：rp-media（c7）。

**975932c 上的实时 A/B（6d，2026-11-26，每种设置 30 s）：** 使用 2 个绘制缓冲区（drawable）时，约 5% 的帧因 no-drawable 被丢弃，上屏时间在 3 到 19 ms 之间波动。使用 3 个绘制缓冲区时，第一秒之后 0 丢帧，但上屏时间稳定在约 20–22 ms。rp-media 正在进行的重构使用 CAMetalDisplayLink，配合只保留最新帧的信箱（mailbox）和 2 个绘制缓冲区。

**可选的真正端到端检查（手动，仅记录在文档中）：** 用手机以 240 fps 拍摄手柄和屏幕（从屏幕到屏幕，与 Sony 官方 App 使用同一游戏和同一场景）。

---

## 2. 连接检查

**用户看到的：** 连接过程中（也可以通过一个按钮再次触发，此时会运行一个短会话）进行约 3 秒的检查，然后给出结论和一条修复建议：“很好——有线，2 ms”，或“Wi-Fi 繁忙：请靠近路由器或使用 5 GHz。”检查结果会自动设置分辨率和码率。

**放在哪里：** 主机在会话建立过程*之中*运行这项网络测试，位于 ctrl 连接之后、串流 Takion 之前（`docs/protocol/session.md`）。就在那里实现。脱离会话的独立检查是否可行尚未验证 **[verify]**。

**共享部分（rp-proto + rp-net + rp-core），基于主机的网络测试：**
- 在 **端口 9297** 上建立一条单独的 Takion 连接，protocol_version 7，不加密，设置 DF 位。顺序：协议请求（version 9）、BIG/BANG、开启回显命令，然后 **10 次 ping**（带随机 32 位标签的原始 AV 格式包；pong 必须回显该标签；每次超时 1000 ms）。RTT = 成功 pong 的平均值。
- **入向 MTU：** 在 576 到 1454 之间二分查找，从 1454 开始，每步尝试 3 次。每步超时 = clamp(rtt × 5, 5–500 ms)。
- **出向 MTU：** 先进行 `CLIENT_MTU_COMMAND` 握手，然后对填充后的包做同样的二分查找（大小减去 IPv4 和 UDP 的 28 B）。
- **rp-net 中的新工作：** 只有真正设置了不分片位，MTU 查找才有效，这需要各平台的 socket 选项（Apple 上为 `IP_DONTFRAG`，Linux/Android 上为 `IP_MTU_DISCOVER`=`IP_PMTUDISC_DO`，Windows 上为 `IP_DONTFRAGMENT`）**[verify]**。没有该选项时，跳过 MTU 查找，保持 1454。
- 把测得的 `rtt` 和 `mtu` 填入串流请求的 `network` JSON（`stream.rs` 目前发送默认值 1454）。官方客户端如何填写这些字段尚未核实 **[verify]**。
- **网络测试不测量的内容：** 带宽和丢包。不单独做带宽探测，而是观察真实串流的前 5 s：接收/丢失计数器已经在为拥塞报告提供数据（`takion.rs` `congestion_report`）。用包到达时间的离散程度测量抖动。如果丢包超过 2%，以低一档的设置重启会话（2160→1440→1080→720），约耗时 4 s。**每个会话最多自动重启一次**，并把第一次关键帧（IDR）突发排除在 5 s 窗口之外，这样起始阶段的突发流量不会导致反复重启。阈值需在真实网络上调整。
- 结论规则把 RTT、丢包、抖动和链路类型映射为 很好 / 一般 / 差，并挑选一条最有用的修复建议。

**各平台获取链路类型（Wi-Fi 还是以太网）以生成建议文字：**

| 平台 | API |
|---|---|
| macOS / iPadOS | `NWPathMonitor`，`usesInterfaceType(.wifi / .wiredEthernet)` **[verify]** |
| Android | `ConnectivityManager` → `NetworkCapabilities.TRANSPORT_WIFI / TRANSPORT_ETHERNET` **[verify]** |
| Windows / Linux | 以后随这些平台的外壳层（shell）一起实现 |

---

## 3. HDR

**用户看到的：** HDR 游戏在 HDR 屏幕上显示正确。串流为 SDR 时，屏幕其余部分不发生变化。

**共享部分（rp-core）：**
- 只有当 `DisplayCaps.hdr10` 为 true 时才向主机请求 `H265Hdr`。否则请求 H.265 SDR。
- 编解码器在会话开始时确定。如果窗口移到 HDR 支持不同的屏幕上，提供一键“以 HDR / SDR 重启”，而不是悄悄重启。
- v1：任何平台都不做我们自己的着色器（shader）色调映射。Apple 使用系统的色调映射（通过 `CAEDRMetadata`，代码中已有）。Android 直通给显示器。Windows 和 Linux 直通 PQ，在亮度较低的面板上高光可能被截断。v2 加入我们自己的 PQ 色调映射，按报告的峰值亮度缩放，先从 Windows（`GetDesc1`）开始，Microsoft 在该平台上推荐这种做法而非 `SetHDRMetaData`。

**各平台：**

| 平台 | 检测 HDR | 输出 |
|---|---|---|
| macOS | `NSScreen.maximumPotentialExtendedDynamicRangeColorComponentValue > 1.0` 表示可以使用 EDR；响应 `didChangeScreenParametersNotification` **[docs]** | **当前代码**（`crates/rp-media/src/apple/present.rs:233-282`）：`RGBA16Float` + `kCGColorSpaceITUR_2100_PQ`，并在 PQ 编码的内容上设置 HDR10 `CAEDRMetadata`。Apple 的 `edrMetadata` 页面说该元数据需要浮点格式**和线性色彩空间**；Apple 自己在 `CAEDRMetadata.h` 中的注释（代码中有引用）涵盖了 PQ 归一化的内容。**需要决定（rp-media）：** 保留系统色调映射（据 Apple 所说会多一道处理和额外延迟 **[docs]**），还是去掉元数据直通 PQ。用延迟测试分别测量两者。**只在串流为 HDR 时**设置 `wantsExtendedDynamicRangeContent` **[docs]**。 |
| iPadOS | `UIScreen.potentialEDRHeadroom > 1.0`（iPadOS 16+）**[docs]** | 图层设置相同。 |
| Android | `Display.getHdrCapabilities().supportedHdrTypes` 包含 HDR10（API 24+；可能在 API 34 中被弃用，改用 `Display.Mode.getSupportedHdrTypes()` **[verify]**）。HDR10 **不保证**支持；从 Android 13 起只强制要求 HLG10 **[docs]**。 | 保持 MediaCodec → **SurfaceView**（`TextureView` 在 API 33+ 上会色调映射到 SDR）**[docs]**。主机的 HEVC SEI 应携带元数据；如果没有，设置 `KEY_COLOR_TRANSFER`=ST2084、`KEY_COLOR_STANDARD`=BT2020 和 `KEY_HDR_STATIC_INFO` **[docs]**。 |
| Windows | `IDXGIOutput6::GetDesc1().ColorSpace == G2084_P2020`。选择与窗口重叠面积最大的输出，并每帧调用 `IDXGIFactory1::IsCurrent` **[docs]**。 | flip 模型交换链，`R10G10B10A2_UNORM`，`SetColorSpace1(RGB_FULL_G2084_NONE_P2020)`。**不要**使用 `SetHDRMetaData`（Microsoft：不保证能到达显示器）；改为色调映射到 `GetDesc1` 的亮度范围。把 SDR UI 缩放到 SDR 白电平 **[docs]**。 |
| Linux | Wayland 合成器（compositor）暴露 `wp_color_manager_v1`（staging 阶段协议；wayland.app 列出 KWin、Mutter 和 Hyprland 支持，Sway 和 Weston 不支持；其显示的版本号需要核实）**[docs/verify]** | Vulkan 交换链 `VK_COLOR_SPACE_HDR10_ST2084_EXT` + 可选的 `VK_EXT_hdr_metadata`。X11：仅 SDR **[verify，二手来源]**。 |

---

## 4. 放大

**用户看到的：** 1080p 串流铺满 Retina 或 4K 屏幕时画面更清晰。设置中的开关只在测得开销很低的设备上自动开启。

**共享部分（rp-core）：** 只在以下条件全部满足时启用：输出像素尺寸至少为串流尺寸的 1.25 倍，`DisplayCaps.upscaler` 不为 None，串流为 SDR，并且放大处理在该设备上的 **GPU 耗时** p95 低于 1 ms，且解码完成→上屏时间没有上升。GPU 耗时在 Apple 上用 `MTLCommandBuffer.gpuStartTime/gpuEndTime` 测量，在 D3D11 和 Vulkan 上用时间戳查询测量。延迟测试的 CPU 时间戳反映不出 GPU 开销。v1 不支持 HDR：MetalFX 文档只提到有一个 `hdr` 处理模式，再无更多说明；FSR 1 需要经过色调映射、近似 gamma 编码的输入 **[docs]**。

**各平台：**

| 平台 | 放大器 | 备注 |
|---|---|---|
| macOS 13+ / iPadOS 16+ | `MTLFXSpatialScaler`；运行时检查 `supportsDevice` **[docs]** | 时域放大需要运动矢量和深度，视频没有这些，所以只用空间放大 **[docs]**。流水线：YUV→RGB 处理渲染到串流尺寸的 **private** RGB 纹理（texture）（感知模式需要 gamma 编码的 0–1 值，我们的 BT.709 输出正好如此）→ 放大器 → 绘制缓冲区尺寸的 **private** 输出纹理（storageMode 必须为 private）→ 一次绘制到绘制缓冲区 **[docs]**。绘制缓冲区不能直接作为输出（文档未说明，因此按不能处理）。只在尺寸变化时创建放大器；创建开销很大 **[docs]**。 |
| Windows | AMD **FSR 1**（EASU + RCAS），MIT 许可证，单幅图像 RGB 输入，HLSL **[docs]** | 在我们自己的 D3D11 送显处理中运行。通过 `VideoProcessorSetStreamExtension` 调用厂商驱动的超分辨率依赖未公开的 GUID，因此不采用。NVIDIA RTX Video SDK 是以后可选的路线 **[docs]**。 |
| Linux | FSR 1，GLSL/Vulkan 路径 **[docs]** | 在 Vulkan 送显处理中。 |
| Android | **Snapdragon GSR 1，需手动开启（2026-12-06 提议）** | 规格（spec）见 `docs/android-upscaling.md`。仅限 SDR 8-bit，放在“流畅动态”已在使用的 GL 路径中。HDR 仍走 MediaCodec → SurfaceView。默认关闭（Beta），直到同一时钟下的 A/B 证明 GL 路径使解码完成→上屏增加 ≤ 2 ms，且该处理的 GPU p95 保持在 1 ms 以下。最初定为“v1 不支持”：经由 GL/ImageReader 路由有丢失 HDR 的风险，并会增加延迟 **[docs]**。Google 的 Media Enhancement API（surface 输入、surface 输出、端侧 AI）以后可以试验；其延迟、API 级别和设备列表均无文档说明 **[docs]**。 |

---

## 5. 画中画

**用户看到的：** 用户使用其他 App 时（排队等待、过场动画），游戏继续在一个小浮窗中运行。

**共享部分（rp-core）：** 画中画开/关事件。引擎保持会话和音频运行，不暂停任何东西。**需要修改 ADR-8：** 进入后台时挂起会话的规则必须在画中画激活期间设置例外。

**开发 Apple 画中画之前要先测试的风险：**
1. **iPadOS 输入：** 处于后台的 App 可能收不到 GameController 输入（在 macOS 上需要 `GCController.shouldMonitorBackgroundEvents`）**[verify]**。**决定：** iPad 画中画只用于观看。用户回到全屏后恢复输入。
2. **iPadOS Metal：** iOS 会终止在后台发出 Metal 命令的 App。iPad 上画中画激活期间，Metal 送显器必须**停止**，而不是并行运行。只有 sample-buffer 路径负责绘制。

**各平台：**

| 平台 | 方式 | 备注 |
|---|---|---|
| macOS 12+ / iPadOS 15+ | `AVPictureInPictureController` 配合 `ContentSource(sampleBufferDisplayLayer:playbackDelegate:)`。画中画**不能**来自 `CAMetalLayer` **[docs]**。 | 画中画激活期间，输出端（sink）还会把每个解码后的 `CVPixelBuffer`（包装为 `CMSampleBuffer`，`kCMSampleAttachmentKey_DisplayImmediately` = true，无控制时基）交给图层的 `sampleBufferRenderer`（`AVSampleBufferVideoRenderer`，macOS 14 / iPadOS 17；从这两个版本起不建议再用图层的 `enqueue`）**[docs]**。不做第二次解码。代理：`timeRangeForPlayback` 返回无限时长（直播），`requiresLinearPlayback = true`，`isPlaybackPaused` 为 false。iPadOS 需要 Background Modes 中的 “Audio, AirPlay, and Picture in Picture” 能力以及 `.playback` 音频会话 **[docs]**。macOS 没有文档说明需要的 entitlement **[verify]**。画中画窗口既没有 HDR 也没有放大，以它的尺寸来说没有问题。 |
| Android 8+（API 26） | 原生画中画。在 manifest 中设置 `supportsPictureInPicture` + `configChanges`。API 31+ 上用 `setAutoEnterEnabled(true)`，API ≤30 上在 `onUserLeaveHint` 中调用 `enterPictureInPictureMode()`。固定 16:9 比例，`setSeamlessResizeEnabled` **[docs]** | 不要在 `onPause` 中暂停。检查 `FEATURE_PICTURE_IN_PICTURE`；低内存设备没有该功能。画中画窗口无法获得焦点，所以要**测试手柄输入是否仍能到达 App** **[docs/verify]**。画中画中 SurfaceView 很可能可以渲染，但文档未明确说明 **[verify]**。 |
| Windows | 小型无边框 `HWND_TOPMOST` 窗口 **[verify]**。只有外壳层是 WinUI 3 时才用 `AppWindowPresenterKind.CompactOverlay` **[docs]**。 | |
| Linux | X11：通过 SDL3 `SDL_SetWindowAlwaysOnTop` 置顶 **[verify]**。Wayland：尚无已发布的标准置顶或画中画协议（提案：wayland-protocols MR 132 和 MR 369）**[verify]**。提供一个小窗口，并直接说明能否保持置顶取决于桌面环境。 | |

---

## 负责划分

| 工作 | 建议负责方 |
|---|---|
| 网络探测，`network` JSON 字段 | rp-proto（6d） |
| 统计汇总、结论、`DisplayCaps` 逻辑、编解码器选择 | rp-core（6d） |
| Apple 送显器：上屏时间 bug、EDR 开关以及保留/去掉 `CAEDRMetadata` 的决定、MetalFX 处理、GPU 计时、画中画 sample-buffer 输出 | rp-media（c7） |
| 用于百分位的逐帧计时环形缓冲区 | rp-media + rp-core |
| 不分片 socket 选项 | rp-net（c7） |
| FFI 接口：`DisplayCaps` 传入，结论和延迟事件传出 | rp-ffi（a0） |
| Swift UI：结论卡片、延迟数字、HDR 提示、画中画按钮、能力检测 | apps/apple（a0） |
| Android、Windows、Linux 部分 | 等这些平台的外壳层出现后 |

## 已阅读的来源（2026-11-26）
Apple: developer.apple.com/documentation/metalfx (MTLFXSpatialScaler, descriptor, outputTexture); WWDC22 10103 (MetalFX); avkit/avpictureinpicturecontroller/contentsource; avfoundation/avsamplebuffervideorenderer/enqueue; avpictureinpicturesamplebufferplaybackdelegate; avfoundation/configuring-your-app-for-media-playback; quartzcore/cametallayer (wantsExtendedDynamicRangeContent, edrMetadata, framebufferOnly); WWDC22 110565 (EDR); appkit/nsscreen EDR properties; uikit/uiscreen EDR headroom.
Android: developer.android.com/develop/ui/views/picture-in-picture; media/grow/hdr-playback; reference Display and MediaFormat; media/ai-enhancement/surface-mode-lifecycle.
Windows: learn.microsoft.com direct3darticles/high-dynamic-range; IDXGISwapChain4::SetHDRMetaData; ID3D11VideoContext::VideoProcessorSetStreamExtension; Microsoft.UI.Windowing.AppWindowPresenterKind; developer.nvidia.com/rtx-video-sdk.
Linux: wayland.app/protocols/color-management-v1; docs.vulkan.org VK_EXT_hdr_metadata; wiki.libsdl.org SDL3 SDL_SetWindowAlwaysOnTop.
FSR: gpuopen.com/fidelityfx-superresolution; GPUOpen-Effects/FidelityFX-FSR `ffx_fsr1.h`.
