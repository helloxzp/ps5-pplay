# PlayStation Remote Play：会话启动与串流加密

范围：注册之后的所有内容。假定客户端已经持有**注册密钥（regist key）**（16 字节，`ConnectInfo.regist_key`）和 **RP 密钥**（16 字节，源码中称为 `morning`）。涵盖会话 HTTP 请求、ctrl 连接、串流连接握手（BIG、BANG、launch spec、ECDH secp256k1）以及 `gkcrypt` 流密码 / MAC。注册：见 `regist.md`（同一目录）。Takion 包分帧、视频/音频/前向纠错（FEC）、PSN、打洞（holepunch）和 GUI 不在范围内。

未在硬件上确认的条目标记为 **INFERRED**（推断）。

**编写本规范时完成的验证。** 全部七个加密测试用例（ECDH、密钥流、加/解密、GMAC 低位/高位、GMAC 密钥派生、GMAC 拆分、处于密钥刷新整数倍位置的 GMAC）都用一个独立的 Python 实现复现了（HMAC-SHA256、SHA-256、AES-ECB、16 字节 IV 且 tag 截断为 4 字节的 AES-GCM、secp256k1 ECDH），该实现只依据第 5、6 节的公式构建。每个向量都逐字节一致。这些向量还表明（用途为 INFERRED，关系为观测所得）远端 ECDH 签名等于 `HMAC-SHA256(handshake_key, remote_pub_key)`。launch spec 加密、ctrl HTTP 请求以及 BIG/BANG protobuf 字节都没有测试向量。

---------------------------------------------------------------------------

## 0. 常量与目标（target）

| 常量 | 值 |
|---|---|
| 会话 HTTP + ctrl TCP 端口 | 9295 |
| 串流连接（Takion）UDP 端口 | 9296 |
| 握手密钥大小 | 16 字节 |
| 随机数（nonce）/ rpcrypt 密钥大小 | 16 字节 |
| ECDH 共享秘密大小 | 32 字节 |
| gkcrypt 块大小 | 16 |
| 线上 GMAC 大小 | 4 字节 |
| GMAC 密钥刷新，key_pos 周期 | 45000 |
| GMAC 密钥刷新，每个索引的 IV 偏移 | 44910 |
| 密钥流缓冲区块大小 / 默认块数 | 0x1000 字节 / 0x40（256 KiB） |
| 会话请求/连接超时 | connect 5000 ms，expect 5000 ms，ctrl start 10000 ms |
| 串流连接 expect 超时、心跳 | 5000 ms、1000 ms |

目标：`PS4_UNKNOWN=0`、`PS4_8=800`、`PS4_9=900`、`PS4_10=1000`、`PS5_UNKNOWN=1000000`、`PS5_1=1000100`。`is_ps5(t) = t >= 1000000`。RP-Version 字符串：PS4_8 "8.0"、PS4_9 "9.0"、PS4_10 "10.0"、PS5_1 "1.0"。初始目标：`ps5 ? PS5_1: PS4_10`。代码从不把 RP-Version 映射到主机固件版本号；下文的"按固件"指按 RP-Version/目标。

RP 应用原因码：REGIST_FAILED `0x80108b09`、INVALID_PSN_ID `0x80108b02`、IN_USE `0x80108b10`、CRASH `0x80108b15`、RP_VERSION `0x80108b11`、UNKNOWN `0x80108bff`。

---------------------------------------------------------------------------

## 1. 端到端时序（非 PSN，局域网）

```
client                                           console
  | (1) TCP connect:9295 (<=5 s)                  |
  | GET /sie/ps5/rp/sess/init  (RP-Registkey..)    |
  |----------------------------------------------->|
  |<-- 200 + RP-Nonce (b64 16 B)  [RP-Version]  ---|
  | close TCP                                      |
  | rpcrypt: (bright, ambassador) = f(target, nonce, rp_key)
  | sleep 10 ms                                    |
  | (2) TCP connect:9295 (NEW connection, ctrl)   |
  | GET /sie/ps5/rp/sess/ctrl  (RP-Auth.. enc.)    |
  |----------------------------------------------->|
  |<-- 200 + RP-Server-Type (enc) [RP-Prohibit] ---|
  |<== ctrl msgs: [len u32][type u16][0 u16][enc payload] =====>   (stays open)
  |<-- 0x33 SESSION_ID (alnum, 24..78 chars)       |
  |--> post-session-id features (0x36 x2, 0x910..) |
  |<-- 0x04 LOGIN_PIN_REQ -> --> 0x8004 PIN        |     (only if console asks)
  |<-- 0xfe HEARTBEAT_REQ -> --> 0x1fe (empty)     |
  | (3) Network test (MTU/RTT probe, own Takion)  [out of scope; may be skipped]
  | random 16 B handshake_key; new secp256k1 keypair
  | (4) Takion connect UDP:9296 (INIT/COOKIE, out of scope)
  |--> BIG {ver, session_id, enc launch_spec, 0000, ecdh_pub, hmac_sig}
  |<-- BANG {accepted flags, ecdh_pub, ecdh_sig}
  | secret = ECDH.x; gkcrypt local(index 2), remote(index 3)
  |<-- STREAMINFO {resolutions[], audio_header}  (may arrive BEFORE bang is processed)
  |--> STREAMINFOACK, CONTROLLERCONNECTION, STREAMINFO(mic header)
  | CONNECTED; HEARTBEAT every 1 s; video/audio packets flow (gkcrypt MAC + decrypt)
  |--> DISCONNECT "Client Disconnecting" on exit
```

---------------------------------------------------------------------------

## 2. 会话 HTTP 请求（`session_thread_request_session`）

### 2.1 连接

- 主机地址用 `getaddrinfo` 解析，默认 IPv4，除非主机字符串包含 `:`（此时为 IPv6）。TCP 连接到端口 9295，连接超时 5000 ms，非阻塞 socket。连接成功的 addrinfo 会被记住，并复用于 ctrl 和串流连接。
- `Host:` 头部使用数字 IP 字符串（`getnameinfo` 配合 `NI_NUMERICHOST`）和端口 9295。

### 2.2 请求（逐字节精确的模板）

```
GET <path> HTTP/1.1\r\n
Host: <ip>:9295\r\n
User-Agent: remoteplay Windows\r\n
Connection: close\r\n
Content-Length: 0\r\n
RP-Registkey: <regist_key_hex>\r\n
Rp-Version: <rp_version>\r\n
\r\n
```

注意大小写：这里是 `RP-Registkey` 和 `Rp-Version`（ctrl 用的是 `RP-Version`，见第 3 节）。

- `<path>`：PS4_8/PS4_9 -> `/sce/rp/session`；任何 PS5 目标 -> `/sie/ps5/rp/sess/init`；其他（PS4_10 和 PS4_UNKNOWN）-> `/sie/ps4/rp/sess/init`。
- `<regist_key_hex>`：取 16 字节注册密钥，在第一个 `0x00` 字节处截断，把剩余字节做十六进制编码。十六进制辅助函数是 `format_hex` 配合 `nibble_char`。怪癖：`nibble_char` 对 v>=0xa 返回 `'a' + v`，即 'k'..'p' 而不是 'a'..'f'。这个问题是潜伏的，因为注册代码把注册密钥存为经十六进制解码的 `PS4-RegistKey`/`PS5-RegistKey` 头部，而它实际上是 ASCII 十六进制字符，所以所有半字节都 < 0xa（INFERRED，依据观测行为，未从代码证明）。Rust：使用标准小写十六进制；对这种输入结果完全相同。
- `<rp_version>`：见第 0 节。
- 整个请求必须能放进 512 字节。
- 没有消息体，没有 PSN 头部。通过 RUDP（PSN）时请求以另一种方式承载（不在范围内）。

### 2.3 响应

- 读取直到 `\r\n\r\n`，存入 512 字节缓冲区；头部超过 512 字节即失败（超时 5000 ms）。
- 读取的头部：`RP-Nonce`（区分大小写精确比较）、`RP-Version`（不区分大小写）、`RP-Application-Reason`（十六进制，`strtoul(...,16)`）。
- 成功 = HTTP 状态 200 **且** 存在 `RP-Nonce`。
- **随机数处理：** `RP-Nonce` 的值是标准 base64（带填充），必须解码为**恰好 16 字节**，否则报 "Nonce invalid" 且会话失败。这 16 字节存为 `session.nonce` 并输入 rpcrypt（第 3 节）。然后关闭 TCP socket。
- 失败处理：
  - `RP_VERSION (0x80108b11)` 或 `UNKNOWN (0x80108bff)`，并且带有一个与我们不同的 `RP-Version` 头部：把它解析为版本字符串（PS5 只接受 "1.0"，PS4 接受 "8.0"、"9.0"、"10.0"）。服务端给出 "5.0" -> 视为 PS4_9（"大概是胡扯"）。未知 -> 退出原因 RP_VERSION_MISMATCH。结果为 `VERSION_MISMATCH`。
  - `IN_USE`、`CRASH`：映射为对应的退出原因；其他 -> 通用失败。
- 会话线程中的重试策略：用初始目标发送请求；若返回 VERSION_MISMATCH 且服务端目标已知，则设 `session.target = server_target` 并再次请求；若再次返回 VERSION_MISMATCH 且目标已知，则再设置一次目标，并以 `target_out = NULL` 发起第三次请求（此后再不匹配就是致命错误）。因此最多 3 次请求；ctrl 和串流连接使用的目标就是最终成功的那个。

---------------------------------------------------------------------------

## 3. rpcrypt：从随机数到密钥，以及会话/ctrl 如何使用它

rpcrypt 是用于 ctrl 消息、ctrl HTTP 头部和 launch spec 的 AES-CFB 层。注册文档 `regist.md` 的第 2 节和第 5.2 节已经记述了 `init_auth` 并给出了测试向量；这里重复会话需要的部分。

### 3.1 `init_auth(target, nonce, morning)`

所有运算都在 `u8` 上进行（回绕）。`i` = 0..15。

- PS4_8, PS4_9 (`bright_ambassador_ps4_pre10`):
  - `ambassador[i] = ((nonce[i] - i - 0x27) ^ echo_a[i])`
  - `bright[i] = ((morning[i] - i + 0x34) ^ echo_b[i] ^ nonce[i])`
  - `echo_a`、`echo_b`：固定的 16 字节表。
- PS4_10 (`bright_ambassador`), `keyA = keys_a_ps4[(nonce[0]>>3)*0x70..]`, `keyB = keys_b_ps4[(nonce[7]>>3)*0x70..]`:
  - `ambassador[i] = ((nonce[i] + 0x36 + i) ^ keyA[i])`
  - `bright[i] = (((keyB[i] ^ morning[i]) + 0x21 + i) ^ nonce[i])`
- PS5_1（同一个函数，PS5 的表）：
  - `ambassador[i] = ((nonce[i] - 0x2d - i) ^ keyA[i])`
  - `bright[i] = ((morning[i] + 0x18 + i) ^ nonce[i] ^ keyB[i])`
- 表（未抄录）：`keys_a_ps4`、`keys_a_ps5`、`keys_b_ps4`、`keys_b_ps5`。每个表 `0x70 * 0x20` 字节：32 个条目，步长 0x70，每个条目只读取前 16 字节（索引为 `byte >> 3`，即 0..31）。用脚本生成，不要手工重新输入。

### 3.2 IV 与加密算法（OpenSSL 路径）

- `hmac_key`（16 字节）：PS5_1 用 `hmac_key_ps5`；PS4_8/PS4_9 用 `hmac_key_ps4_pre10`；其他都用 `hmac_key_ps4`。
- `iv(counter) = HMAC-SHA256(key=hmac_key, msg = ambassador(16) || counter as u64 big-endian)[0..16]`。
- 加密算法：**AES-128-CFB128**，密钥 `bright`，IV 如上，无填充。`encrypt`/`decrypt` 是标准的 CFB 方向；输出长度等于输入长度。
- 每条消息一个新的 IV，由调用方提供的 `u64 counter` 选定（ctrl：第 4.3 节；launch spec：counter 0）。

---------------------------------------------------------------------------

## 4. Ctrl 连接

### 4.1 连接与请求（`ctrl_connect`）

到同一地址端口 9295 的新 TCP 连接，连接超时 5000 ms。每次 `ctrl_connect` 时计数器从 0 开始。

头部的值先经 rpcrypt 加密，再做 base64（标准，带填充）。计数器严格按以下顺序使用：

| # | 头部 | 明文 | counter | 条件 |
|---|---|---|---|---|
| 1 | `RP-Auth` | 16 个注册密钥字节的**原始值**（NUL 填充，不是十六进制） | 0 | 总是 |
| 2 | `RP-Did` | 32 字节：`00 18 00 00 00 07 00 40 00 80` + 16 个随机字节 + `00 00 00 00 00 00` | 1 | 总是 |
| 3 | `RP-OSType` | ASCII `Win10.0.0` **加上末尾的 NUL**（10 字节） | 2 | 总是 |
| 4 | `RP-StartBitrate` | 4 个零字节 | 3 | target >= PS4_10（PS4_10 和 PS5） |
| 5 | `RP-StreamingType` | u32 小端：1 = H.264，2 = H.265，3 = H.265 HDR | 4 | 仅 PS5 |

因此连接之后下一个可用的本地计数器是 3（PS4 8/9）、4（PS4_10）或 5（PS5）。（仅 PSN：PS5 通过 RUDP 时再递增一次。）

请求文本：

```
GET <path> HTTP/1.1\r\n
Host: <ip>:9295\r\n
User-Agent: remoteplay Windows\r\n
Connection: keep-alive\r\n
Content-Length: 0\r\n
RP-Auth: <b64>\r\n
RP-Version: <rp_version>\r\n
RP-Did: <b64>\r\n
RP-ControllerType: 3\r\n
RP-ClientType: 11\r\n
RP-OSType: <b64>\r\n
RP-ConPath: 1\r\n
[PS5 only: RP-PadProcNo: 3\r\n]
[target>=PS4_10: RP-StartBitrate: <b64>\r\n]
[PS5 only: RP-StreamingType: <b64>\r\n]
\r\n
```

路径：PS4_8/9 为 `/sce/rp/session/ctrl`；PS5 为 `/sie/ps5/rp/sess/ctrl`；其他为 `/sie/ps4/rp/sess/ctrl`。`RP-PadProcNo: 3` 只在 PS5 上发送；注释说没有它，手柄不会应用自适应扳机（adaptive triggers）效果。

响应：
- 需要 HTTP 200。读取到 `\r\n\r\n`，存入 512 字节缓冲区，5000 ms。第一次超时时关闭 TCP 连接，重新打开，并把相同的请求字节重发一次。
- `RP-Server-Type`：base64，必须为 16 字节；用**远端计数器**解密（从 0 开始，只有字段有效时才递增）。字节 0：0 = PS4，1 = PS4 Pro，2 = PS5。客户端侧的影响：服务端类型 0 + 自动降级 + 高度 1080 -> 720p；类型 0/1 且编解码器不是 H.264 -> H.264。
- `RP-Prohibit: 1` -> "无法显示"通知。
- 头部结束之后的字节是 ctrl 消息流的开头。

### 4.2 Ctrl 消息分帧

```
offset 0  u32 BE  payload_size   (plaintext length == ciphertext length)
offset 4  u16 BE  message type
offset 6  u16     0 on send, ignored on receive
offset 8 ...     payload, rpcrypt-AES-CFB encrypted (omitted when payload_size == 0)
```

- **发送**：如果有载荷，用 `rpcrypt.encrypt(counter = local_counter++)` 加密。空载荷的消息不消耗计数器。
- **接收**：如果 `payload_size > 0`，用 `remote_counter++` 解密。空消息不消耗计数器。解密失败会丢弃该消息，但计数器仍然已经前进。
- 接收缓冲区为 512 字节；`8 + payload_size > 512` 的消息是致命的 "Ctrl buffer overflow"。
- 消息在一个流缓冲区上循环处理，因此不完整或合并的 TCP 读取靠长度前缀来处理。

### 4.3 消息类型

| Id（十六进制） | 名称 | 方向 | 载荷 / 行为 |
|---|---|---|---|
| 0x0001 | DISPLAYA | rx | byte0 `1` = 无法显示；`0` = 可以再次显示（除非设置了 B 标志） |
| 0x0004 | LOGIN_PIN_REQ | rx | 空；主机需要 PIN。如果已经收到会话 id，则这是致命错误 |
| 0x0005 | LOGIN | rx | 1 字节：0 成功，1 PIN 错误（重新询问） |
| 0x000d | KEYBOARD_ENABLE | tx | 16 字节 `00 00 00 01 00 00 05 AE` + 8 个零（仅在启用键盘时） |
| 0x0011 | （DualSense 连接，未命名） | tx | 16 字节 `a0 ab 51 bd d1 7e 00 00 ff ff ff ff ff 00 00 00`（列出 15 个 + 1 个隐含的零） |
| 0x0013 | ENABLE_DUALSENSE_FEATURES | tx | `00 40 00` |
| 0x0014 | GO_HOME | tx | 16 字节：`00 ff` 后跟 14 个零 |
| 0x0016 | DISPLAYB | rx | `01 ff` 清除 B 标志；在 A 被设置时，其他首字节会引发"无法显示" |
| 0x0020 | KEYBOARD_ENABLE_TOGGLE | tx | 1 字节 `01` |
| 0x0021 | KEYBOARD_OPEN | rx | 0x1C 个未知字节，u32 BE text_length（结构体大小 0x20），文本 |
| 0x0022 | KEYBOARD_CLOSE_REMOTE | rx | 任意 |
| 0x0023 | KEYBOARD_TEXT_CHANGE_REQ | tx | 结构体（见下）+ 文本 |
| 0x0024 | KEYBOARD_TEXT_CHANGE_RES | rx | 结构体（见下）+ 文本 |
| 0x0025 | KEYBOARD_CLOSE_REQ | tx | 4 字节：`00 00 00 00` 接受，`00 00 00 01` 拒绝 |
| 0x0030 | MIC_CONNECT | tx | `00 00` |
| 0x0033 | SESSION_ID | rx | 见 4.4 |
| 0x0034 | SWITCH_TO_STREAM_CONNECTION | rx | 仅 PSN/RUDP（确认） |
| 0x0036 | MIC_TOGGLE | tx | 4 字节 `00 01 <b> 59`，`muted` 参数为 true 时 `b = 0`，否则为 `1`（在会话 id 之后发送的是取消静音/启用形式） |
| 0x0050 | GOTO_BED | tx | 无载荷（让主机进入待机模式） |
| 0x00fe | HEARTBEAT_REQ | rx | 空；用 0x1fe 回复 |
| 0x01fe | HEARTBEAT_REP | tx | 空 |
| 0x8004 | LOGIN_PIN_REP | tx | 用户提供的 PIN 字节（像任何载荷一样加密） |
| 0x0910 | DISPLAY_DEVICES | tx | `00 00 00 00` |

键盘文本结构体（线上所有多字节字段均为大端）：
- 请求：`u32 counter`（1、2、3……）、`u32 text_length`、8 个未知字节（0）、16 个未知字节（0）、`u32 text_length`，然后是 UTF-8 文本。结构体大小为 0x24；加上文本后消息为 0x24 + 长度。
- 响应：`u32 counter`、`u32 unk`、`u32 text_length`、`u32 unk2`、16 个未知字节、`u32 unk4`、`u32 text_length2`，然后是文本（结构体大小 0x28）。
（这些结构体只对选定字段用 `ntohl` 读取，并假定自然对齐；大小是根据字段宽度 INFERRED 的。）

### 4.4 会话 id

- 第一条 `0x33` 消息：载荷为 `[len_or_marker][ASCII session id]`。字节 0 预期为 `0x4a`（不是时只记录警告），并被跳过。剩余长度必须 `>= 24` 且 `< 79`（id 最大 80），且每个字节必须属于 `[A-Za-z0-9]`。否则使用后备 id。第二条 `0x33` 会被忽略。
- 会话 id 之后会原样作为 `BigPayload.session_key` 发送（第 5.2 节）。
- 后备 id（没有收到会话 id 时也使用）：十进制的单调时钟秒数，后面追加 48 个随机字节的 base64（缓冲区 80 字节）。视为有效。
- 收到后 ctrl 线程立即运行 `ctrl_enable_features`：[DualSense 0x13，启用时 0x11]，[键盘 0x0d，启用时 0x20]，**MIC_TOGGLE（取消静音）发送两次**，DISPLAY_DEVICES 0x910。

### 4.5 保活与 PIN

- 心跳：由**主机**发送 `0xfe`（空）；客户端必须用 `0x1fe`（空）应答。TCP 上没有客户端发起的 ctrl 保活。通过 PSN 时还会每 4950 ms 发送一次回复，因为主机在 30 s 没有回复后会结束会话（PSN，不在范围内）。对 TCP 的 INFERRED：仍应及时应答每个请求。
- 会话线程时序：启动 ctrl 后，最多等待 10000 ms，等会话 id 或 PIN 请求。PIN 循环：收到 `0x04` 时发出登录 PIN 事件，无限期等待用户输入 PIN，以 `0x8004` 发送，然后再最多等待 10 s，等会话 id 或下一个 `0x04`/`0x05(1)`。
- 如果没有收到会话 id，则设置后备 id，并手动运行 `ctrl_enable_features`。

---------------------------------------------------------------------------

## 5. 串流连接握手

### 5.1 前置步骤（会话线程）

1. （不在范围内，建议了解）网络测试测量 `mtu_in`、`mtu_out`、`rtt_us`。如果测试失败，会话以 `mtu_in = mtu_out = 1454`、`rtt_us = 1000`、`dontfrag = false` 继续。INFERRED：客户端可以跳过网络测试，直接使用这些后备值。
2. `handshake_key` = 来自 CSPRNG 的 16 个随机字节。
3. `ecdh` = 新生成的 secp256k1 密钥对（`EC_GROUP secp256k1`、`EC_KEY_generate_key`）。
4. 串流连接：Takion UDP 连接到端口 9296，`protocol_version = ps5 ? 12 : 9`，`enable_crypt = true`，Takion CONNECTED 事件超时 5000 ms。Takion INIT/COOKIE 握手和分帧：不在范围内。

### 5.2 BIG（客户端 -> 主机）（`stream_connection_send_big`）

`TakionMessage { type = BIG(0), big_payload = BigPayload{...} }`（proto：第 9 节）：

| 字段 | 编号 | 值 |
|---|---|---|
| `client_version` | 1 | `takion.version` = 12（PS5）或 9（PS4） |
| `session_key` | 2 | ctrl 会话 id 字符串，不带末尾 NUL |
| `launch_spec` | 3 | 加密后 launch spec 的 base64 文本（5.3） |
| `encrypted_key` | 4 | 恰好 4 个零字节 |
| `ecdh_pub_key` | 5 | 本地公钥，未压缩 SEC1，65 字节（`04 || X || Y`） |
| `ecdh_sig` | 6 | `HMAC-SHA256(key = handshake_key, msg = ecdh_pub_key)`，32 字节 |

作为 Takion DATA 消息发送，参数为 `(chunk_flags, channel=1)`；缓冲区 2048 字节。分片：`mtu = min(mtu_in, mtu_out) - 50`；当 `mtu < total + 26`（第一片）或 `mtu < total + 25`（后续片）时，发送 `mtu-26` 字节（第一片，`send_message_data(flags 0)`）或 `mtu-25` 字节（`send_message_data_cont(flags 0)`）的分片；最后一片带 `chunk_flags = 1` 发送。在 `mtu = 1454-50 = 1404` 时，BIG 消息通常一片就能放下。`26/25` 这两个常量是 Takion 分帧开销（不在范围内）。

### 5.3 Launch spec

1. 构建 JSON 文本（模板见下），`size = strlen + 1`（**包括** NUL）。缓冲区上限 1024 字节。
2. 用 `rpcrypt.encrypt(counter = 0)`（AES-128-CFB128，第 3 节）加密一个 `size` 个**零字节**的缓冲区。由于明文全为零，这只是生成一个密钥流 `K`，其中 `K[0..16] = AES_bright(iv0)`，`K[16..32] = AES_bright(K[0..16])`，……（对生成的密文做 CFB 反馈）（这个展开已对照 CFB128 实现确认）。
3. 把 JSON 字节（包括 NUL）异或进 `K`。**这不是对 JSON 的常规 CFB 加密**：密钥流从零派生，然后再做异或。
4. Base64（标准字母表，带填充）-> `launch_spec` 字符串。

模板（`%u` 值）：`width`、`height`、`maxFps` 来自视频 profile；`bwKbpsSent` = profile 码率（kbps）；`mtu` = `mtu_in`；`rtt` = `rtt_us / 1000`；`handshakeKey` = 16 个握手密钥字节的 base64。附加项对 PS4 为空，对 PS5 为：
- 槽 6（在 `requestGameSpecification` 内，紧跟 `audioEncoderProfile` 之后）：`,"adaptiveStreamMode": "resize"`（注意冒号后的空格）
- 槽 7：H.265 和 H.265-HDR 为 `"videoCodec":"hevc",`，否则为 `"videoCodec":"avc",`
- 槽 8：H.265-HDR 为 `"dynamicRange":"HDR",`，否则为 `"dynamicRange":"SDR",`
参考实现中的一条注释说这"大概也适用于 ps4，但只针对 12"，也就是说只对 PS5 启用这一限定是猜测。

渲染示例（通过代入模板生成；JSON 在一行内，除所示之外没有空白）：

PS4（任意 RP-Version），1920x1080，60 fps，15000 kbps，mtu 1454，rtt 1 ms，握手密钥 `83cf931a6aa769a6c4485d19c15ccc52`（任意示例，第 10 节也使用它）：

```json
{"sessionId":"sessionId4321","streamResolutions":[{"resolution":{"width":1920,"height":1080},"maxFps":60,"score":10}],"network":{"bwKbpsSent":15000,"bwLoss":0.001000,"mtu":1454,"rtt":1,"ports":[53,2053]},"slotId":1,"appSpecification":{"minFps":30,"minBandwidth":0,"extTitleId":"ps3","version":1,"timeLimit":1,"startTimeout":100,"afkTimeout":100,"afkTimeoutDisconnect":100},"konan":{"ps3AccessToken":"accessToken","ps3RefreshToken":"refreshToken"},"requestGameSpecification":{"model":"bravia_tv","platform":"android","audioChannels":"5.1","language":"sp","acceptButton":"X","connectedControllers":["xinput","ds3","ds4"],"yuvCoefficient":"bt601","videoEncoderProfile":"hw4.1","audioEncoderProfile":"audio1"},"userProfile":{"onlineId":"psnId","npId":"npId","region":"US","languagesUsed":["en","jp"]},"handshakeKey":"g8+TGmqnaabESF0ZwVzMUg=="}
```

PS5，H.264/SDR，相同数值：

```json
{"sessionId":"sessionId4321","streamResolutions":[{"resolution":{"width":1920,"height":1080},"maxFps":60,"score":10}],"network":{"bwKbpsSent":15000,"bwLoss":0.001000,"mtu":1454,"rtt":1,"ports":[53,2053]},"slotId":1,"appSpecification":{"minFps":30,"minBandwidth":0,"extTitleId":"ps3","version":1,"timeLimit":1,"startTimeout":100,"afkTimeout":100,"afkTimeoutDisconnect":100},"konan":{"ps3AccessToken":"accessToken","ps3RefreshToken":"refreshToken"},"requestGameSpecification":{"model":"bravia_tv","platform":"android","audioChannels":"5.1","language":"sp","acceptButton":"X","connectedControllers":["xinput","ds3","ds4"],"yuvCoefficient":"bt601","videoEncoderProfile":"hw4.1","audioEncoderProfile":"audio1","adaptiveStreamMode": "resize"},"userProfile":{"onlineId":"psnId","npId":"npId","region":"US","languagesUsed":["en","jp"]},"videoCodec":"avc","dynamicRange":"SDR","handshakeKey":"g8+TGmqnaabESF0ZwVzMUg=="}
```

PS5 使用 H.265 HDR 时，只有 `"videoCodec":"hevc"` 和 `"dynamicRange":"HDR"` 不同。


其中的固定字符串（`sessionId4321`、`ps3`、`bravia_tv`、`android`、`5.1`、`sp`、`hw4.1`、`audio1`、`psnId`、`npId`、`US`、端口 `[53,2053]`）是硬编码常量，并非从真实会话派生。

### 5.4 ECDH

- 曲线 secp256k1。每个会话生成本地密钥对；`set_local_key` 只为测试存在。
- 公钥编码：未压缩点，65 字节（向量见第 10 节）。私钥：32 字节大端。
- `ecdh_sig = HMAC-SHA256(handshake_key, local_pub_65)`。
- **共享秘密** = 共享点的原始 x 坐标，32 字节大端，不经 KDF：结果就是 32 字节大端的 x 坐标，不做哈希。向量：第 10 节中的 `secret`。
- **参考实现不验证远端签名。** 派生步骤接收 `handshake_key` 和远端签名，但从不使用它们。测试向量表明远端签名是 `HMAC-SHA256(handshake_key, remote_pub_key)`（已通过重新计算确认）。Rust 移植可以验证它；对真实主机的行为未验证（INFERRED：应能通过）。
- 远端公钥必须是有效的 secp256k1 点（否则 OpenSSL `oct2point` 失败）。

### 5.5 BANG（主机 -> 客户端）（`stream_connection_takion_data_expect_bang`）

`TakionMessage{ type = BANG(1), bang_payload }`。解码器限制：`ecdh_pub_key` 最多 128 字节，`ecdh_sig` 最多 32 字节。处于 EXPECT_BANG 状态时的处理：
- 其他消息类型：DISCONNECT -> 远端断开；STREAMINFO -> 把原始消息暂存一次，在 BANG 之后重放（主机可能提前发送它）；其他任何消息记录警告后忽略。
- 以下情况失败（握手中止，state_failed）：`version_accepted == false`、`encrypted_key_accepted == false`、没有 `ecdh_pub_key`、没有 `ecdh_sig`、秘密派生失败。
- BANG 的其他字段（`server_version`、`token`、`session_key`、`extended_info`、`server_version_string`）会被解码但不使用。
- 成功时：存储 `ecdh_secret`，然后用相同的 `handshake_key` 和 `ecdh_secret` 创建**两个 gkcrypt 上下文**（`stream_connection_init_crypt`）：
  - `gkcrypt_local`（客户端 -> 主机，用于我们发送的包的 MAC 和加密）：**index 2**
  - `gkcrypt_remote`（主机 -> 客户端，用于验证 MAC 和解密音视频）：**index 3**
  - 每个都带 `key_buf_chunks = 0x40`。
- 加密上下文建立之前收到的包不做 MAC 检查；BANG 之前收到的音视频包会排队（"推迟"），之后再处理。

### 5.6 BANG 之后

1. 最多等待 5000 ms 等 `STREAMINFO`（`TakionMessage.type = STREAMINFO(13)`），除非已经暂存。它携带 `resolution[] {width, height, video_header}`（最多 8 个 profile）和 `audio_header`，后者必须恰好 14 字节（头部大小 0xe）。视频/音频的解释不在范围内。
2. 客户端按以下顺序发送：
   - `STREAMINFOACK`（type 14）：protobuf = `08 0e`（只有必需的 `type`）；Takion DATA，`(chunk_flags 1, channel 9)`。
   - `CONTROLLERCONNECTION`（type 21）：`controller_connection_payload { connected = true, controller_type = DUALSENSE(6) if DualSense enabled else DUALSHOCK4(2) }`，没有 `controller_id`；`(1, 1)`。
   - 用于麦克风的 `STREAMINFO`（type 13）：`stream_info_payload { audio_header = 14 bytes }`，没有可选字段；`(1, 1)`。头部字节（由 channels、bits、rate、frame_size = 16、1、48000、480 设置；参数顺序是 `(channels, bits, rate, frame_size)`，所以按调用的写法 channels = 16，bits = 1）：`01 10 00 00 bb 80 00 00 01 e0 00 00 00 01`（`buf[0]=bits, buf[1]=channels, BE u32 rate at 2, BE u32 frame_size at 6, BE u32 unknown=1 at 0xa`）。注意 `required bytes audio_header` 在 proto 中是必需的，而 `resolution` 为空。
3. 事件 CONNECTED；然后每 1000 ms 通过 DATA `(1, 1)` 发送 `HEARTBEAT`（type 3，protobuf `08 03`），直到停止。
4. 客户端的其他消息：`IDRREQUEST`（type 25）`(1, 2)`；带 `corrupt_payload{start,end}` 的 `CORRUPTFRAME`（type 5）`(1, 2)`；带 `disconnect_payload.reason = "Client Disconnecting"` 的 `DISCONNECT`（type 8）`(1, 1)`。
5. 空闲时处理的消息：DISCONNECT（存储原因；`"Server shutting down"` 表示正常关闭）、CONNECTIONQUALITY、CORRUPTFRAME、STREAMINFOACK。

---------------------------------------------------------------------------

## 6. gkcrypt（精确描述）

只有一个实现。PS4 和 PS5 用同一份代码（不检查目标）。

### 6.1 由握手密钥和 ECDH 秘密得到密钥和 IV

```
data[21] = [0x01, index, 0x00] || handshake_key[16] || [0x01, 0x00]
h[32]    = HMAC-SHA256(key = ecdh_secret[32], message = data)
key_base = h[0..16]          // AES-128 key for the key stream
iv       = h[16..32]
```

`index`：客户端->主机（本地）为 2，主机->客户端（远端）为 3。测试用的是 `42` 和 `3`（任何字节都可以）。向量：第 10 节。

### 6.2 `counter_add` 是**小端**的 128 位加法

`out = base + v`，其中 16 字节数组的字节 0 是最低有效字节，进位向字节 15 传播，在 2^128 处回绕。这与标准 AES-CTR（大端）不同。Rust：`u128::from_le_bytes(base).wrapping_add(v as u128).to_le_bytes`。

### 6.3 密钥流与加/解密

- 字节位置 `p`（`p % 16 == 0`）处密钥流的第 `j` 块：`KS(p + 16*j) = AES-128-ECB-encrypt(key_base, counter_add(iv, p/16 + j))`。
- `decrypt(key_pos, buf)` = `encrypt(key_pos, buf)` = 与密钥流异或，对未对齐的 `key_pos` 也正确：`pre = key_pos % 16`，从 `key_pos - pre` 开始生成 `ceil((pre + len)/16)*16` 字节密钥流，把 `ks[pre.. pre+len]` 异或进缓冲区。
- 向量：位置 `0x30` 和 `2^32 + 0x420` 处的密钥流；位置 `0x11` 和 `2^32 + 0x420` 处、长度 0x25 的加/解密（第 10 节）。
- `key_pos` 是 64 位；超过 2^32 的位置可用（已测试）。

### 6.4 GMAC 密钥派生与轮换

```
gmac_key(i, base, iv):
    d[32] = base[16] || counter_add(iv, i * 44910)      // 44910, not 45000
    md    = SHA-256(d)                                  // 32 bytes
    return md[0..16] XOR md[16..32]                     // 16 bytes
```

- 初始化时：`key_gmac_base = gmac_key(0, key_base, iv)`（base = AES 的 `key_base`；`i*44910 = 0`，所以 `d = key_base || iv`）；`key_gmac_current = key_gmac_base`，`key_gmac_index_current = 0`。
- 对索引 `i > 0`，`base` 参数是 `key_gmac_base`（GMAC 基础密钥，**不是** AES 密钥）。向量：第 10 节调用 `gen_gmac_key(1, key_initial, iv)`，其中 `key_initial` 代表 GMAC 基础密钥。
- 位于 `key_pos` 的包的索引选择：
  `key_index = (key_pos > 0 ? key_pos - 1 : 0) / 45000`。`-1` 很关键：恰好处于 45000 整数倍时仍使用前一个密钥。例如：`key_pos = 0x6b1de0 = 7020000 = 156*45000` -> 索引 155，而不是 156（向量只有用索引 155 才对得上；用 156 时 tag 会是 `60d8a8e2` 而不是 `20cca5f1`，已验证）。
- 状态机：
  - `key_index > current_index`：派生 `gmac_key(key_index, key_gmac_base, iv)`，把它**存储**为当前密钥，并设 `current_index = key_index`（只向前）。
  - `key_index < current_index`（迟到/乱序的包）：派生一个**临时**密钥，不动缓存；`key_index == 0` 时直接使用 `key_gmac_base`。
  - 相等：使用缓存的密钥。
- 线程安全：C 代码在 `gmac` 内部不加锁地修改 `key_gmac_current`；本地上下文由 `takion->gkcrypt_local_mutex` 保护，远端上下文只在 Takion 线程中使用。在 Rust 中让每个方向的状态只有单一所有者。

### 6.5 GMAC 计算

```
iv_gmac = counter_add(iv, key_pos / 16)          // integer division, key_pos need not be aligned
key     = (per 6.4)
tag16   = AES-128-GCM(key, iv = iv_gmac (16 bytes, i.e. non-96-bit IV),
                      aad = the whole packet bytes, plaintext = empty).tag
gmac    = tag16[0..4]                            // first 4 bytes
```

- IV 长度为 16 字节（`EVP_CTRL_GCM_SET_IVLEN = 16`）。使用 128 位 IV 的 GCM 通过 GHASH 派生 `J0`；要使用接受 16 字节 nonce 的 GCM 实现。
- Tag 是 16 字节 GCM tag 截断到前 4 字节（已验证：截断完整 tag 能复现每个向量）。
- 包作为 AAD 输入（`EVP_EncryptUpdate(ctx, NULL,..., buf, buf_size)`）。没有密文。
- 向量：第 10 节（low 和 high）。
- 在 "high" 测试用例中（`key_pos = 2^32 + 0x420`），测试结构体的 `key_gmac_base` 全为零（`memset`），且 `key_index = (2^32+0x420-1)/45000 = 95443 > 0`，所以 tag 是用 `gmac_key(95443, zeros, iv)` 计算的，而不是用提供的 `key_gmac_current`。要对上向量就得复现这一点（已验证）。

### 6.6 哪些加密、哪些只认证，以及 `key_pos` 的传递

- 用 gkcrypt **加密的载荷**：接收的视频/音频包数据（`decrypt(remote, packet->key_pos + 16, data, data_size)`），以及发送的 feedback-state 包和麦克风包（`encrypt(local, key_pos + 16, payload)`）。三者都用 **`key_pos + 16`** 作为密钥流位置（跳过 `key_pos` 处的第一个块；INFERRED：它属于 GMAC/IV 方案）。`grep` 没有发现其他 `gkcrypt_encrypt/decrypt` 调用方，所以 Takion 控制消息（第 5 节中的 protobuf 消息）**只有 MAC，不加密**（INFERRED，依据是没有调用）。
- **MAC 字段**（`base_type = buf[0] & 0xf`）：

| 包类型（base type） | MAC 偏移 | key_pos 偏移（u32 BE） |
|---|---|---|
| CONTROL (0) | 5 | 9 |
| VIDEO (2), AUDIO (3) | 0xa | 0xe |
| CONGESTION (5) | 7 | 0xb |

- **校验收到的包**：(1) 在 key_pos 偏移处读取 `key_pos_low`（u32 BE）；(2) 用密钥状态（6.7）扩展到 64 位，**不提交**；(3) 保存收到的 4 个 MAC 字节，并在缓冲区中将其置零；(4) 对 CONTROL 和 CONGESTION 包，还要把 4 个 key_pos 字节置零（VIDEO/AUDIO 不需要）；(5) 计算 `gmac(remote, key_pos64, whole_packet)`（6.5）并恢复 key_pos 字节；(6) 比较这 4 个字节；不一致 -> 丢弃该包；(7) 成功时提交 `key_state = key_pos64`。加密上下文建立后，不在表中的类型以 INVALID_DATA 失败。
- **发送**：MAC 字段置零，对 CONTROL/CONGESTION 在计算时把 key_pos 字段置零，然后恢复真实的 key_pos，并把 tag 写到 MAC 偏移处。feedback 包和麦克风包先写入 key_pos，再在带有 key_pos 的包上计算 MAC（它们的 MAC 偏移为 8 和 10）。
- **本地 `key_pos` 分配**：`key_pos_local` 从 0 开始；每个发送的包取 `key_pos = key_pos_local`，然后 `key_pos_local += size'`，其中 `size' = size + (size % 16)`（**原文如此**：加的是余数，不是向上取整；例如 17 变成 18，32 仍为 32）。每次调用的 `size`：protobuf DATA 消息为 `buf_size`（仅载荷），feedback/麦克风为 `payload_size + 16`，congestion 为 `0xf`。因此位置可能未对齐；代码能处理（6.3、6.5）。Rust 客户端应完全照搬（INFERRED：主机接受这种方式，因为它在真实主机上能工作；常规的向上取整也能避免重叠，但这里没有测试）。

### 6.7 32 位到 64 位的密钥位置

包只携带低 32 位。状态 `prev: u64`（初始为 0）。`request_pos(low, commit)`：

```
prev_low = prev as u32; high = (prev >> 32) as u32
if seq32_gt(low, prev_low) && low < prev_low        { high += 1 }   // wrapped forward
else if seq32_lt(low, prev_low) && low > prev_low && high != 0 { high -= 1 }  // late packet from before the wrap
res = (high << 32) | low
if commit { prev = res }
```

`seq32_lt(a,b)` 和 `seq32_gt(a,b)` 是 RFC 1982 比较，其中 `d = (i64)b - (i64)a`，`half = 1<<31`：
`lt = a != b && ((a < b && d < half) || (a > b && -d > half))`，`gt = a != b && ((a < b && d > half) || (a > b && -d < half))`。
只在 MAC 验证通过后提交；在 MAC 通过后解析消息和音视频包时，同样会提交。

### 6.8 密钥流缓存线程

纯属优化：密钥流是 `(key_base, iv, position)` 的纯函数，所以移植版可以按需计算（INFERRED；6.3 中的向量对直接生成成立，测试用 `key_buf_chunks = 0` 时就是直接生成）。

参考设计（`key_buf_chunks > 0` 时使用；生产环境用 0x40）：
- 状态：`chunks * 0x1000` 字节的 `key_buf`（环形，按 0x1000 对齐）、`key_buf_size`、`key_buf_populated`（有效字节数）、`key_buf_key_pos_min`（最旧有效字节的密钥位置）、`key_buf_start_offset`（该字节在环中的索引）、`last_key_pos`（曾请求过的最大 `key_pos + len`）、停止标志、互斥锁、条件变量（初始化）。
- 谓词 `should_generate = last_key_pos > key_pos_min + populated/2`。工作线程等待直到 `stop || populated < size || should_generate`。
- 工作线程循环，每次唤醒生成一个 0x1000 字节的块（256 个 AES 块）：
  1. 如果 `last_key_pos > key_pos_min + populated`（读取方已超出缓冲区）：**向前跳** `key_pos_min = (last_key_pos / 0x1000) * 0x1000`，`start_offset = 0`，`populated = 0`。
  2. 否则如果环已满（`populated == size`）：丢弃最旧的块：`start_offset = (start_offset + 0x1000) % size`，`key_pos_min += 0x1000`，`populated -= 0x1000`。
  3. **在释放互斥锁的情况下**，为 `key_pos = key_pos_min + populated` 生成块，写入环偏移 `(start_offset + populated) % size`，重新加锁，`populated += 0x1000`。
- 读取方 `get_key_stream(key_pos, buf, n)`：加锁；`last_key_pos = max(last_key_pos, key_pos + n)`；记下 `signal = should_generate`；如果 `key_pos < key_pos_min || key_pos + n >= key_pos_min + populated`（注意是 `>=`），则为未命中：记录警告，解锁，用 `gen_key_stream` 同步计算；否则从 `(key_pos - key_pos_min + start_offset) % size` 复制，环回绕时分两次复制；解锁；如果 `signal` 为真则唤醒工作线程。
- 关闭：在互斥锁下设置停止标志，发信号，join，销毁。
- 一个会话的两个 gkcrypt 上下文各有自己的线程。实际上只有远端那个用于解密音视频数据；本地那个不解密任何东西（它只加密 feedback/麦克风，而加密与解密是同一操作，同样使用缓存）。INFERRED：对 Rust 移植而言，按视频码率按需用 AES-NI/ARMv8-crypto 生成的开销很小；如果需要缓存，一个在 `last_key_pos` 之前预取的简单环就够了。

---------------------------------------------------------------------------

## 7. PS4 与 PS5 以及各 RP-Version 之间的差异

| 方面 | PS4 8.0 / 9.0 | PS4 10.0 | PS5 1.0 |
|---|---|---|---|
| 目标值 | 800 / 900 | 1000 | 1000100 |
| `Rp-Version` | "8.0" / "9.0" | "10.0" | "1.0" |
| 会话路径 | `/sce/rp/session` | `/sie/ps4/rp/sess/init` | `/sie/ps5/rp/sess/init` |
| Ctrl 路径 | `/sce/rp/session/ctrl` | `/sie/ps4/rp/sess/ctrl` | `/sie/ps5/rp/sess/ctrl` |
| `bright`/`ambassador` | echo_a/echo_b 公式 | PS4 密钥表 A/B，公式 3.1 | PS5 的表，不同的偏移 |
| IV HMAC 密钥 | `hmac_key_ps4_pre10` | `hmac_key_ps4` | `hmac_key_ps5` |
| `RP-StartBitrate` 头部 | 否 | 是 | 是 |
| `RP-StreamingType`、`RP-PadProcNo: 3` | 否 | 否 | 是 |
| Launch spec 附加项（`adaptiveStreamMode`、`videoCodec`、`dynamicRange`） | 否 | 否 | 是 |
| Takion 协议版本（BIG `client_version`） | 9 | 9 | 12 |
| 编解码器 | 仅 H.264 | 仅 H.264 | H.264/H.265/HDR |
| 1080p | 开启自动降级时，在普通 PS4（服务端类型 0）上降为 720p | 同左 | PS5 可以 |
| gkcrypt/ECDH/BIG/BANG 逻辑 | 相同 | 相同 | 相同 |
| 视频包头部解析（不在范围内） | v9 | v9 | v12 |

版本协商：第 2.3 节（不匹配时最多重试到 3 次请求，"5.0" -> PS4_9 的特殊处理）。用户指定 PS4 时默认目标是 10.0，因此只有通过服务端的 RP-Version 回复才会用到 8.0/9.0。PS4 的 Takion 版本与 RP-Version 无关，总是 9，因为它只取决于 `is_ps5`。INFERRED：代码中没有 PS4 固件到 RP-Version 的映射。

---------------------------------------------------------------------------

## 8. Rust 移植检查清单与陷阱

1. 会话请求：按 2.2 使用 `Rp-Version` / `RP-Registkey` 的大小写；要求解码后的随机数恰好 16 字节。
2. 不要把会话的 TCP 连接复用于 ctrl；ctrl 在新连接上发第二个 `GET`。
3. `RP-Auth` 的明文是原始的 16 个注册密钥字节，而会话请求中的 `RP-Registkey` 是截至第一个 NUL 的十六进制编码密钥。
4. Ctrl 计数器：本地和远端计数器分开，每次连接时重置；空载荷不推进计数器；头部的计数器顺序见 4.1。
5. 用 `0x1fe`（空）回复 `0xfe`；及时应答。
6. Launch spec 是 `JSON||NUL XOR CFB-keystream-of-zeros(counter 0)`，base64 带填充。包括 NUL 字节。
7. `counter_add` 是小端；密钥流对索引 `pos/16` 处的计数器块使用 AES-ECB；载荷解密使用 `key_pos + 16`。
8. GMAC：16 字节 IV 的 GCM，空明文，AAD = 把 MAC（以及对 CONTROL/CONGESTION 还有 key_pos）置零后的整个包，tag 截断到 4 字节；密钥索引 `(key_pos-1)/45000`（带 `key_pos>0` 保护），从 GMAC 基础密钥派生，每个索引偏移 44910；保留只向前的缓存，对旧索引使用临时密钥。
9. 用 6.7 的有状态规则扩展 32 位 key_pos；只在 MAC 成功后提交。
10. 本地 `key_pos` 推进有 `size + size % 16` 的怪癖（6.6）。
11. 两个方向都从相同的 `handshake_key` + `ecdh_secret` 派生，区别在于 `index` 字节（本地 2，远端 3）。
12. BANG 检查 `version_accepted` 和 `encrypted_key_accepted`；主机可能在 BANG 处理之前发送 STREAMINFO。
13. streaminfo 之后的发送顺序：STREAMINFOACK（channel 9）、CONTROLLERCONNECTION、STREAMINFO（麦克风头部），然后每秒一次 HEARTBEAT。
14. 可以用后备值（`mtu 1454`、`rtt 1 ms`）跳过网络测试（INFERRED 对真实主机可行）。

---------------------------------------------------------------------------

## 9. Protobuf

- Schema：proto2，`package tkproto`，用 nanopb 构建。Schema 约 461 行；直接从它生成 Rust 代码（例如用支持 proto2 的生成器）。它大量使用 `required`：nanopb 总是编码 required 字段，即使值为零（所以 `type = BIG(0)` 会输出为 `08 00`），这是根据 nanopb 的行为和 3 字节缓冲区大小 INFERRED 的。
- 顶层 `TakionMessage`：`required PayloadType type = 1;`，再加上每种类型一个可选载荷（字段编号 2-32）。`PayloadType` 枚举： BIG 0, BANG 1, INFO 2, HEARTBEAT 3, PACKETLOSS 4, CORRUPTFRAME 5, CURSOR 6, TIMER 7, DISCONNECT 8, LOG 9, HEADERREQUEST 10, DEBUG 11, SENKUSHA 12, STREAMINFO 13, STREAMINFOACK 14, XMBCOMMAND 15, CONNECTIONQUALITY 16, CLIENTMETRIC 17, PLAYTIMELEFT 18, SERVERMESSAGE 19, FPSCHANGE 20, CONTROLLERCONNECTION 21, CLIENTINFO 22, VIDEOCAPTURE 23, AUDIOCAPTURE 24, IDRREQUEST 25, GKTRACE 26, PERIODICTIMESTAMP 27, SERVERSETTINGS 28, DIRECTMESSAGE 29, MICCONNECTION 30, TAKIONPROTOCOLREQUEST 31, TAKIONPROTOCOLREQUESTACK 32.
- 本文档流程中用到的消息：

| 消息 | 方向 | 使用的字段 |
|---|---|---|
| `BigPayload` | tx | `client_version`(1,u32), `session_key`(2,string), `launch_spec`(3,string), `encrypted_key`(4,bytes: `00 00 00 00`), `ecdh_pub_key`(5,bytes 65), `ecdh_sig`(6,bytes 32) |
| `BangPayload` | rx | `encrypted_key_accepted`(3)、`version_accepted`(4)、`ecdh_pub_key`(8)、`ecdh_sig`(9)；还有：`server_version`(1)、`token`(2)、`session_key`(5)、`extended_info`(6, `EventCode`)、`server_version_string`(7) |
| `StreamInfoPayload`，含 `ResolutionPayload` | rx 和 tx | rx：`resolution`(1, repeated {width,height,video_header})、`audio_header`(2,bytes 14)；tx（麦克风）：只有 `audio_header` |
| `ControllerConnectionPayload` | tx | `connected`(2)=true，`controller_type`(3) = DUALSHOCK4(2) 或 DUALSENSE(6) |
| `DisconnectPayload` | 双向 | `reason`(1,string)，tx 值为 `Client Disconnecting` |
| `CorruptFramePayload` | 双向 | `start`(1)、`end`(2)，为序列号 |
| `ConnectionQualityPayload` | rx | 解码后只记录日志 |
| HEARTBEAT、IDRREQUEST、STREAMINFOACK | tx | 只有 `type` |

- 网络测试使用 BIG/BANG/TAKIONPROTOCOLREQUEST(ACK)/SENKUSHA 载荷：不在本文范围内。
- 在本规范涵盖的文件中，代码从不使用 `ClientInfoPayload`、`GkTracePayload` 等。

---------------------------------------------------------------------------

## 10. 测试向量（十六进制，字节顺序与数组中一致）

全部都已独立复现（见开头）。行号是每个数组声明的首行和末行。`key_pos` 值与测试中一致。

### test_ecdh

测试 `/ecdh`。大小：私钥 32，公钥 65（`04||X||Y`），签名 32，秘密 32。检查项：`ecdh_get_local_pub_key` 返回 `local_public_key`，且 `local_public_key_sig = HMAC-SHA256(handshake_key, local_public_key)`；`derive_secret(remote_public_key)` 返回 `secret`。独立检查：还有 `remote_public_key_sig == HMAC-SHA256(handshake_key, remote_public_key)`（测试本身没有断言这一点）。

`handshake_key`（16 字节）：

```
fc5d4ba03a353abb6a7fac791b17bb34
```

`local_private_key`（32 字节）：

```
16e75dcbda9855fb6befdd8aa5f16e7f46fde1d2279703601872d84b1538d900
```

`local_public_key`（65 字节）：

```
04f40af135a4889436cee52b5c73a33ec5ad0be0952f57f4f0ed0c80b0beda7c
a643789393a5947e9faa3f6795c9aa09a96325dfe850bfc3f1db62a50abfb0ff
f7
```

`local_public_key_sig`（32 字节）：

```
99b5cbb537180bfc55da437f4476a817c937fe561b8abe0c4112ab71f5a68d29
```

`remote_public_key`（65 字节）：

```
04dfef08bba856f2b44b8a0e4f44203f8e493feed43ce93afe5c64677720157c
5910156794ae5f024aad0ccefa14150aabee080b141276ea3ec0d565f46877a3
ca
```

`remote_public_key_sig`（32 字节）：

```
13c589e23b728524a99f968003a181305968f1bbb64dc4a76ccef6794ceb2d98
```

`secret`（32 字节）：

```
b81c6146e749738c9630ca13ff71e59b3bf94198d467a5a2bc7804928143ec1d
```

### test_key_stream

测试 `/key_stream`。`gkcrypt_init(index = 42, key_buf_chunks = 0)`。`key_base == gkcrypt_key`，`iv == gkcrypt_iv`。`gen_key_stream(key_pos = 0x30, 0x20 bytes) == key_stream`。`gen_key_stream(key_pos = 2^32 + 0x420, 0x20 bytes) == key_stream_high`。

`handshake_key`（16 字节）：

```
83cf931a6aa769a6c4485d19c15ccc52
```

`ecdh_secret`（32 字节）：

```
73c8d549c4d9db502ec044ea33648c6ac9f36c41b6a0504fe093defb619b0973
```

`gkcrypt_key`（16 字节）：

```
08816fa2e5558961d5a286d90eec5b8c
```

`gkcrypt_iv`（16 字节）：

```
2ae1bb3d84dc9aa9c352a4cf3ffb8b72
```

`key_stream`（32 字节）：

```
0f6d89855ba786745ba1fe5c81196cd554c41ccaf6e934a4892698b06212b31a
```

`key_stream_high`（32 字节）：

```
14319ff8be0817a4fc28490b1e5f7b7efae914dec6dfe75dd69c753f9462d52c
```

### test_endecrypt

测试 `/en_decrypt`。`gkcrypt_init(index = 42, chunks = 0)`；长度 0x25。`encrypt(key_pos = 0x11, clear_data) == enc_data`，对 `clear_data` 做 `decrypt` 得到相同的字节（异或是对称的，测试两次都输入 `clear_data`）。在 `key_pos = 2^32 + 0x420` 处用 `enc_data_high` 同理。

`handshake_key`（16 字节）：

```
14f1e6946c5dcea8b7aa4850f64d21ac
```

`ecdh_secret`（32 字节）：

```
0ceb7709834d7afc50b8468cc63c1e7c4e4a88934280c128e61ee9d41b8c6936
```

`gkcrypt_key`（16 字节）：

```
277aa51dacd15f0e5412face0dc4636a
```

`gkcrypt_iv`（16 字节）：

```
ef2040c2153c0266321f42bbf450344d
```

`clear_data`（37 字节）：

```
4e619f945d4b8ebd2a154d036acd49569cc75ce3e700179a38d9695345f90cb5
8c05650f70
```

`enc_data`（37 字节）：

```
23f48dd8aaf9589bb1944fad2b8daa8d2588faf8b6d417f45f78ecf54e3720b0
768107679a
```

`enc_data_high`（37 字节）：

```
2b9ee983274408b117f537a0d9c2c6059578b278fd178c52f4179dee3f62e630
01614cf4a1
```

### test_gmac

测试 `/gmac`。结构体被置零（`memset`），然后 `key_gmac_current = gkcrypt_key`，`iv = gkcrypt_iv`，`key_gmac_index_current = 0`。`gmac(key_pos = 0x69a0, buf)` = `gmac_expected`（索引 `(0x69a0-1)/45000 = 0`）。`gmac(key_pos = 2^32 + 0x420, buf)` = `gmac_expected_high`；这里 `key_gmac_base` 为零（memset），密钥索引为 95443，所以使用的密钥是 `gmac_key(95443, zeros, iv)`。

`gkcrypt_key`（16 字节）：

```
b64b1e653fbba7ab80b31e5a324decc0
```

`gkcrypt_iv`（16 字节）：

```
7cc8d0199edfd8c3b50f32ee36336a5a
```

`buf`（259 字节）：

```
0300180019000250210500000000000069a000f9f89824da560b74ec6815d31f
8543aad3cdb8502e90a4b085f3be9a4797c1ab5fa5fd625c261a54367230c32b
e02c5a8607f5dc1255b48e175be47f965586f0fb45e2f8e87d5f3a8bb0646c54
f68c4ea412a3267f225b1998bad4ad9f5f63af1f978c1749a33071d2b0492c75
a289da50fd9b0841982d8c0b9279ae602383ef5cdace71082d0b17625648c5e2
0f221ddcccc282a68eec1e040c08aaa2806c4fd36fc19b769a58aa2556eff2fd
77f0324e83e23025a55af1dfc875a2b62bfdacbc6309a1cc2bf546ef49838f0b
c147ac5a002eec1cd00a66b5ee9eadc9642dcb980f43a6e14ce79f2dab9401d7
528419
```

`gmac_expected`（4 字节）：

```
6f811097
```

`gmac_expected_high`（4 字节）：

```
4a309810
```

### test_gen_gmac_key

测试 `/gen_gmac_key`。`gen_gmac_key(index = 1, base = key_initial, iv) == key_result`。

`key_initial`（16 字节）：

```
beeba0f03d05707d3ac73cd732b94801
```

`iv`（16 字节）：

```
e87187e763e0df463dc2024a2cd29c45
```

`key_result`（16 字节）：

```
e3db92d9ddd36899aefd9b15e1a6878b
```

### test_gmac_split

测试 `/gmac_split`。设置同 `/gmac`。`gmac(key_pos = 0xadf0, buf) = gmac_expected`；`gmac(key_pos = 2^32 + 0x420, buf) = gmac_expected_high`（`key_gmac_base` 为零，索引 95443）。

`gkcrypt_key`（16 字节）：

```
35958187ebcb63549000d7d5bdf4c5f4
```

`gkcrypt_iv`（16 字节）：

```
b8defca448f04c3fd5940e1c046463b1
```

`buf`（548 字节）：

```
02001e00090020080103000000000000adf0024e002c6f3b6c2e4a279c503484
ea37c776ab92304361c71dcbc43594cc44e2fa8986475ec201394c9f67b36e35
4497f428e25112daf52c431c49462c53e3e97661872b7ae32fbb9f4d668a31bc
649d060d4add4221733c9721845365537af4577761ae0c7a4290fc6bbb386e52
b6e5260fd22af15650dd65149ee3b570675547cd8ec1baf672b1b4111b25d43d
19b5f5dd2fefd6d1afb4dc93e53cc3a464b3add3fc238486f7f910df156e0c6e
439a633bb53805f94a684afb95949d31fd843143850d8ebb66ca4d3b0a75e5eb
ded5f88285b2ccdb709ea9e2b0ac760128ea1039b7477882c9a42416c3e51602
469207db3ab0d0ddc015dc05c761e57d82d04c1744b4fa28d894c1f4d0b3506a
2581987b4967a219b241e5d2df9a4fc960ffb291e85f7767ffc0a17657eb6134
578075db03c553f5b3a861df0fb6e6c439a0cde9a632b8ba469c431649659d71
87f337e5e0c6df5e4cc5209b16ed132d63792bd0514400448c7c2cc68220caca
1f7fea71b7845b8c945b92b6efbe5f083d05b2fbcb5a01d416718d9ef58dae80
4090feef5da474f3e34a9a678ba6b55918614f425f2b7439a8305d8df1ad254f
41ca27da07754946d781aa2761569c294090220acd3a7bb48596078013123f25
27a0f626bdd1b095bd26ba49a6810731d3e125daab71b9651d13ab825295b362
a64848b8d8552698a1c957661cacb1c75ffa44c6d819018d411fc70f891def34
9a68778c
```

`gmac_expected`（4 字节）：

```
d66a07b7
```

`gmac_expected_high`（4 字节）：

```
f017953c
```

### test_gmac_multiple_of_key_refresh

测试 `/gmac_multiple_of_key_refresh`。`gkcrypt_init(index = 3, chunks = 0, handshake_key, ecdh_secret)`。`gmac(key_pos = 0x6b1de0 = 7020000 = 156*45000, data) == gmac_expected`；使用的密钥索引为 155。这个测试端到端地覆盖了密钥派生（6.1）、GMAC 基础密钥（6.4）和轮换。

`handshake_key`（16 字节）：

```
7058375091ead1377158ecb30bea2387
```

`ecdh_secret`（32 字节）：

```
3c3af0ecd6331bb16d244f4819de063dc70eac9570ac249286a724d07a375552
```

`data`（259 字节）：

```
0311a411a5000250210500000000006b1de00083f1c47971e4677cccb792078b
ba8a08d662f5075d4a2014b3e70e5c77fd6d60a3c548a9c061f984f63762acbc
1f5de44090547137ab337eaaa5f4c40903f4b6a12f022753c6a5b19c8fb469d6
5c7f795f1447cca88b37f7776d01f45b59ca96730a20f37ad1d27ffeb666f4db
10aff307ee498aa1a573d823830e0c0c3a49dcd80cc8e4b6f23c6d256a7da01c
3a8e0f3f2547118967c4f9acc7e29374c6fbdd4857ae53e2f4178062f309d8d4
7a466b08769c2981914e57af70b63278989e85f2e36915afd432540fd4a2fcf5
36dc0645f406a3382102fdf05175eab1f68e3935fd7574adbc3efbee7d0f2d76
befdee
```

`gmac_expected`（4 字节）：

```
20cca5f1
```


---------------------------------------------------------------------------

## 11. 不确定之处

- 注册密钥十六进制 bug（`nibble_char`）只有在注册密钥是 ASCII 十六进制时才处于潜伏状态（INFERRED，第 2.2 节）。
- 仓库中没有 launch spec、ctrl HTTP 请求、BIG/BANG 字节或 rpcrypt 零字节 CFB 密钥流的测试向量；只依据协议描述推导。
- 参考实现从不验证 BANG 的 ECDH 签名；真实主机是否总是发送 `HMAC(handshake_key, pub)`，只是从单元测试得知。
- `key_pos` 推进的怪癖（`size + size % 16`）是照搬 C 代码；主机是否容忍其他方案未经测试。
- 没有分析网络测试；跳过它是根据失败时的后备值 INFERRED 的。
- 键盘消息结构体大小（4.3）是根据字段宽度推断的，而不是根据对齐 pragma。
- 没有逐行比较 mbedTLS 代码路径；以 OpenSSL 分支为准（共享测试）。

## 实地记录（在线 PS5 Pro，固件 14.23）
- `403`，原因 `0x80108b13`：主机的"配对设备"PIN 界面打开时返回。不在已知原因表中。关闭该界面后重试。
- ctrl 登录约 2 s 后，主机会发送一条无效的 SESSION_ID 消息，所以我们回退到生成的会话 id。
