# Windows 客户端：计划

状态：计划，2026-11-29。已搁置：这里没人有一台和 PS5 在同一网络上的 Windows PC。下面的内容都没有在 Windows 硬件上运行过。

## 目标

一个和 Mac 版一样好的 Windows App，外加在 PC 的 GPU 上做帧生成（30 fps 的游戏以 60 显示）。与其他所有平台一样，用延迟测试（`docs/feature-specs.md`）来评判。

## 已有的部分

- 视频：`crates/rp-media/src/windows/`（Media Foundation 解码器 MFT → D3D11 纹理 → 我们自己的 flip-model 交换链，带可等待对象，最大帧延迟 1）。设计见 `docs/windows-video-backend.md`，由 c3940b8 接入。从未在 Windows 上运行过。
- 音频：`rp-audio` 通过 cpal 播放，cpal 在 Windows 上使用 WASAPI。
- 帧节奏控制和重复帧检测，所有平台共用：`rp-media/src/pace.rs`、`dedup.rs`。只有帧插值器是 Apple 专用的（`apple/framegen.rs`，VideoToolbox）。
- 缺少：App、手柄输入、Windows 上的 `rp play`（目前仅支持 macOS，`rp-cli/src/play_cmd.rs`），以及 Windows 帧插值器。

## 决定（已对照文档核实，2026-11-29）

- **不走 Windows 上跑 Android 的路线。** Microsoft 已于 2025-03-05 从商店下架 Windows Subsystem for Android，且不再提供支持。
- **游戏使用独立窗口**，与 Mac 上一样，使用 rp-media 的 HWND flip-model 交换链。不要把视频放进 WinUI `SwapChainPanel`。那需要一个合成交换链，必须是带 `DXGI_SCALING_STRETCH` 的 `FLIP_SEQUENTIAL`（[CreateSwapChainForComposition](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgifactory2-createswapchainforcomposition)），而文档没有说撕裂式送显（tearing present）在那里是否可用。
- **帧生成：**
  - **NVIDIA，优先：** NVIDIA Optical Flow SDK FRUC（`NvFRUC.dll`）。它在两帧普通的 NV12/ARGB 帧之间插值，不需要游戏的运动矢量。它接受 D3D11 纹理或 CUDA，需要 Turing（RTX 20）或更新的显卡，驱动 511.65 或更高（[FRUC 指南](https://docs.nvidia.com/video-technologies/optical-flow-sdk/nvfruc-programming-guide/index.html)）。它接在 `framegen.rs` 中 VideoToolbox 所在的位置，遵循同样的节奏规则：只在游戏渲染 30 时启用，绝不跨越切镜，恢复 HUD。
  - **不可用：** FSR 3/4 帧生成，它依赖游戏的运动矢量和超分辨率器的内部表面（[GPUOpen](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/super-resolution-interpolation/)），以及 DLSS FG（未核实；假定相同）。
  - **零代码基线：** 在我们的窗口上使用驱动或应用的帧生成：NVIDIA Smooth Motion（RTX 40 及更新）、AMD AFMF 2（RX 6000 需要独占全屏，RX 7000 也支持无边框）、Lossless Scaling（窗口化和无边框）。用延迟测试测量这些，作为要超越的标准。
  - **以后：** 我们自己的 D3D11 计算着色器插值器，用于 AMD 和 Intel。
- **手柄：** GameInput（Microsoft 当前的 API，NuGet `Microsoft.GameInput`）。DualSense 自适应扳机和灯条只能通过 Microsoft 的 `DualSenseHelper.h`，它以 USB 格式发送原始输出报告。蓝牙需要我们自己的 HID 报告（我们已经为 Mac 构建过）。
- **游戏库窗口，未定：**
  - **纯 Rust：** 单一语言，但大部分 UI 要手工构建。
  - **C# 的 WinUI 3：** 原生 Windows 外观。绑定生成器 `uniffi-bindgen-cs` v0.12 针对 UniFFI 0.32，但 `rp-ffi` 固定在 0.33（[发布页](https://github.com/NordSecurity/uniffi-bindgen-cs/releases)），所以要等一个新版本或调整版本固定。
  - **Slint：** 一个 Rust UI 工具包；光泽背景着色器需要变通办法。
  
  在第 3 阶段开始时决定。

## 阶段

0. **没有 Windows 硬件（现在就可以开始）。**
   - 在 Mac 上用 `cargo xwin check --target x86_64-pc-windows-msvc -p rp-media -p rp-audio` 做交叉检查。
   - 添加一个 GitHub Actions `windows-latest` 任务，运行 `cargo test -p rp-media`（仅单元测试；那里没有 GPU）。
   - 完成标准：Windows 代码不会在无人察觉的情况下损坏。
1. **在云 GPU 虚拟机上跑解码器**（带 NVIDIA GPU 的 AWS 或 Azure Windows 实例，使用录制的串流片段，不需要 PS5）。
   - 运行 `windows-video-backend.md` 中 PR 1 的滞留帧测试：在 H.264 和 HEVC 上，访问单元 n 的输出在提交 n+1 之前到达。
   - 记录每帧解码毫秒数和软件解码次数。
   - 完成标准：MFT 是一进一出，否则改用 FFmpeg d3d11va 后备方案。
2. **Windows 上的 `rp play`（需要一台和 PS5 在同一网络上的 PC）。**
   - 通过 `MfSink::with_hwnd` 送显，通过 GameInput 输入，通过 cpal 输出音频。
   - 完成标准：延迟测试显示从解码完成到上屏的时间在预算内，30 s 内 0 丢帧，手持手柄可用，震动可用。
3. **帧生成。**
   - NvFRUC 置于现有 `pace.rs` 规则之后，像 Mac 上一样带 `RP_MEDIA_FRAMEGEN` 开关。
   - 发布 DLL 之前检查 SDK 许可证中的再分发条款。
   - 完成标准：30 fps 的游戏以 60 显示，测量增加的延迟，且低于 Smooth Motion 和 AFMF 基线。
4. **App。** 带有 Mac 版各界面和背景的游戏库窗口（`Gloss.swift` 的 HLSL 移植）、串流窗口、PSN 登录和配对。
5. **打磨。** HDR（后端文档中的 PR 4）、FSR 1 放大（PR 6），以及用于非 NVIDIA GPU 的自研计算插值器。

## 未决问题

- NvFRUC 许可证：我们能否随 App 一起分发 `NvFRUC.dll`？
- 在 Windows 11 合成器下、无边框窗口中，`DXGI_PRESENT_ALLOW_TEARING` 在我们的 HWND 交换链上表现是否正常？在第 2 阶段测量。
- 原版 Windows 上缺少 HEVC 扩展的情况有多常见？后端文档中的探测会报告这一点。
