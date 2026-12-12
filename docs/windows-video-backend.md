# rp-media 的 Windows 视频后端：方案

状态：方案，2026-11-26。只读调研；未改动仓库中的任何文件。
范围：`crates/rp-media` 中的 Windows `VideoSink`（解码 + 送显），对应 `crates/rp-media/src/apple/`。

**最大风险：** Media Foundation 的一进一出低延迟（low-latency）行为尚未证实。文档承诺在设置 `CODECAPI_AVLowLatencyMode` 时"one input sample shall produce one output sample"（一个输入样本产生一个输出样本），但还没有人用我们的串流在这个解码器上测量过。如果 MFT 扣住帧，本设计的整套延迟论证就不成立。PR 1 的扣帧测试（在 H.264 和 HEVC 上，AU n 的输出在提交 AU n+1 之前就可取得）会在任何送显工作开始之前给出结论。如果测试失败，退路是在我们自己的 D3D11 设备上使用 FFmpeg d3d11va（第 2c 节）；直接使用 `ID3D11VideoDecoder` 是最后手段（第 2b 节）。

标记：**[docs]** = 今天在所引用的官方页面或 crate 的源码/文档中读到。**[src]** = 在本地 cargo registry 中的 crate 源码里读到。**[verify]** = 未在官方来源中确认；在此基础上构建前需核实。

---

## 0. 概要（TL;DR）

**解码**使用系统自带的 Media Foundation 解码器 MFT（H.264 用 `CLSID_CMSH264DecoderMFT`，HEVC 通过 `MFTEnumEx`）。在解码线程上同步驱动它（`ProcessInput`/`ProcessOutput`），通过 `IMFDXGIDeviceManager` 交给它一个 D3D11 设备，并设置 `CODECAPI_AVLowLatencyMode`。解码后的帧以 `IMFSample` 返回，其缓冲区是一个 `IMFDXGIBuffer`。该缓冲区给出一个 `ID3D11Texture2D`（NV12 或 P010）和一个数组切片（array-slice）索引。不需要任何 CPU 拷贝。如果某个样本的缓冲区*不是* `IMFDXGIBuffer`，说明 MFT 静默回退到了软件解码；我们对其计数（`software_decode_samples`），而不是把它隐藏起来。D3D11 设备在拥有窗口所在输出的那个显卡适配器上创建。

**送显**在我们自己的、挂在 HWND 上的 D3D11 翻转模型（flip-model）交换链上进行：
- `FLIP_DISCARD`，2 个缓冲区，`FRAME_LATENCY_WAITABLE_OBJECT` 配合 `SetMaximumFrameLatency(1)`。
- 默认：在支持的地方使用 `ALLOW_TEARING` 配合 `Present(0, DXGI_PRESENT_ALLOW_TEARING)`。撕裂（tearing）是交换链的能力，不是 VRR；显示器是否支持 VRR 是另一回事。"平滑"选项改用 `Present(1, 0)`。
- `Present` 之前总是先等待帧延迟可等待对象，因为设备锁与解码共享，一个被阻塞的 `Present` 会让解码停顿。
- 一个 HLSL 渲染遍（pass）直接在解码器的纹理上，从两个 SRV（R8/R8G8 或 R16/R16G16）把 YUV 转换为 RGB，并裁剪到显示区域（例如编码的 1088 行中可见的 1080 行）。SRV 按 (texture, slice) 缓存。

**HDR：** P010 → `R10G10B10A2_UNORM` + `SetColorSpace1(RGB_FULL_G2084_NONE_P2020)`。这是 PQ 直通：只做矩阵变换，不做 EOTF 计算。

**暂不做：**
- wgpu。它没有 D3D11 后端，而且它的导入路径是 HAL 层的 unsafe 胶水代码。
- D3D12。工作量更大，并且根据文档说不出能带来什么延迟收益。
- 直接使用 `ID3D11VideoDecoder`。仅作为最后手段：我们得自己写 HEVC slice/DPB 解析器。
- FFmpeg d3d11va。不是主路径，但如果 MFT 扣住帧或不存在，它就是退路：在*我们自己的* D3D11 设备上运行 FFmpeg 的 d3d11va 解码器，以 LGPL 构建并动态链接。

---

## 1. 后端必须满足的约束（来自仓库）

- `crates/rp-media/src/lib.rs:158-196` `VideoSink`：
  - `configure(codec, header) -> VideoFormat`
  - `submit(au, frame_index, is_idr, arrival)`
  - `request_idr()`、`stats()`、`set_presenting(on)`
- `SinkStats`（`lib.rs:203-269`）统计拷贝次数（`frame_copies`，"0 by construction"，按设计为 0）、按原因统计丢帧（`dropped_superseded`、`dropped_no_drawable`，……），以及 到达→解码完成→送显→上屏 各阶段耗时。
- Apple 端的结构（`crates/rp-media/src/apple/mod.rs:1-49`）：
  1. 提交时把 AU 拷贝一次到池化的输入缓冲区。
  2. 硬件解码异步运行。
  3. 输出回调在有空闲绘制缓冲区（drawable）时立即送显；否则把该帧暂存，最新的帧胜出。
  4. 送显完成处理器（presented-handler）绘制暂存的帧。
  5. `window.rs` 是给 CLI 和示例用的简易窗口；真正的 App 只交出表面（surface）。
- `docs/architecture.md`：
  - ADR-4 写着"On Windows it is D3D11VA → a shared texture"；§4 矩阵写着"D3D11VA / D3D11 flip-model"。
  - ADR-4 只把 FFmpeg/openh264 保留为*软件*调试回退。
  - 热路径规则：不分配内存、不加锁、不打日志；Windows 上使用 MMCSS。
- `docs/feature-specs.md`：
  - Windows 的 HDR 行：`GetDesc1`、`IsCurrent`、R10G10B10A2 + G2084，不用 `SetHDRMetaData`。
  - Windows 上的延迟测试："DXGI `GetFrameStatistics` [verify]"。
  - FSR 1 在"our own D3D11 present pass"（我们自己的 D3D11 送显渲染遍）中运行。

本方案沿用这些决定。它把"D3D11VA"细化为"MF 解码器 MFT，其底层使用 D3D11 视频解码"。第 2b 节解释为什么我们不自己驱动 `ID3D11VideoDecoder`。

---

## 2. 解码方案

### 2a. Media Foundation 解码器 MFT + D3D11（推荐）

事实 **[docs]**：

- **输入格式。** H.265 MFT 的输入是 `MFVideoFormat_HEVC`："H.265 bitstream with start codes … It assumes one frame per sample"。"Input data must conform to Annex B … The data must include the start codes"（[HEVC MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/h-265---hevc-video-decoder)）。H.264 相同，用 `MFVideoFormat_H264`（[H.264 MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-decoder)）。
  - 我们的 AU 已经是 Annex-B 格式。与 VideoToolbox 不同，这里**不需要 AVCC 转换**，所以提交只是一次 memcpy，拷进一个回收复用的 `IMFMediaBuffer`。
- **HEVC MFT。**
  - 输出 `MFVideoFormat_NV12` 和 `MFVideoFormat_P010`。
  - Profile：Main、Main Still Picture、Main10。
  - 最大 4096×2304。
  - "supports DX11 and DX12 DXVA, but not DXVA version 2 or DXVA version 1"。
  - "For input media type, the decoder expects the source to set the correct Profile … if the content is going to be 10bit, input media type should specify the profile as Main10."
  - 属性包括 `CODECAPI_AVLowLatencyMode` 和 `MF_SA_MINIMUM_OUTPUT_SAMPLE_COUNT`。
  - 通过 `MFTEnum`/`MFTEnumEx` 创建。
  - DLL：`hevcdecoder.dll`、`hevcdecoder_store.dll`（[HEVC MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/h-265---hevc-video-decoder)）。
- **H.264 MFT。**
  - Baseline/Main/High，"up to level 5.1"。
  - "The maximum guaranteed resolution for DXVA acceleration is 1920 × 1088 pixels; at higher resolutions, decoding is done with DXVA, if it is supported by the underlying hardware, otherwise … software."
  - 有 `CODECAPI_AVLowLatencyMode`（Windows 8+），在这个解码器中它的类型是 `VT_UI4`，不是 `VT_BOOL`。
  - 通过 `CoCreateInstance(CLSID_CMSH264DecoderMFT)` 创建（[H.264 MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-decoder)，[AVLowLatencyMode](https://learn.microsoft.com/en-us/windows/win32/medfound/codecapi-avlowlatencymode)）。
- **低延迟模式。** "one input sample shall produce one output sample"，且没有因重排序而增加的样本延迟（[CODECAPI_AVLowLatencyMode](https://learn.microsoft.com/en-us/windows/win32/medfound/codecapi-avlowlatencymode)）。`MF_LOW_LATENCY` 的 GUID 与之相同，通过 `IMFTransform::GetAttributes` 设置在 MFT 上（[MF_LOW_LATENCY](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-low-latency)）。纸面上这与 VideoToolbox 的 `RealTime` + 一进一出行为一致。它只是有文档说明，并未测量，是本设计中最大的风险。PR 1 会断言这一点（AU n 的输出在提交 AU n+1 之前就可取得），并记录 H.264 和 HEVC 每帧的解码毫秒数。
- **D3D11 对接**（[Supporting D3D11 decoding in MF](https://learn.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation)）：
  - 流水线（即我们）发送带 `IMFDXGIDeviceManager` 的 `MFT_MESSAGE_SET_D3D_MANAGER`。
  - MFT 声明 `MF_SA_D3D11_AWARE`。
  - MFT 分配"a 2D texture array"（一个 2D 纹理数组），带 `D3D11_BIND_DECODER`"and any bind flags set through the `MF_SA_D3D11_BINDFLAGS` attribute in the output stream attributes"（以及通过输出流属性中 `MF_SA_D3D11_BINDFLAGS` 设置的任何绑定标志）。
  - 它用 `MFCreateDXGISurfaceBuffer` 包装每个切片，并设置 `MFT_OUTPUT_STREAM_PROVIDES_SAMPLES`。
  - 文档建议对设备调用 `ID3D10Multithread::SetMultithreadProtected(TRUE)`。
  - 如果找不到硬件配置，MFT 返回 `MF_E_UNSUPPORTED_D3D_TYPE` 并回退到软件解码。
  - **静默软件解码。** 回退也可能是静默的：缓冲区不是 `IMFDXGIBuffer` 的输出样本位于 CPU 内存中。检查每个输出样本，在 `software_decode_samples` 统计项中计数，并在延迟测试中显示出来。MFT 是否也可能在软件解码的同时仍返回 `IMFDXGIBuffer` 样本，是 PR 1 要核实的一项。
- **绑定标志只是提示。** `MF_SA_D3D11_BINDFLAGS` 是一个*提示*："The MFT should attempt to honor the setting … If that is not possible, the MFT can ignore the attribute"（[MF_SA_D3D11_BINDFLAGS](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-sa-d3d11-bindflags)）。
- **取得纹理。** `IMFDXGIBuffer::GetResource`（向表面查询接口，即 `ID3D11Texture2D`）和 `GetSubresourceIndex` 无需拷贝即可给出纹理和切片（[IMFDXGIBuffer](https://learn.microsoft.com/en-us/windows/win32/api/mfobjects/nn-mfobjects-imfdxgibuffer)）。
- **各平面上的着色器视图。**
  - NV12 SRV：亮度 `R8_UNORM`，色度 `R8G8_UNORM`。
  - P010：`R16_UNORM` / `R16G16_UNORM`，10 位数据位于高位（"runtime does not enforce whether the lowest 6 bits are 0"，运行时不强制最低 6 位为 0）。
  - 来源：[DXGI_FORMAT](https://learn.microsoft.com/en-us/windows/win32/api/dxgiformat/ne-dxgiformat-dxgi_format)。

**零拷贝做法。**
1. 在 `SetOutputType` 之前，在 `GetOutputStreamAttributes(0)` 上设置 `MF_SA_D3D11_BINDFLAGS = D3D11_BIND_DECODER | D3D11_BIND_SHADER_RESOURCE`。
2. 对每个输出样本，检查纹理的 `D3D11_TEXTURE2D_DESC.BindFlags`。
3. 如果有 `SHADER_RESOURCE`，就在该数组切片上创建两个 SRV（`Texture2DArray` SRV，`FirstArraySlice = index`）并绘制。**0 次拷贝。** MFT 循环使用一个固定的切片池，所以按 (texture, slice) 缓存 SRV 对并复用，而不是每帧创建视图。
   - 裁剪到显示区域，而不是编码尺寸：例如编码的 1088 行中可见的 1080 行。从输出类型的 aperture 属性或 SPS 裁剪窗口取得这个矩形（在 PR 2 中核实 MFT 报告的是哪一个），并在着色器中作为纹理坐标边界应用，使底部 8 行编码行永远不会显示。
4. 如果 MFT 忽略了这个提示，就做一次 `CopySubresourceRegion`，拷到我们自己的、带 SRV 绑定的 NV12/P010 纹理中。这是一次 **GPU 拷贝，仍然没有 CPU 拷贝。** 在新的 `gpu_copies` 统计项中计数，让延迟测试能显示出来。

**恢复与容量。**
- `ProcessOutput` 返回 `MF_E_TRANSFORM_STREAM_CHANGE` 表示需要重新协商（H.264 页面中有说明）。按 VideoToolbox 的带内格式变化来处理：重新设置输出类型，并计入 `sessions_created`。
- 在样本被暂存或正在送显期间持有它（它的 `IMFSample` 引用）。MFT 通过 `IMFTrackedSample` 回收表面。`MF_SA_MINIMUM_OUTPUT_SAMPLE_COUNT` 保持适中，例如 DPB + 3，这样暂存的帧永远不会让解码器缺少表面。
- **设备归属。** D3D11 设备位于拥有窗口所在输出的显卡适配器上（取第 5 节中重叠面积最大的输出，再取它的适配器）。PR 1 中解码器是无界面的，所以 PR 1 把适配器作为参数传入，PR 2 传入窗口所在的适配器。`DXGI_ERROR_DEVICE_REMOVED`（来自 `Present` 或解码）和把窗口移到另一块适配器上的显示器，走同一条路径：丢弃暂存的样本，重建设备，对设备管理器调用 `ResetDevice`，重建交换链和 SRV 缓存，重新配置 MFT，并调用 `request_idr()`。计入 `sessions_created`。

**HEVC 的可用性 [docs + verify]。**
- Microsoft Learn 的 HEVC MFT 页面在 DLL 中列出了 `hevcdecoder_store.dll`，但**没有**说明什么时候需要 Store 中的"HEVC Video Extensions"包。我没找到有这一说明的 Learn 页面。
- 二手来源说某些版本上缺少它：Mozilla bug [1963910](https://bugzilla.mozilla.org/show_bug.cgi?id=1963910)，以及 Adobe 的 [HEVC decoding on Windows](https://helpx.adobe.com/premiere-elements/using/hevc-decoding-on-windows.html)，后者把它列为 Store 中的付费项目。Mozilla bug 中有一条评论与此矛盾，而 Microsoft 没有公布清单。
- **对设计的影响：** 运行时检测，绝不假设。探测、编解码器能力和启动失败处理都放在 PR 1 中。
  1. `MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, {Video, HEVC}, {Video, NV12/P010})`。**不要**传 `MFT_ENUM_FLAG_HARDWARE`：硬件 MFT 总是异步的，这会破坏同步设计。系统自带的 MFT 是一个底层使用 D3D11 的同步 MFT。在 PR 1 中对照 `MFTEnumEx` 文档确认这些标志的语义。
  2. 如果一个都没找到，就报告解码器能力（仅 H.264），让 rp-core 向主机请求 H.264。
  3. 然后 UI 用平实的语言提示"Install HEVC Video Extensions from the Microsoft Store for HDR and 4K"（从 Microsoft Store 安装 HEVC 视频扩展以支持 HDR 和 4K）。
- **完全没有 Media Foundation。** Windows N 版本不带 Media Foundation。`MFStartup` 失败（或媒体 DLL 加载失败）不能让 App 崩溃：输出端（sink）在能力中报告"no decoders"，UI 显示一条平实的提示。PR 1 要核实的：静态链接 MF 导入库不会导致进程在 N 版本上无法启动（如果会，就改为延迟加载），以及提示中应使用的正确 Microsoft 包名。

**H.264 的 4K [verify]。** 系统自带的 H.264 MFT 文档写明"up to level 5.1"。2160p60 通常是 level 5.2 的流（凭记忆，未核实）。在用真实的 PS5 4K H.264 串流测试之前，Windows 上把 4K 视为仅支持 HEVC。

### 2b. 直接使用 `ID3D11VideoDecoder`（DXVA）：最后手段

- 用的是同样的硬件，只是在提交和 `DecoderEndFrame` 之间没有 MFT 这一层。MF 文档准确展示了 MFT 内部做的事：`DecoderBeginFrame` → `GetDecoderBuffer`/`SubmitDecoderBuffers`（图像参数、slice 控制、码流）→ `DecoderEndFrame`（[Supporting D3D11 decoding in MF](https://learn.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation)）。"Direct3D 11 uses the same data structures as DXVA 2.0"（同一页面）。
- **代价。** 我们得自己填写 DXVA `PicParams`/slice 结构。对 HEVC 来说，这意味着完整的 PPS 和 slice 头解析、短期和长期参考帧集，以及 DPB 和 POC 管理。`rp-media/src/sps.rs` 目前只解析输出端需要的部分。
- 那是好几千行代码，外加各厂商驱动的怪癖，换来的时间节省未知，甚至可能为零。
- **何时重新考虑：** 只有当 PR 1 的扣帧测试失败（或延迟测试显示在开启低延迟模式时 MFT 扣住一帧，解码完成时间 ≫ 硬件解码时间），**并且** FFmpeg d3d11va（第 2c 节）也扣帧或无法发布时。FFmpeg d3d11va 是退路；这个是最后手段。
- D3D12 的对应物（`ID3D12VideoDecoder`）有同样的解析负担，并且"the application manages the reference frames"（由应用管理参考帧）（[D3D12 video overview](https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-12-video-overview)）。

### 2c. 通过 `ffmpeg-next` / `rsmpeg` 使用带 d3d11va 的 FFmpeg：退路

crate 情况（版本来自 `cargo search`，2026-11-26）：
- `ffmpeg-next = "9.1.0"`（其 crate 根页面称之为"FFmpeg 4 compatible fork"）。features 包括 `static`、`build`（隐含 `static`）、`build-license-gpl`、`build-license-version3`、`build-license-nonfree`（[features](https://docs.rs/crate/ffmpeg-next/9.1.0/features)）。crate 根页面没有提到 hwaccel 或 d3d11va，所以硬件上下文需要直接调用 `ffmpeg-sys-next`（`9.1.1`）**[docs：未提及]**。
- `rsmpeg = "0.18.0+ffmpeg.8.0"` 面向 FFmpeg 8.0。其根文档没有提到 hwcontext 或链接方式（[rsmpeg](https://docs.rs/rsmpeg/0.18.0+ffmpeg.8.0/rsmpeg/)）**[docs：未提及]**。
- FFmpeg 的 d3d11va 解码器"requires a single array texture"（需要单个数组纹理），并为每个切片创建一个解码器输出视图。这与 MF 的 纹理数组 + 索引 结构相同（[AVD3D11VAFramesContext](https://ffmpeg.org/doxygen/trunk/structAVD3D11VAFramesContext.html)，[hwcontext_d3d11va.h](https://ffmpeg.org/doxygen/trunk/hwcontext__d3d11va_8h.html)）。AVFrame 的 `data[0]`/`data[1]` 布局在这些页面上没有说明 **[verify]**。

许可（我们是 AGPL-3.0-only）：
- FFmpeg 是"LGPL version 2.1 or later"。如果使用了 GPL 部分，"the GPL applies to all of FFmpeg"。合规清单写着"Use dynamic linking (on windows, this means linking to dlls)"（[ffmpeg.org/legal](https://ffmpeg.org/legal.html)）。
- LGPL-2.1 §3 允许接收者把副本转换为普通的 GPL v2"or a newer version … if you wish"。§6 只在提供重新链接材料（6a）或使用共享库机制（6b）时才允许静态组合（[LGPL-2.1](https://opensource.org/license/lgpl-2-1)）。
- AGPLv3 §13 给出"permission to link or combine any covered work with a work licensed under version 3 of the GNU General Public License"（[AGPL-3.0](https://opensource.org/license/agpl-v3)）。
- 可能的链条：LGPL-2.1+ → GPLv3 → 可与 AGPLv3 组合。这样静态链接在法律上也是可行的，因为我们的全部源码已经以 AGPL 公开，满足 6a 关于重新链接的本意。启用 GPL 的构建（`--enable-gpl`，GPLv2+）也经由 GPLv3。
- **我无法加载 gnu.org 的兼容性矩阵（连接被关闭三次），所以把这条链条视为 [verify]，需咨询法律顾问。**
- `build-license-nonfree`（例如 fdk-aac）会让二进制文件无法分发。绝不启用。
- 最简单的合规形式：**来自仅 LGPL 构建的动态 DLL，不加 `--enable-gpl`**。这也是攻击面最小的方式。
- 专利：FFmpeg 的法律页面指出 H.264 可能涉及专利。使用系统自带的 MS 解码器，就不必发布我们自己的编解码器实现。该页面没有涉及 HEVC 的专利风险 **[verify]**。

定位：退路。如果 PR 1 的扣帧测试显示 MFT 在缓冲，或者太多机器上缺少 HEVC MFT，我们就在*我们自己的* D3D11 设备（与送显端使用的设备和适配器相同）上用 FFmpeg 的 d3d11va 解码，放在同一个 `VideoSink` 后面，送显端不需改动，因为它收到的仍然是 (texture, slice)。按 ADR-4，它也覆盖了软件解码器。它不是主路径，因为它给 Windows 构建增加了一个庞大的原生依赖，而且它的 hwaccel 路径是没有安全封装的 unsafe FFI。依赖它之前要核实：FFmpeg 接受调用方提供的 `ID3D11Device`（hwcontext 头文件暗示可以，但需确认），以及它的低延迟标志能做到一进一出。

---

## 3. 送显方案

### 3a. 我们自己的 D3D11 翻转模型交换链（推荐）

事实 **[docs]**：

- **翻转模型与 DirectFlip。** 要获得良好性能，必须使用翻转模型（`FLIP_SEQUENTIAL`/`FLIP_DISCARD`）。"DirectFlip"、"panel fitters"和"MPO"可以绕过 DWM 合成。在"Independent Flip"模式下，配合可等待对象"you can get down to 1 frame of latency"（可以降到 1 帧延迟）。`ALLOW_TEARING`"can enable even lower latency than the waitable object, even in a window on systems with multi-plane overlay support"。翻转模型还需要 ≥2 个缓冲区，并在每次 Present 之后重新绑定后台缓冲区（[use flip model](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/for-best-performance--use-dxgi-flip-model)）。
- **可等待交换链。** 用 `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT` 创建；这个标志不能在 `ResizeBuffers` 中更改。用 `IDXGISwapChain2::SetMaximumFrameLatency` 设置延迟；可等待交换链的默认值是 1，它"results in the least possible latency"（带来尽可能低的延迟）。每帧渲染之前等待 `GetFrameLatencyWaitableObject()`（[DXGI 1.3 latency](https://learn.microsoft.com/en-us/windows/uwp/gaming/reduce-latency-with-dxgi-1-3-swap-chains)）。
- **撕裂不等于 VRR。** 撕裂是交换链的能力，让 `Present` 可以不等待下一次垂直消隐（vblank）。VRR 是显示器的属性。VRR 页面说 VRR 需要启用撕裂，所以撕裂是前提条件，而不是同一回事。我们默认启用撕裂，不承诺 VRR。
  - 检查 `IDXGIFactory5::CheckFeatureSupport(DXGI_FEATURE_PRESENT_ALLOW_TEARING)`。
  - 用 `DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING` 创建，并把同一标志传给 `ResizeBuffers`。
  - `DXGI_PRESENT_ALLOW_TEARING`"can only be used with sync interval 0"（只能与同步间隔 0 一起使用）。当 App 处于"in a windowed mode - including border-less fullscreen"（窗口模式，包括无边框全屏）时传入它。
  - 适用于 D3D11 和 D3D12 的翻转交换效果（[VRR displays](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/variable-refresh-rate-displays)）。
- **上屏时间。** `GetFrameStatistics` 只对翻转模型或全屏交换链有效。"Statistics are not reliable in many multiple monitor scenarios"（在许多多显示器场景下统计不可靠）。"may be necessary to call DwmFlush before frame statistics are updated on systems that support Hardware Flip Queue"（[GetFrameStatistics](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgiswapchain-getframestatistics)）。所以延迟测试在 Windows 上的上屏时间需要与 Apple 相同的"覆盖率低于 90% 时为 n/a"规则，PresentMon 式的 ETW 可作为交叉核对手段 **[verify]**。

设计，对应 Apple 的"暂存最新帧"方案：

```
submit(au)                     decode thread (MMCSS "Playback"/"Games" [verify task name])
  memcpy AU → recycled IMFMediaBuffer → IMFSample → ProcessInput
  loop ProcessOutput until MF_E_TRANSFORM_NEED_MORE_INPUT
    sample → IMFDXGIBuffer? (not one → software_decode_samples++)
           → (ID3D11Texture2D, slice)                            "decoded"
    park sample in a 1-slot mailbox (replace → dropped_superseded), signal present thread

present thread
  wait for mailbox signal, then ALWAYS WaitForSingleObjectEx(waitable, ...)
  → take newest parked sample → cached SRVs → draw → Present        "presented"
      default:  Present(0, DXGI_PRESENT_ALLOW_TEARING)
      smooth:   Present(1, 0)
```

- 两个缓冲区，`SetMaximumFrameLatency(1)`，`FLIP_DISCARD`，交换链格式 SDR 用 `B8G8R8A8_UNORM`，HDR 用 `R10G10B10A2_UNORM`。
- **送显模式。** 当 `CheckFeatureSupport` 表示支持撕裂时，默认用 `Present(0, DXGI_PRESENT_ALLOW_TEARING)`。用户可见的"平滑"选项使用 `Present(1, 0)`。不支持撕裂的地方，`Present(1, 0)` 是唯一模式。这就是架构文档中"解码完成即送显"的默认方式，以显示链接节奏作为平滑选项；我们不对 VRR 做任何承诺。
- **`Present` 之前总是先等待可等待对象。** D3D11 设备锁与解码共享（MFT 通过设备管理器使用同一个设备，并开启多线程保护），所以一个因队列满而阻塞的 `Present` 会让解码停顿。先等待可以让 `Present` 不阻塞。
- D3D11 的立即上下文（immediate context）是单线程的，所以所有绘制和 `Present` 都在送显线程上进行；解码线程只负责暂存和发信号。这让 D3D 绘制工作不在解码线程上，也符合热路径"不加锁"的规则。代价最多是一次线程唤醒，延迟测试应当测量这一代价。
- **适配器与设备丢失。** 设备在拥有窗口所在输出的适配器上创建（重叠面积最大的输出，第 5 节）。`Present` 返回 `DXGI_ERROR_DEVICE_REMOVED`，以及窗口移到另一块适配器上的显示器，都走第 2a 节中的重建路径（设备、设备管理器、交换链、SRV 缓存、MFT、关键帧）。
- **裁剪与 SRV。** 着色器只采样显示区域（例如编码的 1088 行中的 1080 行），SRV 按 (texture, slice) 缓存；见第 2a 节的零拷贝做法。
- `set_presenting(false)`：继续解码，跳过绘制，计入 `skipped_hidden`。与 Apple 相同。
- 表面句柄：HWND，经由 rp-ffi 的原始旁路通道（ADR-1）。`window.rs`：一个用于 `play_clip` 的简易 Win32 窗口，对应 `apple/window.rs`。

### 3b. wgpu

- `wgpu = "30.0.2"`（`wgpu-hal`/`wgpu-types` 相同）。
- **没有 D3D11 后端。** `Device` 页面只列出了 hal API Vulkan、Metal、Dx12 和 Gles（[wgpu Device](https://docs.rs/wgpu/30.0.2/wgpu/struct.Device.html)）。因此 MF 解码器的 D3D11 纹理不能直接使用。需要以下之一：
  - (i) 一个 D3D11 → D3D12 的共享 NT 句柄，然后 `ID3D12Device::OpenSharedHandle`，然后 `wgpu_hal::dx12::Device::texture_from_raw(ID3D12Resource, …)` [src: wgpu-hal 30.0.1 `src/dx12/device.rs:465`]，然后 `wgpu::Device::create_texture_from_hal`（`wgpu_core` feature，`unsafe`）（[wgpu Device](https://docs.rs/wgpu/30.0.2/wgpu/struct.Device.html)），再加上跨 API 的 fence 同步；或者
  - (ii) Vulkan 后端的 `texture_from_d3d11_shared_handle`（需要 `VK_KHR_external_memory_win32`）[src: `src/vulkan/device.rs:453`]。
  两者理论上都是零拷贝，但都是 HAL 层的 unsafe 胶水代码，带有跨设备同步，需要我们自己维护。
- NV12/P010 纹理：`TEXTURE_FORMAT_NV12` / `TEXTURE_FORMAT_P010`，"DX12 and Vulkan"，仅原生平台。`EXTERNAL_TEXTURE` 是"DX12 and Metal"，"implementation is currently in-progress"（实现仍在进行中）（[wgpu Features](https://docs.rs/wgpu/30.0.2/wgpu/struct.Features.html)）。
- 延迟相关的调节项：
  - `desired_maximum_frame_latency` 默认为 2；在 DX12 上它"Calls `IDXGISwapChain2::SetMaximumFrameLatency`"（[SurfaceConfiguration](https://docs.rs/wgpu/30.0.2/wgpu/type.SurfaceConfiguration.html)）。
  - DX12 支持 `PresentMode::Mailbox`，`Immediate` 在"most platforms except older DX12"上可用，`Fifo`"approximately 3 frames long"（约 3 帧长）（[PresentMode](https://docs.rs/wgpu/30.0.2/wgpu/enum.PresentMode.html)）。
  - 从源码看，DX12 表面总是用 `FRAME_LATENCY_WAITABLE_OBJECT` 创建 `FLIP_DISCARD`，并在支持时设置 `ALLOW_TEARING` [src: `src/dx12/mod.rs:1477-1538`]。所以 wgpu 的 DX12 送显本质上就是 3a 的做法。
- HDR：`SurfaceColorSpace::Bt2100Pq` 在"DX12 (on `Rgb10a2Unorm`)"上受支持，并且只设置"only the PQ color space"，不设置 ST 2086 元数据 [src: `wgpu-types-30.0.1/src/surface.rs:335-348`]。
- **Linux 上能复用的比看起来少。** Linux 的解码是 VAAPI/Vulkan Video → DMA-BUF（ADR-4），又需要一条*不同的*导入路径。能延续过去的是 WGSL 的 YUV→RGB/PQ 着色器和表面配置，而不是解码/导入的胶水代码。
- **结论：** v1 不用。等 Linux 后端启动时再考虑：如果 Linux 采用 基于 Vulkan 的 wgpu，那么把 Windows 移植到 wgpu/DX12、让 MF 运行在以 D3D12 为后备的设备管理器上，就可以共享送显端。`IMFDXGIDeviceManager` 是否接受 D3D12 设备，我读到的资料中没有说明 **[verify]**。

### 3c. 直接使用 D3D12

同样的 DXGI 交换链和延迟调节项（根据 [VRR 页面](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/variable-refresh-rate-displays)，翻转模型、可等待对象、撕裂都"work on all versions of Direct3D 11 and 12"）。它为每帧一个全屏三角形增加了显式的 fence、屏障（barrier）和描述符堆。对这种工作负载，我没有找到有文档依据的延迟优势。**不推荐。** D3D11 是 MF 解码器原生使用的 API。

### 3d. 记录在案，不推荐：`IDXGIDecodeSwapChain`

一种 YUV 交换链，"used by desktop media apps to decode video data and show it on a DirectComposition surface"，Windows 8.1+，"intended for use primarily with YUV surface formats"（[IDXGIDecodeSwapChain](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_3/nn-dxgi1_3-idxgidecodeswapchain)）。原则上它把解码器表面直接交给叠加层硬件，不需要着色器渲染遍。不利之处：
- 它需要 DirectComposition。
- 该页面没有说明它的 HDR 路径和撕裂/VRR 行为。
- 它没有给 FSR 或我们自己的色调映射留出位置。

以后也许可以针对笔记本的功耗做实验，但不是为了延迟。

---

## 4. crate 与版本（`cargo search`，2026-11-26）

| crate | 版本 | 用途 |
|---|---|---|
| `windows` | **0.62.2** | 所有 Win32/COM 绑定（Microsoft 官方 crate） |
| `windows-core` | 0.100.0（crates.io 上的最新版；使用 `windows 0.62.2` 引入的版本即可；不要单独固定版本） | COM `Interface`、`implement` |
| `wgpu` / `wgpu-hal` / `wgpu-types` | 30.0.2 | v1 不用（见 3b） |
| `ffmpeg-next` / `ffmpeg-sys-next` | 9.1.0 / 9.1.1 | 可选回退，后期阶段 |
| `rsmpeg` | 0.18.0+ffmpeg.8.0 | ffmpeg-next 的替代（FFmpeg 8.0） |

`windows 0.62.2` 的 features（每个名称都已核实存在于该 crate 的 `Cargo.toml` 中 [src]）：

```toml
[target.'cfg(target_os = "windows")'.dependencies]
windows = { version = "0.62.2", features = [
  "Win32_Foundation",
  "Win32_System_Com",                 # CoInitializeEx, CoCreateInstance
  "Win32_System_Variant",             # VARIANT for ICodecAPI::SetValue
  "Win32_System_Threading",           # WaitForSingleObjectEx, events; MMCSS (AvSetMmThreadCharacteristicsW) module [verify]
  "Win32_System_Performance",         # QueryPerformanceCounter (DXGI_FRAME_STATISTICS.SyncQPCTime)
  "Win32_Media_MediaFoundation",      # IMFTransform, IMFDXGIDeviceManager, IMFDXGIBuffer, ICodecAPI, CODECAPI_*
  "Win32_Graphics_Direct3D",          # D3D_FEATURE_LEVEL, D3D_DRIVER_TYPE
  "Win32_Graphics_Direct3D11",        # ID3D11Device, video interfaces; ID3D10Multithread module [verify]
  "Win32_Graphics_Direct3D_Fxc",      # D3DCompile, only if shaders compile at runtime; prefer build-time .cso
  "Win32_Graphics_Dxgi",              # IDXGIFactory5/6, IDXGISwapChain4, IDXGIOutput6
  "Win32_Graphics_Dxgi_Common",       # DXGI_FORMAT, DXGI_COLOR_SPACE_TYPE
  "Win32_UI_WindowsAndMessaging",     # window.rs (example window only)
  "Win32_Graphics_Gdi",               # window.rs: MonitorFromWindow etc.
] }
```

两条 `[verify]` 注释说的是 `AvSetMmThreadCharacteristicsW` 和 `ID3D10Multithread` 分别在*哪个* feature 模块里。在第 1 阶段对 Windows 目标运行一次 `cargo check` 即可确定；缺少某个 feature，加一行就能修好。

着色器：构建时用 Windows SDK 中的 `fxc`/`dxc` 编译 HLSL，并用 `include_bytes!` 引入 `.cso`。这样可以避免运行时依赖 `d3dcompiler_47.dll`。另一种方式是在 CI 上使用构建时工具 **[verify CI 镜像]**。

---

## 5. HDR（P010 → HDR10 交换链）

事实 **[docs]**（[Advanced Color / HDR](https://learn.microsoft.com/en-us/windows/win32/direct3darticles/high-dynamic-range)）：

- **检测。** `IDXGIOutput6::GetDesc1().ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020` 表示 HDR 已启用。使用与窗口"the output whose bounds have the greatest overlap"（边界重叠面积最大的输出），而不是 `GetContainingOutput`。Win32 应用应每帧轮询 `IDXGIFactory1::IsCurrent` 并处理 `WM_SIZE`。
- **"Option 2"（方案 2）。** `DXGI_FORMAT_R10G10B10A2_UNORM` + `IDXGISwapChain3::SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)`。只有当应用"Targets an HDR display"、"Uses Direct3D 12 or Direct3D 11"，并且其"Swap chain doesn't require blending with alpha/transparency"时才允许使用。它"might provide better performance if your app is consuming HDR10-encoded content, such as a video player"，并且"on certain GPUs this eliminates some processing needed to convert the content to the HDR10 wire format"。
- **"Option 1"（方案 1）**（`R16G16B16A16_FLOAT`，scRGB，线性，1.0 = 80 nits）适用于所有情况，但使用 64 bpp。
- Advanced Color **必须使用翻转模型**。
- **HDR 中的 SDR 内容**必须缩放到 SDR 参考白电平（桌面上通过 `QueryDisplayConfig` 取得 `DISPLAYCONFIG_SDR_WHITE_LEVEL`）。

计划：
- **v1 = 方案 2，PQ 直通。** 在着色器中：
  1. 采样 Y（R16）和 CbCr（R16G16）。数值是位于高位的 10 位，所以 UNORM 采样得到 `code/1023 × (1023·64/65535)`。乘以 `65535/(1023·64)` 重新缩放。
  2. 应用有限范围（limited-range）BT.2020 非恒定亮度 YCbCr→R'G'B' 矩阵。
  3. 直接输出 R'G'B'。这些值*已经*是 PQ 编码的 BT.2020，正是 `G2084_P2020` 所期望的。不做 EOTF，不做色域矩阵，不用元数据。
  - 这与 feature-specs 一致（"Windows … pass PQ through, and highlights may clip on dim panels"，Windows 上 PQ 直通，在亮度较低的面板上高光可能被截断）。
- 这里选定的输出（与窗口重叠面积最大）也就是其适配器拥有 D3D11 设备的那个输出（第 2a 节）。如果窗口移到另一块适配器上的输出，设备、交换链和解码器都会重建，并在新输出上重新进行 HDR 检测。
- P010 帧使用与 NV12 相同的按 (texture, slice) 的 SRV 缓存和相同的显示区域裁剪（第 2a 节）。
- 只有当 `GetDesc1` 表示 HDR 已启用，**并且** `CheckColorSpaceSupport` 报告该格式和色彩空间支持送显时才使用。否则向主机请求 SDR（rp-core 已经以 `DisplayCaps.hdr10` 作为 `H265Hdr` 的前提条件）。
- 我们自己的叠加 UI 必须不进入这个交换链：方案 2 禁止 alpha 混合。UI 外壳层在自己的图层或窗口中绘制。
- **v2 = 色调映射**，在同一渲染遍中映射到 `DXGI_OUTPUT_DESC1` 的最大亮度：PQ→线性→BT.2390 EETF→PQ。Microsoft 建议做色调映射；feature-specs 已经排除了 `SetHDRMetaData`。
- **什么时候需要 scRGB（方案 1）：** 在一个表面中把 SDR UI 合成到 HDR 视频之上。那需要 PQ EOTF + 2020→709 矩阵 + 白电平缩放。v1 不做。

---

## 6. 建议与权衡

| 路径 | 解码延迟（文档所述行为） | 像素的 CPU 拷贝 | GPU 拷贝 | 送显队列深度 | 工作量估计 | Linux 复用 |
|---|---|---|---|---|---|---|
| **MF MFT + D3D11 交换链（推荐）** | 硬件 DXVA；低延迟模式 = 一进一出，无重排序延迟 | 0 | 若 `MF_SA_D3D11_BINDFLAGS` 被遵守则为 0，否则 1 次 `CopySubresourceRegion` | 1 帧（可等待对象，`SetMaximumFrameLatency(1)`，2 个缓冲区）；默认的 `Present(0, ALLOW_TEARING)` 比这更低，"平滑"为 `Present(1, 0)` | 约 2.5–3.5k 行，大约是 `apple/`（2.1k）的规模，再加上窗口和 HDR；PR 1-4 为核心，PR 1+2 之后即可玩 | 着色器数学（HLSL→WGSL/GLSL 移植）；输出端结构和统计 |
| MF MFT + wgpu（DX12） | 同上 | 0 | 0–1 + 跨 API 同步 | 相同的调节项（wgpu 在 DX12 上设置可等待对象 + 撕裂） | 上一行 + D3D11→D3D12 共享句柄导入、fence、`unsafe` HAL；+1–2 个 PR | WGSL 着色器和表面配置；导入胶水代码因操作系统而异 |
| 直接使用 `ID3D11VideoDecoder` + D3D11（最后手段） | 理论最低：没有 MFT 层；DPB 由我们管理 | 0 | 0 | 1 | +HEVC/H.264 slice/RPS/DPB 解析器和各厂商怪癖；很多 PR | 解析器可与 Vulkan Video 复用（它需要相同的解析后参数） |
| D3D12 视频 + D3D12 送显 | 同样的硬件；参考帧和 fence 由我们管理 | 0 | 0 | 1 | 最大 | 仅解析器 + D3D12 |
| 在我们的 D3D11 设备上用 FFmpeg d3d11va + D3D11 送显（退路） | 经 FFmpeg hwaccel 的硬件解码；`AVCodecContext` 低延迟标志 [verify] | 0 | 0–1 | 1 | 中等；原生依赖、LGPL DLL、unsafe sys FFI | 在 Linux 上是同一套 FFmpeg hwaccel API 配合 VAAPI |

延迟数字有意只做定性描述。所有文档都没有给出毫秒数。先由 PR 1 的扣帧测试和每帧解码毫秒数确定解码这一侧；延迟测试（feature-specs #1）是端到端的最终裁决，在第 3 阶段接入。

**建议。**
- 将 Windows `VideoSink` 构建为 **Media Foundation 解码器 MFT（同步、低延迟模式、D3D11 设备管理器）→ 解码器纹理数组切片作为两个 SRV → 一个 HLSL 渲染遍 → 我们自己的 D3D11 翻转模型交换链**，配置为：
  - 2 个缓冲区
  - `FLIP_DISCARD`
  - `FRAME_LATENCY_WAITABLE_OBJECT` + `SetMaximumFrameLatency(1)`
  - 支持时默认 `Present(0, ALLOW_TEARING)`，并提供"平滑"选项（`Present(1, 0)`），它也是不支持撕裂时的唯一模式；撕裂不等于 VRR
  - `Present` 之前始终等待可等待对象
  - 一个像 Apple 那样的单槽、最新帧胜出的信箱（mailbox），由送显线程绘制。
- **为什么选这条路径：**
  - CPU 拷贝为零；当 MFT 遵守绑定标志时，GPU 拷贝也为零。
  - 队列深度为一帧。
  - PR 1 + PR 2 之后即可玩（H.264 1080p SDR），只用官方的 `windows` crate。
  - 所有有文档依据的延迟调节手段（Independent Flip、撕裂）都掌握在我们手中。
- **权衡：**
  - 它不能与 Linux 复用送显端。YUV→RGB/PQ 的数学部分很小，手工移植即可。
  - 没有 HEVC MFT 的机器回退到 H.264（没有 HDR，没有 4K），PR 1 的探测会报告这一点。只有当这种情况被证明很常见时，第 5 阶段才加入 FFmpeg（LGPL，动态 DLL）。
  - 如果 PR 1 的扣帧测试（或后来的延迟测试）显示 MFT 扣帧，退路是在我们自己的 D3D11 设备上、放在同一个 `VideoSink` 后面的 FFmpeg d3d11va。直接使用 `ID3D11VideoDecoder` 是最后手段；它的解析器可被 Linux 上的 Vulkan Video 复用。

---

## 7. 分阶段计划（每阶段一个 PR）

每个阶段都落在 `crates/rp-media/src/windows/` 中，置于 `#[cfg(target_os = "windows")]` 之后，在 `lib.rs` 中加 `pub mod windows;`，并在 `lib.rs:11-13` 的表格中加入该后端的一行。需要带 GPU 的 Windows CI 运行器，送显测试至少需要 WARP **[verify：WARP 是否提供 D3D11 视频解码？很可能不提供，所以解码测试需要像 `tests/decode.rs:23` 那样使用 `skip_without_hardware`]**。

**"可玩"的定义：PR 1 + PR 2，H.264 1080p SDR。** HDR、依赖 HEVC 的功能、上屏时间数据和 FSR 在此之后。

1. **PR 1：无界面的 MF 解码器输出端、探测与能力。** `windows/mod.rs` + `windows/decode.rs`。
   - 带失败处理的 `MFStartup`：失败时（例如没有 Media Foundation 的 Windows N 版本）在能力中报告没有解码器，而不是崩溃；在那里核实 MF 导入库的加载行为（第 2a 节）。
   - 在调用方提供的适配器上创建 D3D11 设备（`VIDEO_SUPPORT` 标志，多线程保护）（PR 2 传入窗口所在的适配器），以及 `MFCreateDXGIDeviceManager`。
   - MFT 选择：H.264 按 CLSID，HEVC 通过带 `SYNCMFT | SORTANDFILTER`、不带 `HARDWARE` 标志的 `MFTEnumEx`。带 profile 的输入类型（10 位用 Main10）。`AVLowLatencyMode`。绑定标志提示。
   - HEVC 探测和编解码器能力（只要 MF 能启动就总有 H.264；探测找到解码器时才有 HEVC），供 rp-core 选择编解码器，并附上平实的"install HEVC Video Extensions"提示文字。
   - `ProcessInput`/`ProcessOutput` 循环、`STREAM_CHANGE` 处理、`request_idr` 语义、所有 `SinkStats` 计数器。
   - 统计静默软件解码：不是 `IMFDXGIBuffer` 的输出样本使 `software_decode_samples` 加一。
   - 回收复用的输入缓冲区，`frame_copies = 0`，新增 `gpu_copies`。
   - **扣帧测试（针对最大风险的检查）：** 对 H.264 和 HEVC，断言 AU n 的输出在提交 AU n+1 之前就可取得，并记录每帧解码毫秒数。如果这里失败，就在 PR 2 基于 MFT 构建之前启用退路（在我们的 D3D11 设备上使用 FFmpeg d3d11va）。
   - 在 `cfg(windows)` 下移植 `tests/decode.rs` 的用例（H.264 → NV12、HEVC 8 位 → NV12、HEVC 10 位 → P010、等待关键帧、错误的头、格式变化、跨编解码器重新配置、Send 到工作线程）。
   - 完成标准：在一台 Windows 机器上，相同的片段解码后计数一致；扣帧测试在 H.264 和 HEVC 上通过；有无 HEVC 解码器时，探测和能力报告都正确。
2. **PR 2：D3D11 送显端 + 简易窗口。** `windows/present.rs`、`windows/window.rs`，Windows 上的 `play_clip`。
   - 设备位于拥有窗口所在输出的适配器上；处理 `DXGI_ERROR_DEVICE_REMOVED` 以及窗口移到另一块适配器上的显示器（重建路径，第 2a 节）。
   - HWND 上的翻转交换链，可等待对象 + 延迟 1，撕裂检测/标志，按 (texture, slice) 缓存的 NV12 SRV + HLSL BT.709 着色器（构建时生成 `.cso`），裁剪到显示区域（例如编码的 1088 行中的 1080 行），加黑边（letterbox）。
   - 带信箱（`dropped_superseded`）的送显线程，`Present` 之前始终等待可等待对象；默认 `Present(0, ALLOW_TEARING)`，"平滑"选项 `Present(1, 0)`；`set_presenting`；通过 `ResizeBuffers` 以相同标志调整大小。
   - 解码线程和送显线程使用 MMCSS。
   - 完成标准：`play_clip` 显示 H.264 1080p SDR，底部没有多余的行；统计显示 0 次 CPU 拷贝、`software_decode_samples = 0`、队列深度 1；强制移除设备后能恢复。这一项加上 PR 1 即为"可玩"。
3. **PR 3：上屏时间 + 延迟测试钩子。**
   - `GetFrameStatistics` → 按 `PresentCount` 取 `SyncQPCTime`，映射到帧。`DwmFlush` 的注意事项。`frames_on_glass` / `frames_glass_unreported`，同样的"n/a"规则。
   - 与 rp-core 共享的每帧计时环形缓冲区（feature-specs #1）。
   - 完成标准：PresentMon 在窗口模式和无边框模式下都显示 Independent Flip，且没有叠加窗口；并在这些模式下得到一个上屏覆盖率 ≥90% 的 Windows 延迟测试数据。
4. **PR 4：HDR。**
   - 输出检测（`GetDesc1`、重叠面积最大的输出、每帧 `IsCurrent`），`DisplayCaps.hdr10`。
   - HEVC-HDR 串流上使用 `R10G10B10A2_UNORM` + `SetColorSpace1(G2084_P2020)`；P010 SRV（R16/R16G16）+ BT.2020 有限范围着色器，PQ 直通。
   - SDR↔HDR 切换时重建交换链，以及"Restart in HDR/SDR"事件。
   - 完成标准：在 HDR 显示器上显示 HDR 串流，用 HDR 测试图样串流核实。
5. **PR 5：FFmpeg d3d11va 回退（退路）。**
   - 可选的 `ffmpeg` cargo feature：在*我们的* D3D11 设备上使用 `ffmpeg-sys-next` d3d11va，仅 LGPL 的 DLL，不用 `build-license-*`。**如果 PR 1 的扣帧测试失败就构建它，或者根据 PR 1 的 HEVC 探测在实际使用中失败的频率来决定**，并且先做许可审查。
6. **PR 6：FSR 1 放大渲染遍**（feature-specs #4）。
   - 在送显渲染遍中做 EASU+RCAS，用 D3D11 时间戳查询测 GPU 时间，按 feature-specs 中的规则自动启用。
7. **以后，未排期：** Linux 后端启动时做 wgpu/D3D12 送显端的探索；`IDXGIDecodeSwapChain` 功耗实验；直接使用 `ID3D11VideoDecoder` 仅作为最后手段，前提是 PR 1 的扣帧测试失败且 FFmpeg d3d11va（PR 5）无法解决。

---

## 8. 阅读过的资料（2026-11-26）

Microsoft Learn:
- [H.265/HEVC decoder MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/h-265---hevc-video-decoder)
- [H.264 decoder MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-decoder)
- [Supporting D3D11 video decoding in MF](https://learn.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation)
- [MF_LOW_LATENCY](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-low-latency)
- [CODECAPI_AVLowLatencyMode](https://learn.microsoft.com/en-us/windows/win32/medfound/codecapi-avlowlatencymode)
- [MF_SA_D3D11_BINDFLAGS](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-sa-d3d11-bindflags)
- [IMFDXGIBuffer](https://learn.microsoft.com/en-us/windows/win32/api/mfobjects/nn-mfobjects-imfdxgibuffer)
- [DXGI_FORMAT](https://learn.microsoft.com/en-us/windows/win32/api/dxgiformat/ne-dxgiformat-dxgi_format)
- [Use DXGI flip model](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/for-best-performance--use-dxgi-flip-model)
- [Reduce latency with DXGI 1.3 swap chains](https://learn.microsoft.com/en-us/windows/uwp/gaming/reduce-latency-with-dxgi-1-3-swap-chains)
- [Variable refresh rate displays](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/variable-refresh-rate-displays)
- [GetFrameStatistics](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgiswapchain-getframestatistics)
- [Advanced Color / HDR](https://learn.microsoft.com/en-us/windows/win32/direct3darticles/high-dynamic-range)
- [D3D12 video overview](https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-12-video-overview)
- [IDXGIDecodeSwapChain](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_3/nn-dxgi1_3-idxgidecodeswapchain)
- [D3D11 video APIs landing page](https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-11-video-apis)：几乎是空的，没有可用内容。

docs.rs:
- [wgpu 30.0.2 Device](https://docs.rs/wgpu/30.0.2/wgpu/struct.Device.html), [Features](https://docs.rs/wgpu/30.0.2/wgpu/struct.Features.html), [PresentMode](https://docs.rs/wgpu/30.0.2/wgpu/enum.PresentMode.html), [SurfaceConfiguration](https://docs.rs/wgpu/30.0.2/wgpu/type.SurfaceConfiguration.html)
- [ffmpeg-next 9.1.0](https://docs.rs/ffmpeg-next/9.1.0/ffmpeg_next/) 及其 [features](https://docs.rs/crate/ffmpeg-next/9.1.0/features)
- [rsmpeg 0.18](https://docs.rs/rsmpeg/0.18.0+ffmpeg.8.0/rsmpeg/)
- `windows 0.62.2` 的 feature 列表，从本地 cargo registry 中该 crate 的 `Cargo.toml` 读取。也抓取了 docs.rs 的 features 页面，但没有单独采信它的摘要。

源码（本地 cargo registry）：
- `wgpu-hal 30.0.1`：`src/dx12/device.rs:465`（`texture_from_raw`），`src/dx12/mod.rs:1477-1538`（可等待对象 + 撕裂 + `FLIP_DISCARD`），`src/vulkan/device.rs:453`（`texture_from_d3d11_shared_handle`）
- `wgpu-types 30.0.1`：`src/surface.rs:335-348`
- 30.0.2 是最新版本；补丁级别的差异未检查。

FFmpeg：[legal](https://ffmpeg.org/legal.html)，[AVD3D11VAFramesContext](https://ffmpeg.org/doxygen/trunk/structAVD3D11VAFramesContext.html)，[hwcontext_d3d11va.h](https://ffmpeg.org/doxygen/trunk/hwcontext__d3d11va_8h.html)。

许可证：[LGPL-2.1](https://opensource.org/license/lgpl-2-1)，[AGPL-3.0](https://opensource.org/license/agpl-v3)。

**无法读取：** gnu.org 的 `gpl-faq` 和 `license-list`（三次尝试连接均被关闭）。没有找到关于 HEVC Video Extensions 要求的 Microsoft Learn 页面；只有二手来源（Mozilla bug 1963910、Adobe 帮助）。

---

## 9. 评审后的修改

来自 FIX-FIRST 评审的十项修正，各自并入所列的章节：

1. **HEVC 探测标志：** `SYNCMFT | SORTANDFILTER`，不带 `HARDWARE`（硬件 MFT 是异步的）。第 2a 节"HEVC 的可用性"；PR 1。
2. **PR 1 中的扣帧测试：** AU n 的输出在提交 AU n+1 之前就可取得；H.264 和 HEVC 的每帧解码毫秒数。文档开头的风险说明、第 2a 节低延迟段落、第 6 节说明、PR 1。
3. **退路是在我们自己的 D3D11 设备上使用 FFmpeg d3d11va；直接使用 `ID3D11VideoDecoder` 是最后手段。** 概要"暂不做"、第 2b 和 2c 节、第 6 节表格与权衡、PR 5、"以后"条目。
4. **HEVC 探测、编解码器能力和 `MFStartup` 失败（N 版本）移到 PR 1。** 第 2a 节、PR 1（从 PR 5 中移除）。
5. **静默软件解码：** 非 `IMFDXGIBuffer` 的样本计入 `software_decode_samples`。概要、第 2a 节、3a 示意图、PR 1、PR 2 完成标准。
6. **适配器归属与设备丢失：** 设备位于窗口所在输出的适配器上；`DXGI_ERROR_DEVICE_REMOVED` 和跨适配器移动窗口共用一条重建路径。第 2a 节"设备归属"、第 3a 节、第 5 节（HDR）、PR 1 和 PR 2。
7. **显示区域裁剪和按 (texture, slice) 的 SRV 缓存。** 概要、第 2a 节零拷贝做法、第 3a 节、第 5 节、PR 2。
8. **撕裂不等于 VRR：** 默认 `Present(0, ALLOW_TEARING)`，"平滑" `Present(1, 0)`，`Present` 之前始终等待可等待对象（设备锁与解码共享）；绘制完全移到送显线程。概要、第 3a 节（事实、示意图、要点）、第 6 节、PR 2。
9. **PR 3 完成标准：** PresentMon 在窗口模式和无边框模式下显示 Independent Flip，没有叠加窗口。PR 3。
10. **"可玩" = PR 1 + PR 2，H.264 1080p SDR。** 第 7 节开头、PR 2 完成标准、第 6 节。
