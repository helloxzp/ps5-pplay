# Android 超分辨率

状态：提议中，2026-12-06。已经过 Fable 审阅（采纳了九处修改）和一轮四个角度的清理。它把 `docs/feature-specs.md` §4 里 Android 一行从“v1 不做”改为一个需用户开启、经过测量的放大器（upscaler）。**[docs]** 表示 2026-12-06 在官方资料中读到（列在文末）。**[verify]** 表示在以它为基础做任何东西之前，必须先在设备上核实。

## 决定

- 使用 **Snapdragon Game Super Resolution 1（SGSR 1）**，而不是 FSR 1。它在“流畅动态”（Smoother motion）已经在用的 OpenGL ES 路径里运行。
- 它只用于 8-bit SDR 串流，只在画面放大至少 1.25× 时启用，并且只在 GPU 时间和延迟预算都满足时运行。

为什么不用 FSR 1：

| | FSR 1 | SGSR 1 |
|---|---|---|
| 渲染遍数 | 两遍：先 EASU，再 RCAS（RCAS 不能缩放，所以必须是单独一遍）**[docs]** | 一遍：缩放和锐化一起完成 **[docs]** |
| 着色器 | HLSL 和 Vulkan GLSL，经由 `ffx_a.h`。列出的 API：DX12、DX11、Vulkan。没有文档记载的 GLES 路径 **[docs]** | 仓库里有 `#version 300 es` GLSL 片段着色器 **[docs]** |
| 移动端开销 | 只有桌面数据（1440p 下 0.2 到 0.5 ms）**[docs]** | 在 Snapdragon 上实测：1240×576 → 约 2.4 MP 用时 0.30 到 0.48 ms。双线性为 0.16 到 0.25 ms **[docs]** |
| 许可证 | MIT **[docs]** | BSD 3-clause **[docs]** |
| 状态 | 在 GPUOpen 上已被 FSR 3/4 取代。仓库看起来已冻结 **[docs]** | v1.0.0（2023），旁边还有一个时域的 v2 **[docs]** |

两者都使用 12 抽头的类 Lanczos 核。SGSR 在一遍里完成，在分块（tiled）移动 GPU 上能把额外的帧缓冲写入减半。把这份预算花在 FSR 1 上，对视频没有任何好处。

完全不可用的：FSR 2/3/4、DLSS、SGSR 2 和 Arm ASR。Arm ASR 是时域的，派生自 FSR 2 **[docs]**。它们都需要游戏提供运动矢量和深度，而视频串流两者都没有。

面向用户的名称是“更清晰的画面”（Sharper picture）。不叫“FSR”，也不叫“Snapdragon”。

## 谁能受益

下面是 `fitRows`（`AppSettings.kt:31`）针对各屏幕显示的 16:9 画面所选的串流尺寸。

| 设备 | 画面行数 | 串流 | 缩放倍数 | 放大器是否运行？ |
|---|---|---|---|---|
| 1080p 手机（2400×1080） | 1080 | 1080 | 1.0× | 否 |
| QHD 手机（3200×1440） | 1440 | 1080 | 1.33× | 是 |
| 平板（2560×1600） | 1440 | 1080 | 1.33× | 是 |
| 4K 电视 / SHIELD | 2160 | 1080 | 2.0× | 是，前提是预算满足 |
| 任意手机，“轻量”画质（540） | 1080 | 540 | 2.0× | 是 |

大多数 1080p 手机在良好链路上不会受益。这是正确的，也正是设置 1.25× 门槛的原因。

## 旧规格的顾虑及回应

`feature-specs.md:116` 说经由 GL/ImageReader 走一圈“有丢失 HDR 的风险，并会增加延迟”。

- **HDR：** 本规格不涉及它。HDR 和 10-bit 串流保持在直接的解码器→窗口路径上，与“流畅动态”现在的做法一样（`framegen.rs:34`）。
- **延迟：** 这是真正的代价，要靠测量而不是假设。GL 路径今天已经存在，并且用一次绘制就能“立即”显示一个 60 fps 的帧（`framegen.rs:22`）。在开关默认开启之前，它在“解码完成→上屏”（decoded→glass）上仍须优于或等同于直接路径（见“测量解码完成→上屏”）。

## 管线

`crates/rp-media/src/android/` 中现有的内容：

- **直接路径（默认）：** MediaCodec → SurfaceView 的 `ANativeWindow`。由合成器（compositor）缩放。
- **GL 路径（流畅动态）：**
  - MediaCodec → `AImageReader`（PRIVATE，`GPU_SAMPLED_IMAGE`）→ `samplerExternalOES` → GLES 3.0 绘制到窗口。
  - 窗口缓冲区是**串流尺寸**（`gl.rs:464`），所以放大仍由合成器完成。

GL 路径内新增的部分：

1. **Blit（拷贝）：** 外部纹理 → 串流尺寸的私有 `RGBA8` 纹理。`blit.frag` 已经完成裁剪和驱动的 YUV→RGB。
   - 它是单独一遍，因为 SGSR 在 `sampler2D` 上使用 `textureGather` **[docs]**。在外部采样器上做 gather 不是文档记载的选项。
   - 输出是 0–1 范围内经过伽马编码的 BT.709。SGSR 的 8/255 阈值暗示了这个范围，但仓库没有明说 **[docs, inferred]**。
   - “流畅动态”开启时，`warp.frag` 把生成的帧直接渲染进这张纹理而不是窗口，所以没有额外拷贝。一个真实帧显示两次时不会再 blit 一次。
   - **值得在第 4 步计时：** 一个融合变体。给 SGSR 打补丁，让它用四次 `texture()` 采样读取 `samplerExternalOES` 来代替每次 gather，这样就没有 blit 这一遍。在分块 GPU 上，这每帧能省下一次串流尺寸的写入和读取。哪个测得更快就保留哪个。
2. **SGSR 这一遍：** `RGBA8` 纹理 → **输出尺寸**的窗口后缓冲区。
   - `OperationMode` 1（RGBA）、`EdgeSharpness` 2.0、`EdgeThreshold` 8/255。这些是仓库的移动端默认值 **[docs]**。边缘方向模式保持关闭。
   - 把 `sgsr1_shader_mobile.frag` 连同其许可证头一起纳入仓库（vendor），并删掉它的 `#version` 行。`Program::new` 会在前面加上自己的头（`gl.rs:264`），即 `#version 310 es`。
   - 配上我们自己的顶点着色器。仓库只提供片段着色器 **[docs]**。
3. **输出尺寸：**
   - 原生代码目前拿不到视图尺寸。`surfaceChanged` 是空的（`StreamActivity.kt:407`），而 `Gl.size` 同时决定视口和 `able()`。
   - 先尝试在 `set_buffers_geometry(0, 0, …)`（`gl.rs:209`）之后用 `ANativeWindow_getWidth/Height` 在原生侧读取 surface 尺寸 **[verify：它是否跟随旋转和分屏]**。只有在不行时，才从 `surfaceChanged` 加一个 `McSink::set_output_size(w, h)`。
   - 把 `Gl.size` 拆成 `stream` 和 `output`。
   - 输出端（sink）在 `configure` 时计算缩放倍数（output / stream，取长边）。
   - 放大时，`set_buffers_geometry` 使用输出尺寸。EGL surface 只在该尺寸真正变化时才重建，而不是每次 `surfaceChanged` 都重建。
   - 放大关闭时，缓冲区像现在一样保持串流尺寸。

**能力探测。** SGSR 调用带分量参数的 `textureGather`，这属于 GLES 3.1 核心 **[docs + verify]**。要求 3.1。3.0 + `GL_EXT_texture_gather` 的路线不做：这类设备不太可能满足预算，而且那会多出第二种着色器头需要测试。

探测在后台线程上的 `EGL` pbuffer 上下文中运行，时机是第一次打开设置或第一次开始串流时，绝不在启动时。它做这些事：

- 读取 `GL_VERSION`。低于 3.1 即不启用放大器。
- 检查 `GL_EXT_disjoint_timer_query`。没有它就无法证明预算，所以不启用放大器，除非 `RP_MEDIA_UPSCALE=sgsr` 强制启用。
- 编译并链接 SGSR 程序。失败即不启用放大器，并向 logcat 记录一次（tag `rp-media`）。保留二进制（`glGetProgramBinary`），这样串流时不必再次编译。
- 缓存结果，以 App 版本和系统版本为键（两者任一变化，驱动都可能变化）。预算失败（见“门槛”）写入同一份缓存结果。没有单独的失败存储。

只有探测通过且没有记录过失败，设置里的开关才会显示，串流才会为放大而进入 GL 路径。

**切换路径。** 解码器要么渲染到窗口，要么渲染到 reader，绝不同时两者。输出端仍可以在串流中途切换它：丢弃会话并请求一个关键帧（IDR），就像 `set_frame_generation` 和插帧失败时已经做的那样（`mod.rs:469`、`mod.rs:546`）。

- **串流开始时**，如果“流畅动态”开启，或门槛成立（见下文），就用 GL 路径。
- **当门槛不再成立时**（预算失败，或旋转使缩放倍数降到 1.25× 以下）：
  - “流畅动态”关闭时，以串流尺寸的缓冲区在直接路径上重新打开（一个关键帧）。串流绝不能白白待在 GL 路径上付出它的代价。
  - “流畅动态”开启时，留在 GL 中，以双线性绘制到串流尺寸的缓冲区。

## 门槛

把门槛写成 `rp-media` 里一个与平台无关的纯函数：`fn(probe, format, stream, output, gpu_p95) -> Decision`，并做单元测试。Apple 的 MetalFX 规则（`apple/present.rs:127`）形状相同（SDR、放大、约 1 ms），也应该调用它。Apple 没有实时预算检查，因为它只测量过一次，在 M5 上约 1 ms。`DisplayCaps` 和 `rp-core` 门槛只存在于 `feature-specs.md` 中。以后把函数移过去只是挪一下文件。

只有以下条件全部成立时才运行 SGSR：

- 探测已通过，且对这个输出尺寸没有记录过失败。
- 8-bit SDR BT.709，不超过 1920×1080，与 `fits`（`framegen.rs:111`）的检查相同。
- 输出尺寸 / 串流尺寸在长边上 ≥ 1.25。
- SGSR 这一遍的 GPU 时间 p95 在 360 帧窗口内 < 1.0 ms（60 fps 下约 6 s，所以一次卡顿不会让它失效）。使用现有的 `LatencyHistogram`（`latency.rs:17`，`percentile_us` 在 `:107`），与 Apple 的统计一样。

GPU 时间如何测量：

- `GL_EXT_disjoint_timer_query`，`TIME_ELAPSED_EXT` 只包住 SGSR 的绘制。使用足够多的查询来覆盖在途的绘制（一个真实帧和一个生成帧）。
- 晚一帧读取结果，`GPU_DISJOINT_EXT` 被置位时丢弃该样本 **[docs]**。
- 分块 GPU 可能给出粗粒度时间戳，或每个 FBO 只有一个时间戳 **[docs]**。SGSR 绘制是写入窗口的独立渲染遍（render pass），所以能单独计时。
- 在第一个完整窗口通过之前每帧计时，之后每 8 帧计 1 帧。输出尺寸变化后恢复每帧计时。

把它和插帧的预算分开，这样放大器失败永远不会关掉插帧：

- `interpolate` 用 `glFinish` 给自己的绘制计时，并喂给 `pacer.ran`（`framegen.rs:522`）。生成帧的 SGSR 绘制放在这段计时区间之后。
- `REAL_EARLY`（3 ms，`framegen.rs:78`）现在必须覆盖 blit 加 SGSR。在 4K 输出下重新测量它，必要时按测得的 SGSR p95 调高。
- v1 不做：在 pacer 里建一个按槽位的 GPU 开销账本，带有命名区间（generate、blit、upscale），用来计算 `REAL_EARLY` 而不是写死它。它也会把两套计时机制合并起来。

预算失败会切换路径（见上文），并把失败写进这个输出尺寸的缓存探测结果。下一次串流直接从直接路径开始，不浪费关键帧。开关随后显示“在此屏幕上关闭（太慢）”。

## 测量解码完成→上屏

**默认开启规则（它也是构建第 2 步的停止条件）：**

- 在同一设备、同一串流上并排运行直接路径和带 SGSR 的 GL 路径，解码完成→上屏的 p95 增加 ≤ 2 ms。
- 有人评判过画面。
- 在至少一部手机和一台电视上两项都记录下来之前，开关**默认关闭**，并标为 Beta。

A/B 必须**两条路径用同一个时钟**。EGL 的显示送显时间和 MediaCodec 的渲染回调是不同的事件，所以跨两者做 2 ms 的比较是不可靠的。

- 对 SurfaceView 图层，从 `adb shell dumpsys SurfaceFlinger --latency <layer>` 取得逐图层的送显时间 **[verify：各测试设备上列和单位是否一致]**。
- 把它们与输出端现有的解码完成时间戳（`android/mod.rs:284`，取自 `monotonic_ns()`（`:361`））关联起来。
- 这个脚本是唯一的新工具。
- Android 上的实时上屏统计是另一项改动。GL 路径的帧 ID 环和 `frame_times()`（`gl.rs:162`、`:868`）会喂给现有的 `glass_us_sum`（`lib.rs:315`）。

## 接口

- `McSink` 新增：
  - `set_upscale(bool)`，行为与 `set_frame_generation`（`mod.rs:469`）相同。
  - `upscaler_available() -> bool`，从缓存的探测结果读取。
  - 两者都通过 rp-ffi 暴露。
- `set_output_size(w, h)` 只在 `ANativeWindow_getWidth` 不够用时才存在（见“管线”）。
- `RP_MEDIA_UPSCALE` 在 Android 上新增取值 `sgsr` 和 `off`。它与 Apple 读取 `metalfx` 的是同一个变量（`apple/present.rs:130`）。
- 统计：
  - `upscale: off | sgsr | bilinear-fallback`
  - `upscale_gpu_p95_us`
  - 两者都出现在叠加层那一行和诊断报告中。
- 设置（Kotlin）：
  - “画面”下的一个“更清晰的画面”开关：“当屏幕比串流大时锐化画面。会多耗一点电。”
  - `upscaler_available()` 为 false 时隐藏。

## 许可证

把 SGSR 的 BSD 3-clause 声明加到 `apps/licenses` 和 App 内的许可证列表。

## 构建顺序

1. **前置：** `dumpsys SurfaceFlinger --latency` 关联脚本。在设备上用一次直接路径的基线运行证明它可用。
2. **前置：** 60 fps 下单独的 GL 路径对比直接路径。GL 那一轮，用一个 60 fps 的游戏强制开启“流畅动态”，这样不会生成任何帧（`RP_MEDIA_FRAMEGEN=1`）。如果 GL 路径的 p95 开销超过 2 ms，就到此为止。
3. 输出尺寸（先用 `ANativeWindow_getWidth`）、拆分 `Gl.size`，以及探测。
4. Blit（或融合变体）+ SGSR 以及窗口几何尺寸。用 `RP_MEDIA_UPSCALE=sgsr` 强制开启，并记录 GPU 时间。
5. 共享的门槛函数及其测试、路径切换、失败记录，以及重新测量 `REAL_EARLY`。
6. FFI、统计和设置开关（默认关闭，Beta）。
7. 设备运行，每次都有人评判画面。把数字记录在这里：
   - 4K 下的 SHIELD TV（2×，GPU 时间最差的情况）
   - 一部 QHD 手机或平板
   - 一部“轻量”画质的手机

## 风险

- **SHIELD 的 GPU 在 4K 输出下：**
  - SGSR 开销随输出像素线性增长 **[docs]**。8.3 MP 约为 Qualcomm 测试输出的 3.5×，折算下来在 Adreno 6xx/7xx 上大约 1.0 到 1.7 ms。
  - Tegra X1 更老，而且不是 Adreno。
  - 电视可能达不到预算。那正是门槛在起作用。
  - 4K 输出缓冲区每个还要占约 33 MB。
  - 如果失败，可以尝试的退路是把输出上限设为 1440p，其余交给合成器。
- **非 Adreno GPU（Mali、Tegra）：** 着色器是普通 GLSL，但“为 Adreno 定制” **[docs]**。能否正确渲染，要在每次设备运行时 **[verify]**。
- **合成器叠加层：** 屏幕尺寸的缓冲区可能失去叠加平面（overlay plane）。HWC 的支持因设备而异 **[docs]**。A/B 能发现这一点。
- **电池：** 每帧一次全屏 GL 渲染。在手机上用 `dumpsys batterystats` 测 30 min **[verify]**。

## 负责方

| 工作 | 负责方 |
|---|---|
| 各渲染遍、探测、输出尺寸、GPU 计时、门槛、A/B 脚本（`tools/`） | rp-media 会话 |
| FFI 调用和统计 | rp-ffi 会话 |
| 设置开关、文案、许可证列表 | Android App 负责人 |
| 设备运行、画面评判 | 在设备队列中拿到名额的人 |

## 实现状态（2026-12-06）

第 3 到 6 步已写完。它们能构建，单元测试和 gates 通过。还没有在设备上运行过。第 1、2 步（A/B）和第 7 步（设备运行）在等设备。

- `tools/android-glass/glass.py` 是 A/B 脚本。在串流开始前运行 `adb shell setprop debug.rp.framelog 1`，然后运行 `glass.py --seconds 30`。`debug.rp.upscale=sgsr|off` 强制这一遍。App 拿不到环境变量，所以用这些系统属性代替 `RP_MEDIA_*`。
- 门槛是 `crates/rp-media/src/upscale.rs`，有单元测试。最终没有用 `LatencyHistogram`：它的 1 ms 分桶无法分辨 1 ms 的预算。
- 这一遍在 `crates/rp-media/src/android/gl.rs`（`Upscaler`）中，纳入仓库的着色器在 `android/shaders/sgsr1.frag`。着色器有四处小补丁，列在其文件头中。

目前比上面的规格更简单：

- **没有单独的探测。** 能力检查（GLES 3.1、计时查询、编译 SGSR）在串流打开 GL 路径时运行。只为放大而进入 GL 的串流若检查失败，立即退回直接路径。设置开关始终显示，名为“更清晰的画面（beta）”。
- **失败记录按 App 构建和系统构建区分**（`Build.FINGERPRINT`），而不是按输出尺寸。它保存在 App 偏好设置中。只记住无法运行这一遍或运行超出预算的设备。解码器打不开只会停止该次串流的这一遍。
- **GPU 时间全部读到 0 的窗口算作失败。** 把绘制推迟到 swap 的分块 GPU 会报告约 0 ns，这对开销什么也证明不了 **[verify：在 Adreno 和 Mali 上]**。
- **输出尺寸只读一次，** 在会话打开时从 `ANativeWindow_getWidth/Height` 读取。串流中途的尺寸变化要到下一个会话才会跟随 **[verify：旋转和分屏时]**。
- **`REAL_EARLY` 不变**，仍为 3 ms。在两项功能都开启时于 4K 下重新测量。
- **未完成：** 融合的单遍变体，以及把 Apple 的 MetalFX 规则迁到共享门槛上。

## 参考资料（2026-12-06 阅读）

- FSR 1：
  - gpuopen.com/fidelityfx-superresolution
  - github.com/GPUOpen-Effects/FidelityFX-FSR（README、`ffx-fsr/ffx_fsr1.h`，部分阅读）
- SGSR：
  - github.com/SnapdragonStudios/snapdragon-gsr，现为 github.com/SnapdragonGameStudios/snapdragon-gsr（README、`sgsr/v1` README、`sgsr/v1/include/glsl/sgsr1_shader_mobile.frag`）
- Arm ASR：github.com/arm/accuracy-super-resolution
- Android：
  - developer.android.com 参考文档 SurfaceTexture 和 ImageReader
  - ndk 参考文档 a-hardware-buffer
  - source.android.com graphics 下的 arch-tv、arch-sv-glsv 和 hwc
- Khronos：
  - EXT_disjoint_timer_query
  - VK_ANDROID_external_memory_android_hardware_buffer
  - vkCmdWriteTimestamp
- 未查到：
  - Qualcomm 开发者页面
  - SurfaceTexture 和 ImageReader 各方法的 API 级别
  - HWC 是否会缩放较小的 SurfaceView 缓冲区（文档没说）
- context7 不可用（未登录）。
