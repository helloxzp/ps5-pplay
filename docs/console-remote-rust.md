# ConsoleRemote 参考设计与 Couchjet 的 Rust 实现

参考对象为 ConsoleRemote 29.0.3 的本地分析资料。材料列出了类型、字段、着色器入口和部分行为。下文的时间阈值、队列策略和统计方法由 Couchjet 实现，不能从字段名推断两个客户端算法相同。

## 第一阶段 · 调度与实际显示时间

```mermaid
flowchart LR
  subgraph 之前
    A[解码完成] --> B[按帧间隔平滑估算] --> C[相对上次回调选刷新时刻]
  end
  subgraph 当前
    D[解码完成] --> E[8 个间隔识别 30 或 60 FPS] --> F[按理想播放时间选择显示刷新]
    F --> G[Metal 提交]
    H[Mac 默认 direct] --> G
    G --> I[有效 presentedTime] --> J[视频帧率窗口及延迟分位数]
  end
```

- `FramePresentationScheduler` 对应 `rp-media/src/pace.rs` 的 `LinkPacer`。按理想帧周期累积目标，保留 90Hz 显示 60 FPS 时的半刷新余量。长时间落后时重新定位。重复或非有限的回调时间不推进队列。
- `TPresentationFrameRateEstimator` 对应 `rp-media/src/presentation.rs`。调度采用解码到达时间。诊断基于 Metal 报告的显示时间，计入生成帧，排除只重绘菜单的帧。连续间隔超过 500ms 时重新开始统计窗口，因而极长停顿应结合丢帧计数分析。
- `RP_STATS_LOG=1` 的 `display` 行报告最近完整窗口 FPS、累计最小值、最大值和窗口数。玻璃延迟 P50/P95 使用现有一秒直方图，桶宽 1ms，只计带解码时间的原始视频帧。FPS 窗口与直方图窗口不保证对齐。面板原有的提交帧率仍保留。
- macOS 默认走 direct。选择 `RP_MEDIA_PRESENT=link` 才会进入 DisplayLink 调度，当前这条路径不执行插帧。隐藏时清理旧队列，恢复时主动唤醒，避免等待轮询超时。

### 本地复测

用有权使用的 H.265 Annex-B 录像替换路径，分别运行 30、60 FPS。用 `screen max` 检查窗口位置，另用显示回调确认刷新间隔。测试帧率切换和 90Hz 用模拟时钟。

```sh
cargo test -p rp-media --lib link_
cargo test -p rp-media --lib presentation::
RP_MEDIA_MAX_DRAWABLES=3 RP_MEDIA_PRESENT=link RP_MEDIA_LINK_FPS=120:120:120 \
  cargo run --release -p rp-media --example play_clip -- clip.h265 --fps 60 --seconds 15
```

另加 `--hide-at 3 --show-at 5` 验证恢复。对比时保留 submitted、presented、on_glass、glass_zero、dropped 及 skipped_hidden。dropped 为零仍可能有窗口关闭时未报告的帧或显示时间戳为零的帧。

## 第二阶段 · macOS Metal 运动补偿

在 Mac 的「设置 → 画面」打开「流畅动态」启用 30→60。检测到 120Hz 屏幕后可再打开「最高 120 帧（实验性）」允许 60→120。将播放窗口移到 60Hz 屏幕时，恢复只为 30 帧游戏补帧。只处理 8 位视频范围 NV12，HDR 和全范围素材继续播放原帧。

```mermaid
flowchart TD
  A[解码后相邻两帧] --> B{重复、静止或切镜头}
  B -->|是| C[跳过插值]
  B -->|否| D{有可用系统插帧器}
  D -->|是| E[VideoToolbox 插帧]
  D -->|否| F[Metal 每 8×8 块估计中点位移]
  F --> G[按置信度重建亮度和色度]
  G --> H[修复静止细节]
  E --> H
  H --> I[GPU 共享事件与定时提交]
```

Metal 路径在 `midpoint.metal` 中从中点向两侧对称搜索，按 4、2、1、0.5 像素逐级细化。匹配不可靠时保留前一帧的局部像素。Rust 管理纹理、输出像素池和提交时间。原帧延迟均值只用有计时数据的帧作分母。运动很快、重复纹理、遮挡和透明文字仍需人工检查。

本机 120Hz 屏幕上的 1080p SDR 合成片段回放中，30 FPS 经识别后达到 60 FPS，60 FPS 开启高帧率后九个完整窗口为 115～120 FPS。普通 60 FPS 与插帧时解码到上屏分别约 19ms 和 40ms。窗口合成、硬件负载和内容会影响结果。测试未连接主机。

## 后续分阶段验收

| 参考模块 | 仓库已有基础 | 下一项差异验证 |
| --- | --- | --- |
| FrameInterpolator、VTMetalTimingBridge | apple/framegen.rs、motion.rs 和现有 HUD 保护 | 以真实游戏录制检查快速横移、文字轮廓和场景切换 |
| HDRSpatialScaler、纹理缓存 | upscale.rs、Apple Metal 渲染器 | 在相同输入上对比 HDR 亮度、静态文字和每帧 GPU 时间 |
| TAudioPlayer、PCMResampler | rp-audio 与平台播放后端 | 注入已知 ppm 偏移，记录队列深度、欠载和恢复时间 |
| 拥塞控制、FEC、控制器反馈 | rp-proto、rp-core、rp-net | 用录制轨迹验证丢包和乱序恢复，再单独做实机输入验证 |

## 第三阶段 · Wi-Fi 跨帧乱序与 UDP 接收容量

参考本地《串流延迟分析》2.5 的乱序、FEC、拥塞反馈与接收缓冲策略。阈值依据本地链路记录和延迟预算选定，未从参考应用提取。

```mermaid
flowchart TD
    Old[原来：下一帧首包] --> Fail[放弃未完成的上一帧]
    New[现在：下一帧首包] --> Test{同档相邻帧且上一帧仅差一个包}
    Test -->|否| Normal[原有组帧器]
    Test -->|是| Hold[暂存后帧最多四个包]
    Hold -->|原包或校验包及时到达| Recover[完成上一帧并按序交付]
    Hold -->|超过时间或容量| Normal
    Recover --> Normal
    Audio[音频及触觉] --> Independent[独立接收]
```

- 正常视频直通。只在可能救回上一帧时，按首个提前包的时间安排 1.5ms 截止点。更早的组帧截止点仍生效。实际唤醒受操作系统调度影响。超时或第五个不同包到达时按原逻辑继续，保留原始接收时间。1.5ms 无法掩盖上百毫秒的 Wi-Fi 中断。
- 会话建立时用协商码率和探测 RTT 估算接收容量。按 350ms 加两次 RTT 的数据量留两倍空间，目标限制在 4～8MiB，被拒绝时逐档回退。已足够大的套接字不缩小。接收容量不等于播放缓存。
- 原有拥塞报告继续按 200ms 周期发送。保持现有持续丢包降档机制，避免一次短暂抖动触发重连。未更改 PS5 协议、码率上限、音频策略和 Wi-Fi 系统配置。
- 在 `RP_STATS_LOG=1` 下检查 SO_RCVBUF 的 target、requested 和 actual（字节）。requested 为零表示沿用已有容量。每秒的 reordered 统计跨帧后仍拼好的帧，fec 统计经校验恢复且被接纳的帧。两者可能重叠。corrupt 和 concealed 用于区分损坏和参考链受影响的帧。网络 RTT、组帧时间和显示延迟要分别比较。
- `cargo test -p rp-core --lib stream::media_rx` 覆盖延后包、时限、容量、序号回绕和音频直通。`cargo test -p rp-bench` 验证回放一致性和热路径无分配。固定 H.264 用例新增 9 次 Poll 记录，组帧总时间仍为 670336 微秒。此用例没有跨帧恢复，收益要用专门的乱序用例或实机日志判断。

## 第四阶段 · 120Hz 插帧延迟

```mermaid
flowchart LR
    A[旧调度] --> B[对齐显示时钟并等待两个时隙] --> C[Metal 定时提交]
    D[60→120 新调度] --> E{中间帧还来得及吗}
    E -->|是| F[先提交中间帧] --> G[下一刷新提交原帧]
    E -->|否| H[优先提交原帧]
```

仅在开启最高 120 帧、显示器支持 120Hz、未判为 30 帧游戏时启用。调度时间以解码完成为基准，允许 2ms 抖动余量。中间帧剩余时间不足半次刷新或连续两次观测原帧上屏延迟超过 30ms 时，优先提交原帧。等待显示缓冲区的原帧也不会被这种中间帧顶掉。时间预算只限制客户端安排的等待，无法保证系统合成耗时。

本地 1080p60 HEVC 回放，内建 120Hz 屏、三缓冲、关闭垂直同步。两次旧调度和三次新调度各运行 10 秒。按每次回放的平均值再取平均，解码到上屏从 40.1ms 下降到 17.4ms，视频帧率窗口均值从 113.3 降到 108.6 FPS。新版本每次有 46～118 次 Metal 回调报告零时间戳，旧版为 9～34 次。此类提交没有可验证的上屏时间，可能未显示，不能从应用丢帧计数推断完整显示。以上只代表本地回放，未测手柄到画面延迟。
