# 串流画面改用 egui 绘制（Mac）

## 为什么

macOS 只有在全屏、且 Metal 图层上面没有任何会绘制内容的图层时，才把画面直接交给屏幕（direct to display）。实测（2026-12-13，120 Hz 内建屏，App 日志的 commit→上屏耗时）：

| 状态 | 耗时 |
|---|---|
| 串流栏显示（SwiftUI 图层盖在视频上） | 约 21 ms |
| 串流栏隐藏 | 约 9 ms |

把串流画面上的所有界面画进视频帧自己的 drawable，图层树里就只剩视频这一层，串流栏、菜单显示时也能保持直出。

范围：只做 Mac。iPad 和 iPhone 由系统硬件叠加层合成，继续用 SwiftUI。

## 结构

```
Swift（StreamView、VideoLayerView）
  │ 状态：要显示什么、文案（已本地化）、数值（已格式化）──► overlay_set_state(OverlayState JSON)
  │ 输入：鼠标移动、按下、抬起、滚轮、离开               ──► overlay_push
  ◄── 操作：按钮 id（"end"、"quality.sharp"、"mute"……）── OverlayActions 回调
rp-app overlay/link.rs  进程级的收件箱；有变化时经 rp-media 的 overlay::changed 唤醒节奏线程
rp-app overlay（2026-12-13 从 rp-media 移来；rp-media 的 apple/overlay.rs 只剩 Overlay 特征和变化标记）
  ui.rs     按 State 用 egui 画，手工排版，1:1 对齐原 SwiftUI
  paint.rs  egui 网格 → Metal，画进同一个 drawable；HDR 时换算到 PQ、203 尼特
  bar.rs    串流栏，按 macOS 15 的样子：72% 黑的胶囊底板，磨砂的状态和电量胶囊，14% 白的圆形按钮
  玻璃      drawable 是 framebufferOnly，不能回读：有玻璃时 present.rs 把视频按 1/4 分辨率再画一次，
            paint.rs 做两遍横竖高斯模糊（每遍 sigma 4 像素），玻璃面板按屏幕位置从中取样
  fonts.rs  运行时加载系统的 SF Pro、SF Mono、苹方（苹方经 CoreText 按名字查找）
present.rs 每帧视频画完后画浮层。浮层有变化、而画面已 50 ms 没有新帧时（暂停、卡住），
           节奏线程用最新解码的一帧重画一次，最快 16 ms 一次；这种重画不计入帧数统计。
           还没有第一帧时（连接中）无从重画：连接画面移进浮层时改用黑底。
           显示链路模式（display link）下浮层只随视频帧更新。
```

原则：

- Swift 只负责状态和执行操作；Rust 只负责画和命中测试。文案的本地化仍走 `Localizable.xcstrings`。
- SF Symbols 图标由 Swift 渲染成图片，按名字缓存后传给 Rust（苹果允许在苹果平台 App 中这样使用）。
- 无障碍：egui 画出来的控件 VoiceOver 读不到。Swift 端保留透明的无障碍元素，和 egui 里的控件一一对应。

## 阶段

| 阶段 | 内容 | 状态 |
|---|---|---|
| 1 | 渲染器、字体、Metal 风格性能监视器 | 已完成 |
| 2 | 交互基础：rp-ffi 浮层接口（`overlay_set_state`、`overlay_push`、`overlay_set_actions`、`overlay_wants_pointer`）、鼠标转发、画面停住时单独重绘 | 已完成 |
| 3 | 毛玻璃材质；串流栏（主机状态、电量、音量菜单、PS 键、快捷菜单、画中画、固定、关闭） | 已完成，颜色待截图校准 |
| 4 | 性能监视器另两种样式（紧凑、详细，monitor.rs） | 已完成 |
| 5 | 快捷菜单：统计面板、按键指南、画面菜单（画质、码率、色彩、增强、适配）、按钮面板（quick.rs、menu.rs） | 已完成 |
| 6 | 连接动画、重连提示、画质切换过渡、提示条、详情面板 | |
| 7 | 删除 Mac 上对应的 SwiftUI 视图；直出实测 | |

每个阶段：单元测试和 GPU 读回测试 → 门禁 → 和原 SwiftUI 截图对比 → 提交。

## 已知差异

- 串流栏的详情面板、音量菜单、结束菜单已由 egui 绘制（popover.rs：带箭头的磨砂面板，菜单行悬停高亮，点外面收起）。还不支持键盘：Esc 收不起，方向键选不了行。
- 所有菜单共用 menu.rs：子菜单在行旁展开，图标栏或勾选栏，圆形按钮排（按钮面板），可置灰的行，选后不关的行，向上或向下弹出。PopMenu 用“瞄准三角形”判断指针是不是正奔向子菜单；这里简化为指针在另一行停 0.25 秒才切换。
- 快捷菜单（quick.rs）：没有原来的“升起”入场动画；Esc 由 SwiftUI 里一个看不见的按钮接住，菜单打开时也会直接关掉整个快捷菜单。
- 串流栏出现的第一帧不显示：egui 的 Area 第一次出现时只量尺寸。
- 「ms · fps」的数字用 SF Pro 的默认数字，不是等宽数字：egui 不支持 OpenType 特性。

- Liquid Glass 的折射、高光是系统私有效果，只能近似：模糊 + 半透明着色 + 边缘高光。
- SF Symbols 的替换动画（`contentTransition(.symbolEffect)`）用淡入淡出代替。
- 系统悬停提示（`.help`）改成 egui 自绘的提示框。
