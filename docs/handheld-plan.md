# 掌机（handheld）：计划

状态：计划，2026-12-07。尚无代码。这里没有人有游戏掌机。每一行标为
**[verify]** 的内容都需要有人拿设备来确认。

标记：**[docs]** = 2026-12-07 在所引用的官方页面上读到。**[press]** = 来自评测或
媒体报道，而非厂商。**[verify]** = 未确认。**[repo]** = 在本仓库中读到。

## 目标

在游戏掌机上只用机身自带的按键游玩，不需要触屏和键盘，从打开 App 到一局游戏结束。
评判标准与其他平台相同：延迟测试（`docs/feature-specs.md`）、30 s 内 0 丢帧、手中能感到震动（rumble）。

## 顺序

1. **Android 掌机。** Android App 已经能在上面运行。这是一轮查漏补缺，按周计而非按月计。
2. **Windows 掌机。** 先要有 Windows 客户端（client）（`docs/windows-client-plan.md`），做到
   它的第 4 阶段（App）。掌机相关工作是其上的一层。
3. **SteamOS 掌机。** 需要 Linux 客户端，目前还不存在。三者中文档最少的一个。

这样排序的原因：三者中只有 Android 上串流（stream）已经能用。

---

## 1. Android 掌机

### 设备

硬件各行均为 **[press]**（未读厂商页面）。在任何公开场合引用前，先逐项对照厂商页面核实。

| 设备 | SoC | Android | 屏幕 |
|---|---|---|---|
| Retroid Pocket 5, Flip 2 | Snapdragon 865 | 13 | 5.5" 1080p AMOLED |
| Retroid Pocket 6 | Snapdragon 8 Gen 2 | 13 | 5.5" 1080p AMOLED, 120 Hz |
| AYN Odin 3 | Snapdragon 8 Elite | ? | 6" 1080p AMOLED, 120 Hz |
| AYN Thor | Snapdragon 8 Gen 2 (865 on Lite) | 13 | 6" 1080p 120 Hz + 3.92" 副屏 |
| Ayaneo Pocket S2 | Snapdragon G3 Gen 3 | 14? | 6.3" 1440p IPS |
| Razer Edge | Snapdragon G3x Gen 1 | 12 | 6.8" 2400×1080, 144 Hz |
| Logitech G Cloud | Snapdragon 720G | 11 | 7" 1080p, 60 Hz |

所有已知 Android 版本的设备都不低于 App 的 `minSdk = 30` **[repo]**（`apps/android/app/build.gradle.kts:16`）。
这些屏幕是否支持 HDR：未确认。

### 已经能用的部分 [repo]

- 内置手柄按输入源识别，而不是按名称：`Gamepad.kt` 中的 `isController` 接受任何
  带 gamepad 或 joystick 输入源且有两个摇杆轴的非虚拟设备。Android 官方指南
  也是这么说的：检查输入源，不要按名称或 vendor id 筛选 **[docs]**
  （[controller input](https://developer.android.com/develop/ui/views/touch-and-input/game-controllers/controller-input)）。
- 扳机同时读取 `AXIS_LTRIGGER` 和 `AXIS_BRAKE`（以及 `GAS`），十字键同时读取两个 hat 轴和
  按键，这正是指南要求的 **[docs]**。
- 得益于电视端的工作，整个 App 都可以用手柄（controller）操作：焦点环、首次按键的
  落点（`Home.kt:106-145`）、设置里的焦点分组。
- 连接手柄时，串流界面会隐藏触屏按键
  （`StreamActivity.kt:222`）。

### 缺口

| # | 缺口 | 位置 | 修复 |
|---|---|---|---|
| A1 | **震动可能无处可去。** 震动只发给手柄自己的 `vibratorManager`。没有 vibrator id 时它返回 false，什么也不会震。如果某台掌机把马达接成系统振动器，而不是输入设备的振动器，游戏就不会震动。 | `StreamActivity.kt:893` | 当手柄是内置的（`isExternal()` 为 false **[docs]**）且没有 vibrator id 时，回退到系统的 `VibratorManager`。每台设备用的是哪一个：用 `adb shell dumpsys input` 和 `dumpsys vibrator_manager` **[verify]**。 |
| A2 | **哪个手柄算“手柄”。** 首页显示找到的第一个手柄。若掌机上配对了一个 DualSense，这一行可能显示的是内置按键，并且两个手柄都控制玩家 1。 | `Home.kt:579` | 这一行优先显示外接手柄。串流中两者都保持为玩家 1（拿着掌机同时朋友在玩属于同屏合作，路线图（roadmap）第 9 项）。 |
| A3 | **电量行。** 内置手柄没有自己的电池。这一行读取 `batteryState.isPresent`，并且已经丢弃 NaN 或负值，所以应当不显示电量。 | `Home.kt:584` | 手柄为内置时显示设备自身的电量。 |
| A4 | **确认与返回。** 无论按键上印的是什么，Android 都把南侧按键叫作 `BUTTON_A` **[docs]**。App 中已经记录了 Android 会把 Options 变成十字键中键按下（`MainActivity.kt:74-75`），首页也为首次按键处理了 `BUTTON_A`（`Home.kt:121`）。在非电视设备上，`BUTTON_A` 是否在所有地方都触发点击、`BUTTON_B` 是否都能返回，没有文档说明 **[verify]**。 | `MainActivity.kt`、`Home.kt` | 在掌机上测试。如果不行，就在根部的 `onPreviewKeyEvent` 中处理 `Key.ButtonA`/`Key.ButtonB`。 |
| A5 | **任天堂式标签。** 有些掌机把 A 印在东侧按键上。Android 仍把南侧按键作为 `BUTTON_A` 发送 **[docs]**，而且 设置 › 按键 里已经有一个“任天堂布局”开关，供按标签上报的手柄使用。按键重映射的各行原先用 Xbox 字母称呼按键（“Cross (A)”），在这些设备上是错的。 | `ButtonMap.kt` | 已在分支 `handheld-android` 上完成：各行按位置称呼（“Cross (bottom)”）。 |
| A6 | **游戏模式。** App 没有声明为游戏，因此 `GameManager.getGameMode()` 返回 UNSUPPORTED，OEM 的性能开关可能不生效 **[docs]**（[GameManager](https://developer.android.com/reference/android/app/GameManager)）。 | `AndroidManifest.xml` | 声明 `android:appCategory="game"`。在 API 31 及以上（`minSdk` 为 30），每次 resume 时读取模式，在 BATTERY 模式下关闭放大器（upscaler）并限制在 60 fps。检查它在 OEM 游戏启动器和 Android TV 主屏上会改变什么 **[verify]**。 |
| A7 | **发热。** 在无风扇掌机上串流 30 分钟可能降频。`PowerManager.addThermalStatusListener` 和 `getThermalHeadroom` 有文档 **[docs]**。 | 无 | 在 MODERATE 或更严重时：先关 GSR，再关“流畅动态”（Smoother motion）。把两者都加入会话（session）总结的可能原因列表。 |
| A8 | **非 16:9 的屏幕。** 串流是 16:9 并带黑边（`StreamActivity.kt:386`）。这是正确的，因为 PS5 发送的就是 16:9。16:10 的屏幕上下会有细黑边。2400×1080 的屏幕会空出五分之一的宽度。 | `StreamActivity.kt:386` | 默认保留黑边。可选的“填满屏幕”裁切以后再做。 |
| A9 | **副屏（AYN Thor）。** Android 能看到第二块显示屏。目前没有任何东西用它。 | 无 | 以后也许：在下屏显示串流统计或触控板（touchpad）。v1 不做。 |
| A10 | **解码器（decoder）。** 各 SoC 的 HEVC Main10 硬件解码和 `FEATURE_LowLatency`（API 30 **[docs]**）未确认。App 在编解码格式上设置了 `low-latency`（`rp-media/src/android/mod.rs:337`），但没有检查解码器是否支持。 | `rp-media/src/android/mod.rs` | 向 `MediaCodecList` 查询所选解码器的 `isFeatureSupported(FEATURE_LowLatency)` 和 Main10 profile，并把结果写进诊断报告，让掌机上的报告能看到。 |
| A11 | **陀螺仪（gyro）。** `InputDevice.getSensorManager()` 暴露附属于手柄的传感器 **[docs]**。是否有掌机在这里暴露陀螺仪未知 **[verify]**。PS5 会为 DualSense 发送体感数据。 | 无 | 以后再说。仅当有设备在这里显示陀螺仪时才做。 |
| A12 | **登录和配对需要输入文字。** PSN 登录和配对（pairing）PIN 需要键盘。用手柄操作的屏幕键盘取决于 OEM。 | 登录、配对 | 手机登录（路线图第 10 项）。在此之前，登录用触屏。 |

### 完成标准

在一台 Snapdragon 865 设备和一台 8 Gen 2 设备上：只用内置按键打开 App、选择主机（console）、游玩并
退出。能感到震动。1080p60 下 30 s 内 0 丢帧。测量延迟测试并与一台 Android 手机的结果并列记录
（feature-specs 没有规定各平台的数值）。在 A12 落地前，登录可以用触屏。

---

## 2. Windows 掌机

依赖 `docs/windows-client-plan.md` 做到第 4 阶段，即 App（视频后端从未在 Windows 上运行过）。
本节只补充掌机在此之上需要的内容。

### 设备

| 设备 | APU | 屏幕 | 来源 |
|---|---|---|---|
| ROG Xbox Ally X | Ryzen AI Z2 Extreme | 7" 1920×1080 IPS, 120 Hz, VRR | **[docs]** [ASUS](https://rog.asus.com/content/rog-xbox-ally/) |
| ROG Xbox Ally | Ryzen Z2 A | 同上 | **[docs]** 同上 |
| Legion Go 2 | Z2 Extreme 或 Z2 | 8.8" 1920×1200 OLED, 144 Hz, VRR | **[press]** |
| Legion Go S (Windows) | Z2 Go 或 Z1 Extreme | 8" 1920×1200 LCD, 120 Hz, VRR | **[press]** |
| MSI Claw 8 AI+ | Intel Core Ultra 7 258V (Lunar Lake) | 8" IPS | **[press]** |

据报道 Z2 A 和 Z2 Go 是较老的 RDNA 2 芯片 **[press]**。它们能否做 HEVC Main10 解码
是 **[verify]**。按 `windows-video-backend.md` 已有的计划在运行时探测
（对 `HEVC_VLD_MAIN10` 调用 `CheckVideoDecoderFormat`），不行就回退到 H.264。

### Xbox 模式

Windows 11 24H2 及以后有“Xbox 模式”，一个面向掌机的全屏外壳 **[docs]**
（[Microsoft](https://support.microsoft.com/en-US/servicing/os/windows/docs/2025/10/windows-gaming-full-screen-experience)）：

- Win32 App 可以在其中运行。App 能全屏就会全屏。同一时间只显示一个窗口，
  多窗口 App 可能只显示最新的那个窗口。这一点很重要：计划中游戏有自己的窗口，
  与游戏库分开。游戏窗口必须干净地接管画面，关闭它时必须回到游戏库 **[verify]**。
- 长按 Xbox 键会打开任务视图，它会占用摇杆、LB/RB 和 A **[docs]**。
  所以 PS 键不能映射到 Xbox 键。把 PS 映射为组合键或长按 View 键，就像 iPad
  对 Menu 键的做法。
- 开启“启动时进入 Xbox 模式”时，后台进程会受限 **[docs]**。没关系，因为我们
  只在前台串流。
- Win32 App 如何进入 Xbox App 的游戏库：没有文档 **[verify]**。运行并不要求 MSIX 和
  应用商店 **[docs，据文档未提及]**。

微软针对 GDK 游戏的掌机指南（已归档，但仍是唯一一份）**[docs]**
（[handheld guidance](https://learn.microsoft.com/en-us/gaming/gdk/docs/gdk-dev/pc-dev/handheld/handheld-guidance)）：

- 一切都必须只用手柄就能操作。
- 用 `RtlGetDeviceFamilyInfoEnum` → `DEVICEFAMILYDEVICEFORM_GAMING_HANDHELD` 检测掌机。
- 1080p 下文字至少 14 px 高，建议 18 px。
- 只用手柄按键图标。
- 手柄键盘：`CoreInputView::TryShow(CoreInputViewKind::Gamepad)`。它能否在
  普通 Win32 HWND 上工作是 **[verify]**。如果不能，登录就走手机流程（路线图第
  10 项，“用手机配对”）。反正那是更好的路线。

### 对 Windows 计划的补充

| # | 内容 | 原因 |
|---|---|---|
| W1 | 游戏库 UI 从第一天起就为手柄设计。 | 关系到“游戏库窗口，尚未决定”这个问题：无论用什么工具包，都需要用手柄做焦点导航。在第 4 阶段选定工具包之前要权衡这一点（Windows 计划里写的是第 3 阶段，是笔误）。 |
| W2 | PS 键的映射要避开 Xbox 键。 | 任务视图占用了它 **[docs]**。 |
| W3 | 绝不对接收、解码、音频或送显（present）线程（thread）设置 EcoQoS。对它们使用 MMCSS，正如 `architecture.md` 已经写的。 | Eco 会选择能效核心和频率 **[docs]**（[QoS](https://learn.microsoft.com/en-us/windows/win32/procthread/quality-of-service)）。 |
| W4 | 只有手柄输入时保持 High QoS。 | 用电池时，一段时间没有用户输入后，前台 App 可能降到 Medium QoS **[docs]**。手柄输入算不算数未知。显式让进程退出节流（在 control mask 中设 `PROCESS_POWER_THROTTLING_EXECUTION_SPEED`，在 state mask 中清除）。这能否抵御因无人在场而降级是 **[verify]**。 |
| W4b | 串流期间保持屏幕和系统唤醒。 | 在会话期间持有一个 `PowerSetRequest`（要求 display 和 execution）**[verify]**。这不会改变 QoS。 |
| W5 | 睡眠后恢复时重连。 | 现代待机在用电池时会让网络静默 **[docs]**（[network](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/modern-standby-network-connectivity)）。会话届时已经超时。使用 `architecture.md` 中引擎（engine）的 `suspend`/`resume` 生命周期，它已设计但尚未在 `rp-core`/`rp-ffi` 中实现。 |
| W6 | 撕裂式送显保持为默认。 | 上面的 AMD 掌机屏幕支持 VRR **[press]**，但撕裂不等于 VRR，`windows-video-backend.md` 也没有就 VRR 做任何承诺。VRR 是否会在我们的 HWND swap chain 上生效，要用延迟测试来 **[verify]**。 |
| W7 | 内置手柄走 GameInput。 | `windows-client-plan.md` 选了 GameInput，而 `architecture.md` §4 仍写着 SDL3：要更新 §4。它们以什么形式出现（XInput 式还是 HID、vendor id、震动）未知 **[verify]**。Legion Go 的可拆卸手柄和 FPS 模式需要在设备上检查。 |

### 完成标准

Windows 计划第 4 阶段（App）完成后，在一台 Z2 Extreme 掌机上从 Xbox 模式启动并只用
内置按键游玩，达到第 2 阶段的数值：解码到上屏在预算内、30 s 内 0 丢帧、
能感到震动。

---

## 3. SteamOS 掌机

需要 Linux 客户端。`architecture.md` §4 已经选定 VAAPI 或 Vulkan Video、Vulkan 送显、
SDL3 手柄、PipeWire 音频和 Flatpak。这些都还没写。

### 设备

| 设备 | APU | 屏幕 | 来源 |
|---|---|---|---|
| Steam Deck LCD | Zen 2 / RDNA 2, 8 CU | 1280×800, 60 Hz | **[docs]** [Valve](https://www.steamdeck.com/en/tech/deck) |
| Steam Deck OLED | 同上，6 nm | 1280×800 HDR OLED，最高 90 Hz，峰值 1000 nits | **[docs]** [Valve](https://www.steamdeck.com/en/oled) |
| Legion Go S (SteamOS) | Z2 Go **[press]** | 8" 1920×1200, 120 Hz | **[press]** |

当前稳定版 SteamOS 是 3.9 **[docs]**（[news](https://www.steamdeck.com/news)）。

Deck 的屏幕是 16:10、1280×800。1080p 串流会被缩小。在 Deck 上向主机请求 720p。
这样要解码的数据更少，在这块屏幕上画面看起来一样。

### 已知情况

- **游戏模式在 gamescope 中运行 App**，它通过 Xwayland 经 Wayland 接收帧（frame）
  **[docs]**（[gamescope README](https://github.com/ValveSoftware/gamescope/blob/master/README.md)）。
  它自带的帧率限制器默认关闭。它如何对待我们的送显模式，以及非 Steam App 能否获得 HDR，都是 **[verify]**。
- **输入：** 在 Linux 上，Steam Input 通过一个驱动把内置按键作为模拟手柄提供给非 Steam App
  **[docs]**
  （[Steam Input](https://partner.steamgames.com/doc/features/steam_controller/steam_input_gamepad_emulation_bestpractices)）。
  SDL3 能看到这个手柄。陀螺仪和触控板只会以鼠标模拟的形式到达非 Steam App，除非
  它使用 Steam Input API。不要通过 hidraw 直接打开 Deck 的手柄。那会与 Steam Input
  冲突 **[verify]**。
- **解码：** 通过 Mesa 走 VAAPI。Flatpak 运行时的 Mesa 是否有 HEVC VAAPI，以及
  RADV 的 Vulkan Video H.265 是否对 Deck 的 GPU（VCN 3）默认开启，都是 **[verify]**。将其默认开启的
  Mesa 合并请求只覆盖 VCN 4 **[docs]**
  （[MR 30837](https://gitlab.freedesktop.org/mesa/mesa/-/merge_requests/30837)）。先从
  VAAPI 开始。写后端之前，在 Deck 上的 Flatpak 内检查 `vainfo`。
- **文字输入：** 没有已知的 API 能让非 Steam App 唤出 Steam 的屏幕键盘
  **[verify]**。和 Windows 一样，用手机登录。
- **睡眠：** 未知。假定会话会断开，恢复时重连，和 Windows 一样。

### 顺序

0. 在桌面模式下的 Deck 上，在 `org.freedesktop.Platform` 内运行 `vainfo` 和 `vulkaninfo`。
   这决定用 VAAPI 还是 Vulkan Video。
1. Linux 上的 `rp play`：解码、送显、SDL3 输入、PipeWire 音频。先桌面模式，再
   游戏模式。
2. App 外壳（工具包与 Windows 的一起选定，W1）。
3. 在 Flathub 上发布 Flatpak。然后是游戏模式这一步：作为非 Steam 游戏添加，并配上手柄
   布局。

### 完成标准

完成顺序第 3 步之后：App 从 Flathub 安装，在 Steam Deck 上从游戏模式启动，并
只用内置按键游玩。在 OLED 的 90 Hz 屏幕上串流 720p60，30 s 内 0 丢帧，
能感到震动。

---

## 三者共通

- **手机登录**（路线图第 10 项）让每台掌机都不再需要文字输入。在 Windows 和 Linux 外壳之前
  先做它。
- **纯手柄 UI 规则：** 指南规定的 1080p 下 14/18 px 文字下限、用图标而非字母、
  每个操作都能用十字键和确认/返回到达。Android 已经满足其中大部分。
- **会话总结：** 把“设备过热”（Android 热状态，Windows 和 Linux 以后再做）加入
  可能原因。

## 待解决的问题

- 每台 Android 掌机把震动路由到哪里（A1）。需要设备。
- Win32 App 能否加入 Xbox App 的游戏库。
- gamescope 对非 Steam App 是否遵从 immediate 或 mailbox 送显，以及是否
  透传 HDR。
- Flathub 的 Mesa 是否有 HEVC VAAPI。
