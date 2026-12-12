# Takion 传输与音视频接收路径

范围：Takion UDP 传输、音视频（AV）包（packet）格式、帧（frame）组装、前向纠错（FEC）、丢包（loss）上报、拥塞（congestion）与反馈包，以及每一处会增加延迟（latency）的等待/缓冲。会话/ctrl 握手（handshake）、加密内部细节、PSN 和解码不在本文范围内。

约定
- "INFERRED"（推断）标记未在硬件上确认的结论。
- 除非另有说明，所有多字节字段（field）都是大端（big-endian）（网络字节序，`htons/htonl`）。偏移（offset）从 UDP 数据报（datagram）的第 0 字节算起。
- 序号（sequence number）比较采用序列号算术：当 `b-a`（在更宽的有符号类型中）落在 `(0, 2^(bits-1))` 内时 `lt(a,b)` 为真；恰好相差半个空间时 lt 和 gt 都为假。需为 u16 和 u32 各实现一份。

---------------------------------------------------------------------------------------------------

## 1. Takion 连接与控制传输

### 1.1 传输基本事实
| 项目 | 值 |
|---|---|
| 协议 | 一个 UDP 套接字，`connect()` 到主机（console） |
| 主机端口 | 9296 |
| 协议版本 | PS5 为 12，PS4 为 9（7 为旧版，仍可解析） |
| 接收缓冲区 | 每个数据报 1500 字节；更大的数据报会被截断 |
| SO_RCVBUF | `0x19000`（102400） |
| MTU | 在 Takion 之外协商（网络测试，见 feature-specs.md）；回退值 in=out=1454，rtt 1000 us，dontfrag 关闭 |
| 大消息分片 MTU | `min(mtu_in, mtu_out) - 50`；第一个分片 `mtu-26`，之后的分片 `mtu-25` 个载荷（payload）字节 |
| DF 位 | 可选（`ip_dontfrag`），按平台设置 |
| 通告的接收窗口 | `a_rwnd = 0x19000` |
| 流 | 出站 0x64，入站 0x64 |

其设计“与 SCTP 非常相似，见 RFC 4960”（"VERY similar to SCTP, see RFC 4960"）。术语（tag、cookie、TSN、cumulative ack、gap ack blocks、a_rwnd）沿用 SCTP 的。

### 1.2 包基本类型（第 0 字节的低半字节，掩码 0x0f）
音视频包第 0 字节的第 4 位（0x10）= `uses_nalu_info_structs`。

| Id | 名称 | 方向 | MAC 偏移 | key_pos 偏移 |
|---|---|---|---|---|
| 0 | CONTROL（类似 SCTP 的块（chunk）） | 双向 | 5 | 9 |
| 1 | FEEDBACK_HISTORY | 客户端->主机 | 8（见 5.2） | 4 |
| 2 | VIDEO | 主机->客户端 | 0xa | 0xe |
| 3 | AUDIO（以及触觉反馈，v12） | 主机->客户端 | 0xa | 0xe |
| 4 | HANDSHAKE | 代码中未使用 | - | - |
| 5 | CONGESTION | 客户端->主机 | 7 | 0xb |
| 6 | FEEDBACK_STATE | 客户端->主机 | 8 | 4 |
| 8 | CLIENT_INFO | 代码中未使用 | - | - |

GMAC 大小为 4 字节，加密块大小 16。收到其他任何类型的包都会记录日志并丢弃。FEEDBACK_* 只发送，从不解析。

### 1.3 CONTROL 包布局（第 0 字节 = 0x00）
由 `takion_write_message_header` 构造，开头的类型字节由调用方添加。

```
off  size  field
0x00 1     base type = 0 (CONTROL)
0x01 4     tag            (sender writes the PEER's tag: tag_remote; receiver requires == its own tag_local)
0x05 4     GMAC           (zero while computing; filled by the packet MAC)
0x09 4     key_pos (low 32 bits of the GCM key position; zeroed during GMAC computation)
0x0d 1     chunk_type
0x0e 1     chunk_flags
0x0f 2     length = payload_len + 4      (SCTP-style: includes the 4 chunk-header bytes)
0x11 ...   chunk payload (payload_len bytes)
```
解析检查：datagram-1 >= 0x10；`tag == tag_local`；`(datagram_len - 1) == length + 0xc`，即 `datagram_len == length + 0xd`；`payload_len = length - 4`。

GMAC 的 key_pos 处理：对 CONTROL 和 CONGESTION，计算 GMAC 时把 4 字节的 key_pos 字段清零，算完后再恢复；对 VIDEO/AUDIO 则不清零。发送路径在发送前一刻计算 GMAC；接收路径重新计算包的消息认证码（MAC）并比较 4 个字节；不匹配时丢弃该数据报并记录日志。若 `gkcrypt_remote == NULL`，则**不**检查 MAC；此时视频/音频会被“推迟”（最多 32 个包），直到设置好加密。
`key_pos` 通过一次密钥（key）状态请求（request），从 32 位字段重建为 64 位。音视频载荷在 `key_pos + 16` 处解密（decryption），即在重排队列分发之后。

### 1.4 块类型


| Id | 名称 | 载荷 |
|---|---|---|
| 0 | DATA | seq(4) channel(2) zero(2) [data_type(1)] user_data |
| 1 | INIT | 0x10 字节 |
| 2 | INIT_ACK | 0x10 + 0x20 字节 |
| 3 | DATA_ACK | 0x0c + 4*gap_blocks |
| 0xa | COOKIE | 0x20 字节 |
| 0xb | COOKIE_ACK | 空 |

### 1.5 握手（INIT / INIT_ACK / COOKIE / COOKIE_ACK）
在 Takion 线程上先于其他一切运行（线程入口 1097-1108）。

之前的本地状态：`tag_local = random32`，`seq_num_local = tag_local`，`tag_remote = 0`。

1. **INIT**（客户端（client）->主机），共 0x21 字节（`1 + 0x10 + 0x10`）。头部（header）：tag 字段 = `tag_remote` = **0**，key_pos 0，chunk_type 1，flags 0，length 0x14。载荷：
   ```
   0x11 4  tag            = tag_local
   0x15 4  a_rwnd         = 0x19000
   0x19 2  outbound_streams = 0x64
   0x1b 2  inbound_streams  = 0x64
   0x1d 4  initial_seq_num  = seq_num_local (= tag_local)
   ```
   原样发送（无 MAC）。测试确认了数据报大小 `1+0x10+0x10` 以及位于偏移 `1+0x10` 的 tag。
2. **INIT_ACK**（主机->客户端）：期望恰好一个 >= 0x41 字节（`1+0x10+0x10+0x20`）的数据报；接收缓冲区就是这么大，所以更大的数据报会被截断。头部 tag 必须等于 `tag_local`。要求 chunk_type 2 且 chunk_flags 0。载荷：`tag(4) a_rwnd(4) outbound(2) inbound(2) initial_seq_num(4) cookie[0x20]`。
   - 若远端 `tag == 0` 则拒绝。
   - 若 `outbound==0 || inbound==0 || outbound > 0x64 || inbound < 0x64` 则拒绝。
   - `tag_remote = init_ack.tag`，并且**初始期望的数据 seq_num 是 `tag_remote`，而不是 `initial_seq_num`**（909 行有被注释掉的另一种写法）。
   - 数据重排队列以该值为起点创建，共 16 个条目。
3. **COOKIE**（客户端->主机）：0x31 字节：头部 tag = `tag_remote`，chunk_type 0xa，flags 0，length 0x24，载荷 = 原样的 32 个 cookie 字节。原样发送。
4. **COOKIE_ACK**：数据报缓冲区为 `1+0x10`=0x11 字节。若字节 0xd（块类型）是 INIT_ACK（重复包），则改为读取下一个数据报。要求 CONTROL、tag 匹配、chunk_type 0xb、flags 0、载荷为空。
5. 发送缓冲区线程启动后发出 `CONNECTED` 事件。

重试/超时（timeout）：每次等待 INIT_ACK 和 COOKIE_ACK 的时长为 `TAKION_EXPECT_TIMEOUT_MS = 5000`；INIT 和 COOKIE 各最多重发 `MAX_CONNECT_RESEND_TRIES = 3` 次。最坏情况每个阶段约 15 s。过期/错误的数据报会以错误中止本次尝试（不跳过），上面的重复 INIT_ACK 情况除外。

可选的 PSN 套接字前置步骤：`takion_read_extra_sock_messages` 在握手前排空共享套接字，最长 1000 ms，以 200 ms 为一个 select 时间片。

### 1.6 DATA 块（可靠的控制消息（message），chunk_type 0）
头部标志：发送方传入 `chunk_flags`（普通 protobuf 消息为 1，“大”消息的第一个分片为 0）。接收方在 flags != 1 时只发出警告。

```
0x00 1  base type 0
0x01 4  tag  = tag_remote
0x05 4  GMAC
0x09 4  key_pos
0x0d 1  chunk_type = 0
0x0e 1  chunk_flags
0x0f 2  length = (9 + data_len) + 4          [first/normal segment]
0x11 4  seq_num            (TSN; starts at tag_local, +1 per DATA sent)
0x15 2  channel            (1 = ctrl/heartbeat/big, 2 = IDR/corrupt-frame requests)
0x17 2  zero
0x19 1  data_type          0=protobuf, 7=rumble, 9=pad info, 11=trigger effects
0x1a .. user data
```
`send_message_data_cont`（后续分片）省略 data_type 字节：载荷头部为 8 字节，`length = 8 + data_len + 4`。发送方：推进 key_pos，从一个互斥锁保护的计数器取 seq_num，发送路径计算 GMAC，然后把实际发送的字节原样推入发送缓冲区。
注意一次 DATA 发送的 key_pos 推进量是 `data_size + (data_size % 16)`，这并不是向上取整；只有在需要逐字节兼容的密钥位置时才需复现。INFERRED：是协议的一个怪癖。

接收：
- 载荷 < 9 字节则拒绝。`seq_num = u32 @ payload+0`，`channel = u16 @ payload+4`，`zero_a = u16 @ payload+6`（非零时警告），`data_type = payload[8]`。
- 包被推入 `data_queue`（u32 重排队列，16 个条目，丢弃策略 END）。然后 `takion_flush_data_queue` 取出所有按序的条目，发出 `DATA` 事件（未知 data_type：记录日志并丢弃，1410-1417），如果取出了任何条目，就**立即为最后取出的 seq 发送一个 DATA_ACK**。不存在延迟确认（ACK）定时器。
- 窗口外的包（超前队首 >= 16）被丢弃（END 策略），依赖主机重传（retransmission）。旧包/重复包被丢弃。

### 1.7 DATA_ACK 块（chunk_type 3）
发送：控制包，flags 0，载荷 0xc，length 0x10。该包是一个完整的 `1+0x10+0xc` = 0x1d 字节控制数据报：
```
0x11 4  cumulative_seq_num  = last in-order DATA seq pulled
0x15 4  a_rwnd              = 0x19000
0x19 2  gap_ack_blocks = 0
0x1b 2  dup_tsns       = 0
```
接收：要求载荷恰好为 `0xc + 4*gap_ack_blocks`（实际上要求缓冲区恰好为 0xc，所以只有 gap_blocks=0 能通过；INFERRED）；`dup_tsns != 0` 只发出警告。然后发送缓冲区移除所有 `seq <= cumulative`（序列号比较）的条目。gap-ack 块不用于选择性确认。每个被确认的 seq 发出一个 `DATA_ACK` 事件。

### 1.8 可靠发送缓冲区与重传时序

| 常量 | 值 |
|---|---|
| 重传（resend）超时 | 距上次发送 200 ms |
| 非空时的唤醒周期 | 100 ms（`RESEND_TIMEOUT/2`） |
| 每个包的最大重传次数 | 25，之后放弃并丢弃该包（在本地确认它，这也会丢弃所有更小的 seq） |
| 容量 | 1024 个包；超出后推入失败，返回 OVERFLOW（包被释放） |
| 推入重复 seq | 拒绝 |

机制：专用线程；为空时无超时等待，在推入第一个包时被唤醒；非空时每 100 ms 唤醒一次，对任何 `now - last_send_ms > 200` 的包，用保存的原样字节（已计算过 MAC）通过原始发送进行重传。因此实际重传延迟为 200 到约 300 ms（分辨率 100 ms），是固定的 RTO，没有退避，也没有 RTT 估计（INFERRED，依据是没有相关代码）。
只有 DATA 块会被缓冲；拥塞、反馈、音视频和 DATA_ACK 包都是发出即不管。
该缓冲区只在握手之后、接收循环退出之前存在；发送方通过 `send_buffer_active` 防止竞争；此后的发送返回 `DISCONNECTED`。

### 1.9 接收循环（Takion 线程）
单个线程负责：套接字读取、MAC 校验、控制处理、**视频重排/分发，以及（通过回调）解密、帧组装、FEC、解码回调**（INFERRED）。对套接字 + 停止管道做 `select()`，超时由视频重排队首等待时间推出；每个数据报先 malloc，再 `realloc` 到实际大小。

---------------------------------------------------------------------------------------------------

## 2. 音视频包头部（视频和音频）

v9/v12 由 `av_packet_parse(v12, ...)` 解析；v7 变体的固定偏移相同。

### 2.1 公共头部（偏移从数据报第 0 字节算起）
```
0x00 1  type|flags: low nibble 2=video 3=audio; bit4 (0x10) = uses_nalu_info_structs
0x01 2  packet_index   (u16, increments per AV packet of that stream; used by the reorder queue)
0x03 2  frame_index    (u16)
0x05 4  dword_2 (bit layout below)
0x09 1  codec          (audio must be 5; video test value 3; video receiver ignores it)
0x0a 4  GMAC           (zeroed when MAC computed)
0x0e 4  key_pos (low 32)
```
`dword_2`，大端 u32：

| 字段 | 视频 | 音频 |
|---|---|---|
| unit_index | 位 31..21（`>>0x15 & 0x7ff`，11 位） | 位 31..24（`>>0x18 & 0xff`） |
| units_in_frame_total | 位 20..10（`>>0xa & 0x7ff`）+ 1 | 位 23..16（`>>0x10 & 0xff`）+ 1 |
| units_in_frame_fec | 位 9..0（`& 0x3ff`） | 位 15..0（`& 0xffff`，打包格式，见 2.3） |
（v7 的视频布局相同。）`units_in_frame_total` 包含 FEC 分片（unit）：源分片数 = total - fec。

### 2.2 视频专用尾部
```
0x12 2  word_at_0x18        (u16, unknown; stored only; test has the assert commented out)
0x14 1  adaptive_stream_index = byte >> 5   (profile index into the stream-info profile table; low 5 bits unknown)
0x15 .. (if bit4 set: 3 bytes of nalu-info structs, skipped) then payload
```
所以载荷从 `0x15` 开始（无 nalu 标志；由一个 174 字节测试包验证，其数据为 packet+0x15，大小 0x99），或从 `0x18` 开始（设置了标志；先是 INFERRED，后由真实视频包 2 验证：1424 字节的包，1400 字节的载荷）。代码还会读取 `byte_at_0x2c = data[0]` 但不消费它：忽略即可。可接受的最小视频数据报：`datagram-1 >= 0x17+1`（视频头部大小为 0x17）。

### 2.3 音频专用尾部
```
0x12 1  unknown
(if bit4: +3 bytes nalu-info, skipped)
v9 : payload starts right after   (0x13, or 0x16 with the flag)
v12: 1 byte is_haptics = (value == 0x02), then payload
```
最小大小：`datagram-1 >= 0x12+1`（v9）或 `0x13+1`（v12）。
音频的 `units_in_frame_fec` 是一个打包字：
- `unit_size = word >> 8`（每个分片的字节数）
- `fec_units = (word >> 4) & 0xf`
- `source_units = word & 0xf`
检查：`fec + source == units_in_frame_total` 且 `data_size == unit_size * units_in_frame_total`。

### 2.4 分发
- 视频/音频禁用标志会在重排前丢弃包。
- **音频和触觉反馈绕过重排队列**，立即交付。
- **视频经过一个 64 条目的 u16 重排队列**，以 `packet_index` 为键（见 6.1）。队列起点 = 首个见到的视频包的 `packet_index - unit_index`，策略为 DROP_BEGIN（满时丢弃最旧的，大幅跳变时对空队列重新定基）。
- v12 触觉反馈（is_haptics）使用单独的接收器实例，自己的统计为 NULL。

### 2.5 视频配置档 / 自适应流索引
`adaptive_stream_index` 选择在 stream info 中收到的 `profiles[idx]`（宽、高、编解码器头部字节）。变化时（或第一个包时），接收器切换配置档，并通过视频样本回调重新发出该头部，带上大小，丢失帧数为零。索引 >= 配置档数量：丢弃该包。最多 8 个配置档。

---------------------------------------------------------------------------------------------------

## 3. 帧组装与 Reed-Solomon 前向纠错（视频）

### 3.1 FEC 算法
- 编码：GF(2^8) 上的 Cauchy Reed-Solomon（INFERRED）。
- 编码：GF(2^8) 上的系统 Cauchy RS：`matrix = cauchy_original_coding_matrix(k, m, w=8)`，字长 8。
- 解码：用 k、m、w=8、Cauchy 矩阵、擦除列表和 `size=unit_size` 做矩阵解码；擦除数组是缺失分片索引的列表，以 -1 结尾；索引 0..k-1 为数据，k..k+m-1 为校验。`res < 0` 时 -> FEC_FAILED。
- 编码（用于测试）：用同一个矩阵做矩阵编码。
- 内存布局：分片位于 `frame_buf + unit_index * stride`，`stride = ceil16(unit_size)`。编码器对每个分片看到 `unit_size` 个字节。Rust：使用任何基于原始 Cauchy 编码矩阵构建的 GF(2^8) Cauchy RS（矩阵条目 (i,j) = GF 中 `i XOR (m+j)` 的逆元；INFERRED；需用 FEC 向量核对，见第 7 节）。
- 等价记法：k = 源分片数，m = fec 分片数（`units_in_frame_fec`）。

### 3.2 分片大小规则
帧分配在收到新帧的第一个包时调用：
- 若 `units_in_frame_total < units_in_frame_fec` 则拒绝。
- `units_source_expected = total - fec`；`units_fec_expected = max(fec, 1)`。
- `buf_size_per_unit = data_size`（本包解密后的载荷长度）。
- 对视频**源**分片（`unit_index < units_source_expected`）：另外 `buf_size_per_unit += ntohs(first 2 bytes of payload)`。每个源分片的前两个字节是大端的“填充”计数；最后一个源分片在线路上恰好短这么多填充，所以 `wire_len + padding = full unit_size`。FEC 分片始终是完整大小。
- `stride = ceil16(buf_size_per_unit)`；大小为零则拒绝；`source+fec > UNIT_SLOTS_MAX = 512` 则拒绝。
- 每一帧都会把整个帧缓冲区（`slots * stride + 64` 填充）`memset` 为零。正是这个零填充让较短的最后分片的填充部分对 FEC 而言为零。

`put_unit` 拒绝以下情况：`unit_index >= total`、分片索引 >= 槽位数、载荷为空、载荷大于 `buf_size_per_unit`、重复分片；否则把载荷复制到 `unit_index*stride`，并按 `unit_index < source_expected` 分别统计收到的源分片与 fec 分片。

`flush` 中的帧载荷提取：按顺序遍历每个源分片，缺失则跳过，否则把 2 字节填充头部之后的字节（`part = data_size - 2`）`memmove` 到连续的输出中；完整收到的分片的 `data_size` 是其线路长度；由 FEC 恢复的分片则为 `unit_size - padding_word`（padding >= unit_size 会被拒绝，该分片按缺失处理）。

### 3.3 何时尝试 FEC，何时放弃一帧
- 尝试：只在 flush 时，且只在 `units_source_received < units_source_expected` 时。至少需要 k 个分片（源 + fec），`flush_possible` 保证了这一点。
- 视频接收器中的 flush 触发条件：
  1. 当前帧每次 `put_unit` 之后，如果 `flush_possible`（收到的源+fec >= source_expected）**或者**该包的 `unit_index == total - 1`。由于队列按序交付且 FEC 分片位于最高索引，这通常在帧的最后一个包时触发（或者一旦有任意 k 个分片就更早触发）。
  2. 当**更新的 frame_index** 的第一个包到达且上一帧尚未 flush 时。
- 一帧在以下情况被“放弃”：(a) flush 返回 FEC_FAILED（分片不够或解码器错误）-> 丢弃该帧（不解码），见第 4 节；(b) `alloc_frame`/`put_unit` 出错（只记录日志）；(c) flush 结果为 FAILED（没有期望的源分片，或已处理过）-> 静默丢弃；(d) 比 `frame_index_cur` 更旧的帧的包在到达时被丢弃。
- **没有定时器**用于放弃停滞的帧。缺少最后一个包（且无法更早恢复）的帧，只在下一帧的第一个包到达时才被 flush（INFERRED；最多耗费一个帧间隔）。
- flush 之后才到达的迟到分片仍会被 `memcpy` 并计数，但永远不会再次 flush（`frame_index_cur == frame_index_prev` 保护）。帧处理器中的 `flushed` 标志在初始化后从不会被设为 true，因此实际上是死代码（INFERRED）。
- 统计：每遇到新帧，就把上一帧的 `received` 和 `expected - received` 分片数推入包统计；这些数据用于拥塞报告（第 5.1 节）。

### 3.4 交付与参考帧逻辑（flush 之后）

- 切片解析（码流）：若在等待关键帧（IDR）：只有 I 切片能解除等待；P 切片被跳过（不解码，推进 `frame_index_prev`，IDR 重新请求受速率限制）。
- 参考帧 `ref = cur - slice.reference_frame - 1` 不在 16 条目历史中的 P 切片：搜索更旧的参考（`i = reference_frame+1 .. 15`），通过改写切片的参考帧字段来修补切片头部中的参考，否则计为一个丢失帧并跳过交付。`0xff` 表示“无参考”。
- 通过 `video_sample_cb(frame, size, frames_lost, recovered)` 交付；成功时把帧索引推入参考列表。
- `frame_index_prev_complete` 只在成功时推进；该值决定损坏帧的范围。

### 3.5 音频 “FEC”
音频在接收器中不使用 Reed-Solomon。分片是完整的音频帧：源分片是帧 `frame_index + i`；FEC 分片是**较早帧的冗余副本**，索引为 `frame_index - fec_count + j`，交付到同一个抖动缓冲区并去重。在串流（stream）开始时（`frame_index_startup`，一旦 `frame_index > 0x8000` 即清除），会映射到第 0 帧之前的冗余副本被跳过。INFERRED；音频没有 Reed-Solomon 解码。

---------------------------------------------------------------------------------------------------

## 4. 损坏帧上报与关键帧请求

二者都是 protobuf `tkproto.TakionMessage`，作为 DATA 块发送，`chunk_flags = 1`，`channel = 2`，data_type 字节为 0。编码后最多 0x10 字节。

### 4.1 损坏帧
消息：`type = CORRUPTFRAME (5)`，`corrupt_payload`（字段 6）`{ start: uint32 (field 1), end: uint32 (field 2) }`，帧索引是零扩展的 16 位值。
线路字节（INFERRED，依据 proto2 编码，nanopb 按字段顺序输出）：`08 05 32 <len> 08 <varint start> 10 <varint end>`。示例 start=5,end=7：`08 05 32 04 08 05 10 07`。

触发条件（都在视频接收器中）：
1. **新帧出现间隙**：当比 `frame_index_cur` 更新的帧 N 到达时，计算 `next_expected = frame_index_prev_complete + 1`；若 `N > next_expected`（序列号比较）且不是“第 1 帧作为最初一帧”的特殊情况，则发送 `(next_expected, N-1)`。对于收到了但之前 FEC 失败的帧，因为 `prev_complete` 没有推进，这也会触发（INFERRED：FEC 失败后对同一范围会有第二次上报）。
2. **flush 时 FEC 失败**：在 FEC_FAILED 时无条件发送 `(prev_complete + 1, frame_index_cur)`。
不上报：缺失的参考帧（只计入 frames_lost，315-323）。

### 4.2 关键帧请求
消息：`type = IDRREQUEST (25)`，无其他字段 -> 线路字节 `08 19`（INFERRED 编码）。DATA 块/通道与上面相同。
触发条件：FEC_FAILED 时，**仅当** `connect_info.enable_idr_on_fec_failure`：如果尚未在等待，则发送关键帧请求，设置 `waiting_for_idr`，记录请求时间；否则按速率限制重试。会话（session）级 API 也可以请求关键帧。
重试策略：等待期间，每当 flush 一帧或跳过一个 P 帧时，如果 `now - last_request >= VIDEO_IDR_RETRY_INTERVAL_MS = 1000`，`video_receiver_retry_idr_request` 就重发。它不靠定时器；只在帧 flush 时运行（INFERRED：如果没有帧到达，就不会重试）。等待期间 P 帧被丢弃，所以画面会冻结，直到 I 切片到达。
Takion 不重传丢失的视频；携带该请求的 DATA 块由可靠发送缓冲区覆盖（第 1.8 节）。

---------------------------------------------------------------------------------------------------

## 5. 拥塞、反馈状态、反馈历史包

### 5.1 拥塞包（类型 5），15 字节，每 200 ms 一次
格式：
```
0x00 1  0x05
0x01 2  word_0   (always 0)
0x03 2  received (u16, units/packets received since last report)
0x05 2  lost     (u16)
0x07 4  GMAC (zero before MAC)
0x0b 4  key_pos (low 32)
```
计算 MAC 时 key_pos 字段清零。测试向量见第 7.3 节。
节奏：专用线程，200 ms 定时等待；每次超时读取并重置统计，然后发送。该等待是单纯的 200 ms 周期（没有抖动补偿）。
内容：`received/lost` 是以下两者之和：(a) 在帧边界推入的每个视频帧的分片计数，以及 (b) 音频 `frame_index` 序列间隙统计（`seq_received`、`seq_max - seq_min`）。若 `lost/total > packet_loss_max`，报告会被钳制，使上报的丢包 = `packet_loss_max`。数值截断为 u16。

### 5.2 反馈状态包（类型 6），手柄摇杆 + 体感
格式：
```
0x00 1  0x06
0x01 2  state seq_num (u16, incremented per packet sent)
0x03 1  1   (number of states in packet: one)
0x04 4  key_pos (low 32, big-endian)
0x08 4  GMAC (over the whole packet with key_pos filled in)
0x0c .. payload (encrypted in place with keystream at key_pos+16)
```
载荷（明文）：v9 = 0x19 字节，v12 = 0x1c（版本 <=9 时选择 v9）：
```
0x00 1  0xa0
0x01 6  gyro x,y,z      u16 LE each = 0xffff*(v-(-30))/60
0x07 6  accel x,y,z     u16 LE each = 0xffff*(v-(-5))/10
0x0d 4  quaternion      u32 LE compressed (3x9-bit components + index)
0x11 2  left_x   i16 as u16 BE
0x13 2  left_y
0x15 2  right_x
0x17 2  right_y
v12 only: 0x19 0x00, 0x1a 0x00, 0x1b 0x01
```
节奏：当 `controller_state_changed` 且摇杆或体感与上次发送的状态不同时发送（仅按键/扳机的变化不会触发状态包；函数 `controller_state_equals_for_feedback_state`，121-141，299-300），**变化时立即发送**（预期的 8 ms 最小间隔 `FEEDBACK_STATE_TIMEOUT_MIN_MS` 声明为 8 但从未生效，第 294 行有 TODO）；否则每 `FEEDBACK_STATE_TIMEOUT_MAX_MS = 200 ms` 发送一次作为保活。

### 5.3 反馈历史包（类型 1），按键/触摸事件
```
0x00 1  0x01
0x01 2  history seq_num (u16 = number of the NEWEST event in the packet)
0x03 1  event_count (events in this packet; the console applies only that many of the newest, so a lower count can drop the oldest of a burst)
0x04 4  key_pos
0x08 4  GMAC
0x0c .. events (encrypted like state)
```

事件，最新的在前（缓冲区在前端推入）：
- 按键：`0x80, id, [state]`（2 或 3 字节），id 如下：方向键上 0x80，下 0x81，左 0x82，右 0x83，L1 0x84，R1 0x85，L2 0x86（第 3 字节 = 模拟量），R2 0x87（模拟量），叉 0x88，圆 0x89，方 0x8a，三角 0x8b，3 字节的按键 state 为 0xff 按下 / 0 松开；以下没有第三个字节：options 0x8c/0xac，share 0x8d/0xad，PS 0x8e/0xae，L3 0x8f/0xaf，R3 0x90/0xb0，触摸板 0x91/0xb1（id 的第 5 位（0x20）置位 = 按下）。
- 触摸板：5 字节 `0xd0|0xc0 (down|up), pointer_id&0x7f, x>>4, ((x&0xf)<<4)|(y>>8), y&0xff`。
发送策略：每个事件使历史 seq 加一；每个事件生成一个包，包含新事件以及它之前最多 `FEEDBACK_HISTORY_RESEND_EVENT_COUNT = 8` 个事件，所以最多 9 个（缓冲区容量 0x10），放入队列（最多 0x40 个包），线程一被唤醒就发送。在最新的历史包之后，如果队列中没有更新的包，就在 +20、+50、+100、+200 ms（`feedback_history_tail_ms`）**用相同的 seq 重发**相同的字节。主机按 seq 只应用增量，所以重复包无害。不通过 Takion 发送缓冲区重传（UDP，单次发送加上尾部重发计划）。

---------------------------------------------------------------------------------------------------

## 6. 所有等待、休眠、定时器和缓冲区（延迟优化机会清单）

### 6.1 接收路径的缓冲与停顿（对视频延迟影响最大）
| # | 组件 | 内容 | 时长/大小 | 备注 |
|---|---|---|---|---|
| 1 | Takion | 视频队头阻塞等待：当队首 packet_index 缺失时，所有后续视频包最多被扣留 16 ms（注释："~1 frame at 60fps"），然后才跳过该间隙 | **每次丢包事件**最多 **16 ms**，从首次发现间隙时开始计时，同一突发中后来到达的包不会重置它 | 最大的可避免停顿。INFERRED 缓解办法：不要在传输层重排；按 `unit_index` 放置分片，让 FEC 来决定。 |
| 2 | Takion | `select` 超时等于剩余的队首等待时间，**向上取整到整毫秒** | 额外 0-1 ms | 使用亚毫秒精度的单调计时器 |
| 3 | Takion | 视频重排队列 64 条目（DROP_BEGIN） | 64 个包 | 比需要的大；限定了重排深度 |
| 4 | Takion | 数据重排队列 16 条目（DROP_END） | 16 | 控制路径 |
| 5 | 视频接收器 | 没有帧超时：不完整的帧只在下一帧的第一个包到达时被 flush | 最多约 1 个帧间隔（INFERRED） | 增加基于截止时间（deadline）的 flush |
| 6 | 视频接收器 | n 个分片中已有 k 个，或最后一个分片索引到达时提前 flush | 0 | 已经很好；FEC 分片在最后，所以按序数据在无丢包时从最后一个源分片开始解码 |
| 7 | 帧处理器 | 每帧对整个帧缓冲区 `memset`，并在 flush 时 `memmove` 压缩 | CPU，O(帧) | 不需要 FEC 时避免零填充 |
| 8 | Takion | 每个包 malloc+realloc；队列条目在堆上分配 | 分配 | 使用缓冲池 |
| 9 | 串流连接 | 解密、组装、FEC、**视频样本回调都在 Takion 套接字线程上** | 回调运行时阻塞套接字读取（INFERRED） | 把帧交给另一个线程 |
| 10 | Takion | SO_RCVBUF 102400 | 内核缓冲区 | |
| 11 | 音频接收器 | 音频在开始播放前等待 3 帧；最多缓冲 8 帧 | 3 帧 x 帧时长（frame_size 来自音频头部；INFERRED 每帧 5-10 ms） | 降低预填充可减少音频延迟，代价是可能出现爆音 |
| 12 | 音频接收器 | 只有缓冲了更新的帧时才做丢包隐藏，且若缓冲区有 >= 3 帧，只在最新帧超前 >= 3 帧时才做 | 缺一帧时最多增加 3 帧 | 调优点 |
| 13 | 音频接收器 | 交付冗余副本用于丢包恢复 | 无 | 不需要 RS |

### 6.2 定时器与周期性发送方
| # | 组件 | 间隔 | 用途 |
|---|---|---|---|
| 14 | 拥塞 | 200 ms | 拥塞报告 |
| 15 | 反馈发送方 | 最长 200 ms | 反馈状态保活 |
| 16 | 反馈发送方 | 8 ms 最小间隔**未**实现 | 状态变化时立即发送 |
| 17 | 反馈发送方 | +20/+50/+100/+200 ms | 历史尾部重发 |
| 18 | 发送缓冲区 | 200 ms RTO，100 ms 唤醒，25 次尝试 | 可靠 DATA 重传 |
| 19 | 视频接收器 | 1000 ms | 关键帧重新请求（只在帧 flush 时评估） |
| 20 | 串流连接 | 1000 ms | 心跳（heartbeat）protobuf（范围外的文件，为完整起见列出） |
| 21 | Takion | 立即 | DATA_ACK，没有延迟定时器 |

### 6.3 连接阶段的等待（不属于稳态延迟）
| # | 组件 | 时长 |
|---|---|---|
| 22 | Takion | 每个 INIT_ACK / COOKIE_ACK 等待 5000 ms，3 次尝试 |
| 23 | 串流连接 | 5000 ms 状态等待 |
| 24 | Takion | 最多 1000 ms 排空 PSN 套接字，以 200 ms 为时间片 |
| 25 | 会话 | 网络测试失败时回退 MTU |

---------------------------------------------------------------------------------------------------

## 7. 测试向量

### 7.1 音视频包解析（v9 视频）
字节（174 个；前 0x15 字节为头部）：
```
02 00 2d 00 05 00 c0 1c 01 03 00 00 00 00 00 00
e4 10 03 67 00 29 f3 2f 98 f6 99 82 83 78 db 29
43 a9 e5 88 f2 11 04 20 e6 20 96 e9 06 ee 0d 27
a1 83 82 88 e6 21 49 02 75 74 32 5b f6 e9 dc 93
ea 31 88 0d 2b 4b 34 f9 ec 1b 26 cc bb bb 81 f2
d9 2d 8e a1 b9 e2 b3 ca b2 7d a3 31 f0 42 b7 b6
1e 8f 6d a2 70 46 fd 7e 9b 60 85 b0 ed 4f 20 b5
01 71 a9 aa 18 6b 2a 90 f3 a7 84 36 fd 6d 14 83
68 a3 9b 3a c8 d4 3a 31 a0 9b 61 de a7 ed 46 b4
a3 df 3f 44 8f ad 64 09 fc 7a e7 24 f0 d2 42 d3
57 5a 76 00 c5 e0 93 a9 f5 32 5d ee f7 9d
```
预期：is_video；packet_index 45（`00 2d`）；frame_index 5；unit_index 6；units_in_frame_total 8；units_in_frame_fec 1；codec 3；adaptive_stream_index 0；data = packet+0x15；data_size 0x99。dword_2 = `00 c0 1c 01` = unit 6<<21 | (7)<<10 | 1。

### 7.2 真实视频抓包
一份包含 24 个视频包（索引 0..23）的抓包。每个包都把线路上的（加密的）数据报与预期的解密后载荷配对。检查项：解析音视频头部，断言 `is_video`，断言 `data_size` 等于预期载荷长度，在 `key_pos + 16` 处解密（块大小 16）并比较。该抓包的加密设置：`handshake_key` `b3 14 88 57 b0 46 05 96 62 37 e0 55 b5 60 c4 06`，ecdh secret 以 `aa bc 10 46 0d 6d ed 4b` 开头、以 `5e 82 b4` 结尾，`crypt_index = 3`。
解码后的头部（显示前 0x18 字节）：
- pkt0 (126 B): `02 00 00 00 01 00 00 04 01 03 09 42 23 ba 00 00 00 80 03 98 00 84 94 fb` -> pidx 0，帧 1，共 2 个分片中的分片 0（1 个 fec），codec 3，key_pos 0x80，载荷位于 0x15。
- pkt1 (129 B): `02 00 01 00 01 00 20 04 01 03 5a 8b 07 c4 00 00 01 00 00 00 00 23 ac 95` -> pidx 1，帧 1，共 2 个中的分片 1，key_pos 0x100。
- pkt2 (1424 B): `12 00 02 00 02 00 00 44 01 03 c7 d7 ea d3 00 00 05 80 00 5e 00 00 00 32` -> 设置了标志 0x10（nalu info），帧 2，共 18 个中的分片 0（1 个 fec），key_pos 0x580，载荷从 0x18 开始。
- pkt3（36 B）`12 00 03 00 02 00 20 44 ...` 分片 1；pkt4（1424 B）分片 2；pkt5（163 B）分片 3（都属于帧 2，key_pos 分别为 0xb10、0xb30、0x10c0）。
可用作以下各项的端到端检查：头部偏移、key_pos 高位字重建、在 `key_pos + 16` 处的 AES-CTR 解密，以及 0x15 / 0x18 载荷偏移。

### 7.3 拥塞包
输入 `word_0=0x42, received=26, lost=10, key_pos=0x1e5`。明文格式：
`05 00 42 00 1a 00 0a 00 00 00 00 00 00 01 e5`
计算 GMAC 之后（使用握手密钥 `54 65 4c 34 5c ac 56 b8 ea e6 15 2a de 1c e2 e8`，ecdh secret `00 34 f8 21 c7 d9 de a9 e9 11 ca 5a d6 7d 11 ce 4f 02 b1 ce 1e e7 c3 8d 54 39 fa 64 e3 db d8 0d`，crypt_index 2）：
`05 00 42 00 1a 00 0a 64 8a 7c 74 00 00 01 e5`（GMAC = `64 8a 7c 74`）。

### 7.4 假主机看到的握手
数据报大小：INIT = 0x21，COOKIE = 0x31。假 INIT_ACK：头部带客户端的 `tag_local`，chunk 2，载荷 0x30；载荷 `tag=0x1337, a_rwnd=0x19000, outbound=0x64, inbound=0x64, initial_seq=0x1337, cookie = 32 zero bytes`；共 0x41 字节。假 COOKIE_ACK：头部 chunk 0xb，载荷 0，0x11 字节。`protocol_version = 12`，禁用加密。一个空数据报结束接收循环；之后 `send_message_data` 返回 DISCONNECTED。

### 7.5 发送缓冲区
容量 0x30；随机 seq 号；0x30 次推入成功，第 0x31 次返回 OVERFLOW；随机累积确认 `ack = seq +/- [1..32]`，按序列号顺序移除所有 `seq <= ack`。

### 7.6 序号
- u16：对每个 a，`b = a+1` 得到 `gt(b,a)`、`lt(a,b)`，反之不成立；对所有 a，`b = a + 0xfff` 同理；`gt(1, 0xfff5)` 为真，`gt(0xfff5, 1)` 为假。
- u32：`gt(1,0)`、`lt(0,1)`、`gt(1, 0xfffffff5)` 为真，反之为假。

### 7.7 重排队列
- 基本：size_exp 2（4 个槽位），起点 42，丢弃策略 END。序列：推入 42，取出 -> (42)；再次推入 42 -> 通过回调丢弃；推入 46、45、44，然后 43：在 43 到达之前取出都失败；在 END 下向满队列推入 47 会被丢弃；切换到 BEGIN，推入 47：43 被丢弃，队列按序交付 44、45、46、47；然后向此时为空的队列推入 1337：队列重新定基；在 BEGIN 下推入 1338 再推入 2000：1338 被丢弃，2000 被交付。
- 丢弃：推入 42、43、44；`drop(index 0)` 触发一次回调，之后队首槽位不可 peek/pull；第二次 drop 无操作；`drop(2)` 把计数缩减为 2；再次推入 42 重新填充队首，然后依次取出 42、43。
实现说明：`pull` 不清除 `set` 标志，但窗口扩展时会清除新槽位；条目按 `seq & (size-1)` 索引。

### 7.8 FEC
- 测试框架：对每个用例，`stride = ceil16(unit_size)`，分片 i 复制到 `buf + i*stride`，被擦除的分片用 0x42 覆盖，在 `(frame_buffer, unit_size, stride, k, m, erasures, count)` 上的 FEC 解码必须成功，且全部 k 个源分片都与参考数据相等。
- 用例集：64 个 `{ k, m, erasures, units, unit_size }` 用例。分布：(k=4,m=2,1400) x20，(5,2,1400) x4，(8,1,1400) x2，(3,2，分片大小 1328..1400，步长 4) x 约 30，以及单个用例 (6,1)、(7,2)、(6,2)、(6,4)、(5,3)、(4,3)、(4,4)，都是 1400。57 个用例有 2 个擦除，3 个有 1 个，2 个有 3 个，2 个有 4 个。分片大小都是 4 的倍数（INFERRED，可能是按字进行区域运算的要求）。示例：k=6，m=1，擦除 {3}，unit_size 1400。

---------------------------------------------------------------------------------------------------

## 8. 不确定之处
- Cauchy 矩阵的构造是原始 Cauchy 编码矩阵；在依赖它之前，先用 Rust 实现跑第 7.8 节的 FEC 向量来确认。
- 第 4 节的 protobuf 线路字节是从 protobuf schema 推断的。
- 实际的 DATA_ACK gap-block 处理只接受 `payload == 0xc` 字节，这使得 `gap_ack_blocks_count` 检查对于非零计数实际上不可达；需在实际流量上确认。
- 音频帧时长（影响 6.1 #11 中的预填充延迟）在来自 stream info 的音频头部中（不在本文范围内）。
- `word_at_0x18`、0x14 处字节（视频）的低 5 位以及音频 0x12 处字节的含义未知。
- key_pos 推进的怪癖以及视频 `codec`（测试中值为 3）的确切语义尚未验证。
