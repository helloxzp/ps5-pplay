# Mac 版改用 Rust 实现

2026-12-13 决定：Mac 版 App 整体改用 Rust 原地重写。

## 范围

- **只做 Mac。** iPad 版已于 2026-12-25 删除。
- **小组件和快捷指令保留极薄的 Swift。** 桌面小组件（WidgetKit）和快捷指令（App Intents）只能用 Swift 写，这是苹果的限制。两者合计约 250 行，通过 `couchjet://` 链接唤起 Rust App。App 本体不再有 Swift。
- **原地替换。** 不并行做一个新 App，而是逐块把 Mac 上的 Swift 换成 Rust。迁移期间允许暂时缺功能。

## 现状（2026-12-13）

Swift 共约 1.9 万行，不含生成的 `couchjet_ffi.swift`。行数较多的文件：

| 部分 | 文件 | 行数 |
|---|---|---|
| 串流画面 | StreamView、QuickMenu、PopMenu、MiniWindow、PictureFit、VideoLayer、Toast | 约 5000 |
| 主机库 | Library、LibraryView、ConsoleDetail、ConsoleEditor、ConsoleTransfer、FirstRun | 约 2300 |
| 设置 | SettingsView、PictureOptions、ControllerOptions | 约 2100 |
| 手柄和输入 | Controllers、ButtonMap、PadFocus、BluetoothBattery | 约 2700 |
| 引擎桥接 | RustEngine、Engine、LANEngine、Pairing、Models、SessionSummary | 约 2400 |
| 外观 | Gloss、GlassCompat、Backdrop、Sheets | 约 1400 |
| App 服务 | CouchjetApp、Platform、Intents、UpdateNotice、DiagnosticsReport、LastCrash、PostHog、InstallCount、LocalNetworkAccess、VPN、PSNSignIn、UpdatesPage | 约 1900 |
| iPad 专用 | TouchPad、PictureInPicture | 约 900，不迁移 |

串流画面的绘制已经全部交给 egui（`crates/app/src/overlay`，见 `stream-overlay-egui.md`）。

## 架构

- **新 crate `crates/app`**：Mac App 的可执行文件。
  - 窗口和事件直接用 objc2 调 AppKit，不用 winit（2026-12-13 改）。串流窗口要直接控制标题栏、全屏选项、缩放吸附和直出，这些 winit 都隔了一层；cli 和 media 里也已有 objc2 窗口代码。以后做其他平台时，各平台的窗口层本来就要分开写。
  - 每个窗口一个 CAMetalLayer，egui 用 media 现有的 Metal 绘制器来画（`overlay/paint.rs`）。这样不引入 wgpu，串流窗口和其他窗口走同一套绘制。
  - 系统接口用 objc2 直接调用：AppKit（菜单、全屏、标题栏、Dock）、GameController（手柄）、AVFoundation（麦克风）、AuthenticationServices（PSN 登录）、UserDefaults、Network（本地网络权限）。
- **引擎直接调用。** engine、media、mic、psn 都在 Rust 进程内调用。ffi 只给 Android 用（Kotlin 绑定）。
- **界面全部在 `app`**（2026-12-13 从 media 移来）：串流浮层（`src/overlay`：串流栏、快捷菜单、弹窗、提示条、性能监视器、字体、Metal 绘制器）。media 只留一个窄接口 `apple::overlay`：一个「在这一帧画面上画」的 `Overlay` 特征，加一个「内容变了」的标记，用来唤醒节奏线程。media 不再依赖 egui。
- **文案**：在构建时读取 `crates/app/Localizable.xcstrings`，生成 Rust 的中英文文案表。
- **设置**：继续存在 UserDefaults 里，使用相同的键名。用户升级后原有设置保留。
- **打包**：用脚本把 Rust 可执行文件组装成 `Couchjet.app`，包括 Info.plist、权限声明（entitlements）、图标，并放入由 Xcode 构建的小组件和快捷指令扩展，然后统一签名。

## 阶段

每个阶段都能单独测试、提交。完成一个阶段，就删掉 Mac 上对应的 Swift。

0. **骨架**：`app` 能打开一个窗口，用 egui 绘制；能打包成 `.app` 并签名启动；SF Symbols 改由 Rust 渲染。
1. **主机库**：主机列表、发现、唤醒、状态、主机详情、编辑、导入导出、首次启动引导。
2. **配对和 PSN 登录**：PIN 配对、PSN 网页登录。
3. **串流窗口**：把 StreamView 的状态、计时和动作处理搬进 Rust。浮层直接读取引擎状态，不再经过 JSON。另外包括连接、重连和失败画面，以及小窗。
4. **手柄和输入**：GameController、按键映射、手柄焦点导航、键盘鼠标捕获、手柄电量、麦克风。
5. **设置**：设置窗口、画面选项、手柄选项。
6. **App 服务**：菜单栏、Dock、更新提示、诊断报告、崩溃上报、统计、本地网络权限、VPN 检测、快速启动，以及唤起 App 的 `couchjet://` 链接。
7. **收尾**：从 Mac 目标里去掉所有 Swift。Xcode 工程只保留 iPad、小组件和快捷指令。

## 进度

### 第 0 阶段（2026-12-13）

`crates/app` 已建好，可执行文件名为 `couchjet`：

- `couchjet <主机地址> <配对文件>`：连接主机串流，配对文件用 `rp` 的（`~/.config/pplay/<id>.regist`）。
- `couchjet --clip <文件.h265>`：循环播放本地片段，不连接主机，用来检查窗口和浮层。
- `crates/app/bundle.sh`：打包成 `tmp/app/PPLAY.app`，临时签名。暂用独立的包标识 `dev.couchjet.rs`，与现有 App 并存；第 7 阶段换成 `dev.couchjet.app`。

窗口（`src/mac/window.rs`）：

- 没有系统标题栏，窗口按钮由浮层画在画面里，画面上方不盖任何东西，窗口模式也能直出。
- 顶部 28 点可拖动窗口。
- 全屏时彻底隐藏菜单栏和程序坞。
- 拖动缩放时窗口固定为 16:9（`setContentAspectRatio`），最小 1280×720。
- 进出全屏的动画期间不画浮层。
- 左键点击切换串流栏，右键暂时只显示串流栏。

SF Symbols 由 Rust 用 AppKit 渲染（`src/mac/symbols.rs`）。

### 第 7 阶段（2026-12-25）：删除 Swift 的 Mac 版和 iPad 版

- `apps/apple` 整个删除：两个 App、小组件、快捷指令、Sparkle 更新、Xcode 工程和 Swift 测试。旧代码在 git 历史里。
- 一起删掉只为它们存在的 Rust 代码：ffi 的浮层和画中画接口、media 的 `pip.rs`。
- 文案表搬到 `crates/app/Localizable.xcstrings`，图标底图搬到 `tools/banner/Background.png`。

还没做：

- PPLAY 还没接入 `release.yml`：发版不再包含 Mac 包，Sparkle 更新源也不再更新。
- PPLAY 没有桌面小组件和快捷指令；包标识仍是 `dev.couchjet.rs`。
