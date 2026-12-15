# PlayStation 远程游玩：注册（registration，PIN 码配对）

未在硬件上确认的条目标记为 **INFERRED**（推断）。
第 5 节的全部测试向量和第 2 节的密钥（key）/IV 推导都经过一个独立的 Python 重新实现交叉核对
（HMAC-SHA256，AES-128-CFB128 通过 openssl）。这些核对逐字节一致（pre-10 载荷（payload）密文、PS4/PS5 注册 bright、PS4/PS5 注册 IV）。

范围：局域网 PIN 码注册。PSN 的 "holepunch/RUDP" 变体（无 PIN 码）在第 6 节简要说明。

---------------------------------------------------------------------------

## 0. 目标版本

| 名称 | 值 |
|---|---|
| PS4_UNKNOWN | 0 |
| PS4_8 | 800 |
| PS4_9 | 900 |
| PS4_10 | 1000 |
| PS5_UNKNOWN | 1000000 |
| PS5_1 | 1000100 |

当 `t >= 1000000` 时目标为 PS5。
RP-Version 字符串：PS4_8 "8.0"，PS4_9 "9.0"，PS4_10 "10.0"，PS5_1 "1.0"，其他为 NULL。

下文所有内容都按 `target < PS4_10`（"pre10"：包括 PS4_UNKNOWN=0、PS4_8、PS4_9）与 `>= PS4_10`（PS4_10、PS5_*）分支。

---------------------------------------------------------------------------

## 1. 消息（message）序列

常量：端口 9295，搜索请求（request）后休眠 100 ms，搜索超时（timeout）3000 ms，响应（response）超时 3000 ms。

`regist_thread_func` 执行的序列，非 PSN 路径：

1. 生成 16 个随机字节 `ambassador`。这是加密（encryption）使用的每次注册随机数（nonce）。失败则中止。
2. 构造加密后的载荷（第 1.3 节）。
3. 构造 HTTP 请求头部（header）（第 1.2 节），未提供本地地址时 Host/`HOST:` 的值为 `"10.0.2.15"`。随便一个私有 IPv4 地址也可以。
4. 用 `getaddrinfo` 解析 `info.host`。若主机字符串包含 `':'` 则地址族为 AF_INET6，否则为 AF_INET，`SOCK_DGRAM`。
5. 在端口 9295 上进行 **UDP 搜索**：
   - 创建连向 `host:9295` 的 UDP 套接字。非广播模式下套接字先 `connect()`，再用 `send()` 发送请求；广播模式（`info.broadcast`）下设置 `SO_BROADCAST`，套接字绑定到 ANY:0，并使用 `sendto_broadcast`。
   - 发送 ASCII 字符串，**包括其 NUL 结束符**：PS5 为 `"SRC3\0"`，PS4 为 `"SRC2\0"`（5 字节）。只发送一个数据报（datagram），没有重传（retransmission）。
   - 总共最多等待 3000 ms 接收数据报，每次最多读取 0xff 字节。接受第一个长度 >= 4 且前 4 字节等于 `"RES3"`（PS5）或 `"RES2"`（PS4）的数据报。其他数据报被忽略，继续等待直到截止时间（deadline）。其余字节被忽略（不解析）。
   - 发送方地址（`recv_addr`，由 `recvfrom` 填入）就是 TCP 使用的地址。
6. 休眠 100 ms：PS4 不会立即接受请求。休眠期间收到停止请求即为取消。
7. **TCP 连接**到 `recv_addr`。非阻塞套接字，连接超时 3000 ms。端口是 `recvfrom` 返回的端口，即主机（console）的 UDP 源端口。**INFERRED**：该端口为 9295（与搜索发往的端口相同），因为不知道其他 TCP 端口。以 TCP/9295 为目标，并在硬件上验证。
8. 先发送 HTTP 头部字节，再发送载荷字节，各自超时 3000 ms。在同一 TCP 流上分两次发送（等价于一个拼接起来的请求）。
9. 接收响应（第 3 节）。
10. 关闭 TCP 套接字，发出 SUCCESS/FAILED/CANCELED 事件。成功时复制 `host.console_pin = info.console_pin`，这是一个记录用字段，并非来自线路。

主机上的前提条件：用户必须让 PS5 的“链接设备”（"Link Device"）或 PS4 的“添加设备”（"Add Device"）界面保持打开并显示 PIN 码；否则搜索会得到 ECONNREFUSED。PIN 码（`info.pin`，u32，由用户输入的 8 位十进制数）作为数字输入（测试向量使用 13374201）。

### 1.1 PS4 与 PS5 以及各固件版本的差异（汇总表）

| 方面 | PS4_UNKNOWN/8/9 (pre10) | PS4_10 / PS4 unknown >=10 | PS5_* |
|---|---|---|---|
| UDP 搜索探测 / 回复 | `SRC2` / `RES2` | 相同 | `SRC3` / `RES3` |
| HTTP 路径 | PS4_8、PS4_9：`/sce/rp/regist`；**PS4_UNKNOWN(0) 和 PS4_10：`/sie/ps4/rp/sess/rgst`** | `/sie/ps4/rp/sess/rgst` | `/sie/ps5/rp/sess/rgst`（PS5_UNKNOWN 和 PS5_1） |
| `RP-Version:` 头部 | PS4_8：无；PS4_9：`9.0`（当 `target >= PS4_9` 时发送） | `10.0` | PS5_1 为 `1.0`；PS5_UNKNOWN 没有版本字符串，因此不要使用它 |
| 载荷加密 | pre10 方案（2.2） | keys_0/keys_1 查表方案（2.3） | 相同方案，PS5 表 |
| aeropause 位置 | 0x11c 处 16 字节 | 0xc7 和 0x191 处各 8 字节 | 与 PS4_10 相同 |
| 内层头部 | `Client-Type: Windows` + `Np-Online-Id` 或 `Np-AccountId` | `Client-Type: <64 hex>` + `Np-AccountId`（始终如此；online id 被丢弃） | 与 PS4_10 相同 |
| 用于 IV 的 HMAC 密钥 | `hmac_key_ps4_pre10`（PS4_8、PS4_9） | `hmac_key_ps4` | `hmac_key_ps5` **仅限恰好为 PS5_1**；PS5_UNKNOWN 落到默认值 = `hmac_key_ps4`。这是个怪癖；坚持使用 PS5_1 |
| 响应键名 | `PS4-RegistKey`、`PS4-Mac`、`PS4-Nickname` | 相同 | `PS5-RegistKey`、`PS5-Mac`、`PS5-Nickname` |

实际的 `target` 由调用方选择（会话（session）代码，不在本文范围内）。会话代码中 PS5 默认为 `PS5_1`，PS4 默认为 `PS4_10`。

### 1.2 HTTP 请求头部

精确的文本模板：

```
POST <path> HTTP/1.1\r\n HTTP/1.1\r\n
HOST: <local_addr>\r\n
User-Agent: remoteplay Windows\r\n
Connection: close\r\n
Content-Length: <payload_size decimal>\r\n
```

注意第一行字面上就是 `POST <path> HTTP/1.1\r\n HTTP/1.1\r\n`。重复的 ` HTTP/1.1` 位于一个续行上（以空格开头）。这与官方客户端（client）一致；请逐字节复现。头部键名 `HOST` 是大写。

然后，仅当 `target >= PS4_9` 时：`RP-Version: <ver>\r\n`，再接结尾的 `\r\n`。
头部缓冲区为 0x100 字节。

示例（PS5，载荷 0x1e0+N 字节）：`POST /sie/ps5/rp/sess/rgst HTTP/1.1\r\n HTTP/1.1\r\nHOST: 10.0.2.15\r\nUser-Agent: remoteplay Windows\r\nConnection: close\r\nContent-Length: <n>\r\nRP-Version: 1.0\r\n\r\n`。

### 1.3 请求正文（载荷）布局

缓冲区为 0x400 字节；最小 0x1e0，否则 BUF_TOO_SMALL。`inner_header_off = 0x1e0`。

| 偏移（offset） | 长度 | 内容 |
|---|---|---|
| 0x000 | 0x1e0 | 用 ASCII `'A'`（0x41）填充（可以是随机值） |
| pre10: 0x11c | 16 | `aeropause_ps4_pre10(ambassador)` |
| >=10: 0x0c7 | 8 | `aeropause[8..16]` |
| >=10: 0x191 | 8 | `aeropause[0..8]` |
| 0x1e0 | M | AES-128-CFB128 加密的内层头部文本（第 1.4 节），counter 0 |

正文总大小 = `0x1e0 + M`；这就是 `Content-Length`。

对于 >=10，表偏移是在写入 aeropause *之前* 从填充字节中读取的：`key_0_off = buf[0x18D] & 0x1F`，`key_1_off = buf[0] >> 3`。使用默认的 `'A'` 填充时：`key_0_off = 0x41 & 0x1f = 1`，`key_1_off = 0x41 >> 3 = 8`（由算术推得）。如果随机化填充字节，必须在最终载荷中保留 `buf[0]` 和 `buf[0x18D]`，因为主机必须重新计算这些偏移。**INFERRED**（主机会读取它们；客户端只能证明推导过程）。最稳妥：使用 'A'。

### 1.4 内层头部明文（加密前）

- Online-ID 形式（仅 pre10，且给出 online id 时）：
  `Client-Type: Windows\r\nNp-Online-Id: <id>\r\n`
- Account-ID 形式：`Client-Type: <ct>\r\nNp-AccountId: <b64>\r\n`，其中 `<ct>` 对 pre10 为 `"Windows"`，对 >=10 为常量 64 位十六进制字符串
  `dabfa2ec873de5839bee8d3f4c0239c4282c07c25c6077a2931afcf0adc0d34f`，`<b64>` = 8 字节 `psn_account_id` 的 base64，写入 16 字节缓冲区。**INFERRED**：带 `=` 填充的标准 base64（12 个字符）。
- 对于 >=10，online-ID 总是被丢弃，因此只能使用 account-id 形式。
- 两种 id 都没有：INVALID_DATA。
- 不包含结尾的 NUL：`M = inner_header_size`（格式化文本的长度）。
- 以 counter 0 原地加密。

---------------------------------------------------------------------------

## 2. 密码学

基本原语：

- **IV**：`HMAC-SHA256(key = hmac_key[16 bytes], msg = ambassador[16] || counter as u64 big-endian[8])`，取**前 16 字节**。
- **密码算法（cipher）**：AES-128 **CFB128** 模式（整块反馈），无填充，密钥 = `bright`（16 字节），IV 如上；输出长度 == 输入长度；两个方向都按加密方向设置 AES 密钥（CFB 解密（decryption）也使用正向密码算法）。
- 加密和解密使用相同的 `(bright, ambassador, counter)`。注册对请求内层头部和响应都始终使用 counter = **0**。因此请求和响应共用同一个密钥和 IV（密钥流重用是协议的设计；不要去“修复”）。
- 按 `rpcrypt->target` 选择 `hmac_key`：
  - `PS5_1` -> `hmac_key_ps5` = `46 46 87 b3 49 ca 8c e8 59 c5 27 0f 5d 7a 69 d6`
  - `PS4_8`、`PS4_9` -> `hmac_key_ps4_pre10` = `ac 07 88 83 c8 3a 1f e8 11 46 3a f3 9e e3 e3 77`
  - 其他 -> `hmac_key_ps4` = `20 d6 6f 59 04 ea 7c 14 e5 57 ff c5 2e 48 8a c8`
  这些 16 字节常量足够小，可以直接复制（已用测试向量验证）。
- 对于 pre10 注册，加密目标被强制设为 PS4_9，因此 pre10 无论实际版本如何，总是使用 pre10 HMAC 密钥。

加密状态为 `{ target, bright[16], ambassador[16] }`。`ambassador` 是客户端在注册时生成的 16 个随机字节。`bright` 由 PIN 码推导（见下文）。

### 2.1 通用表约定

所有 `keys_0` / `keys_1` 表都是 512 字节数组，视为 16 x 32 矩阵；条目 `(i, off) = table[i*0x20 + off]`，i = 0..15，off = 0..0x1f。一次推导选取第 `off` 列（一个 5 位值），沿该列向下读取 16 字节。

### 2.2 Pre-10（PS4 8.x/9.x）

`bright`:
```
regist_aes_key = 3f 1c c4 b6 dc bb 3e cc 50 ba ed ef 97 34 c7 c9
bright = regist_aes_key
bright[0] ^= (pin >> 24) & 0xff
bright[1] ^= (pin >> 16) & 0xff
bright[2] ^= (pin >> 8)  & 0xff
bright[3] ^=  pin        & 0xff
ambassador = the random nonce
```
`aeropause_ps4_pre10(ambassador)`, `echo_b` = `e1 ec 9c 3a dd bd 08 85 fc 0e 1d 78 90 32 c0 04`:
```
aeropause[i] = ((ambassador[i] - i - 0x29) as u8) ^ echo_b[i]      (all u8 wrapping)
```

### 2.3 >= 10（PS4_10、PS5_1）

使用的表（每个都是 `[u8; 512]`，照原样复制）：

| 符号 | 用途 |
|---|---|
| `ps4_keys_0` | `bright` 推导（PS4） |
| `ps5_keys_0` | `bright` 推导（PS5） |
| `ps4_keys_1` | `aeropause`（PS4） |
| `ps5_keys_1` | `aeropause`（PS5） |

四个表各用一个 `static [u8; 512]`。这些推导的 PSN 变体使用逐字节相同的表，因此每个表一份副本就够了。

推导：
```
if target < PS4_10: error INVALID_DATA
keys_0 = is_ps5 ? ps5_keys_0 : ps4_keys_0 ; key_0_off must be < 0x20 else INVALID_DATA
bright[i] = keys_0[i*0x20 + key_0_off]                                  for i in 0..16
bright[0xc] ^= (pin >> 24) & 0xff
bright[0xd] ^= (pin >> 16) & 0xff
bright[0xe] ^= (pin >> 8)  & 0xff
bright[0xf] ^=  pin        & 0xff
crypt.ambassador = ambassador, crypt.target = target

aeropause:
  keys_1 = is_ps5 ? ps5_keys_1 : ps4_keys_1
  wurzelbert (u8) = is_ps5 ? (-0x2d as u8 = 0xD3) : 0x29
  aeropause[i] = ((ambassador[i] ^ keys_1[i*0x20 + key_1_off]) + wurzelbert + i) as u8 (wrapping)
```
注意 PIN 码 XOR 的字节位置在 pre10（字节 0..3）和 >=10（字节 12..15）之间不同。注意 `init_regist` 对 pre10 目标返回 INVALID_DATA，因此两种方案不能混用。

### 2.4 端到端伪代码（客户端侧，非 PSN）

```
ambassador = random16()
if target < PS4_10:
    bright = pre10_bright(pin); aero = pre10_aeropause(ambassador)
    payload[0x11c..0x12c] = aero
else:
    payload = [0x41; 0x1e0]
    k0 = payload[0x18d] & 0x1f ; k1 = payload[0] >> 3
    bright = keys_0[col k0] with pin XOR at bytes 12..15
    aero = aeropause(ambassador, k1)
    payload[0xc7..0xcf] = aero[8..16] ; payload[0x191..0x199] = aero[0..8]
iv0 = HMAC_SHA256(hmac_key(target), ambassador || 0u64_be)[..16]
payload[0x1e0..] = AES128_CFB128_encrypt(bright, iv0, inner_header_plaintext)
```
响应：`plain = AES128_CFB128_decrypt(bright, iv0, response_body)`，使用同样的 bright/iv0。

---------------------------------------------------------------------------

## 3. 响应处理与解析

1. 从 TCP 套接字读取 HTTP 响应头部到一个 1500 字节的缓冲区（`buf[1500]`）。读取器用状态机一直读到 4 字节序列 `\r\n\r\n`；每次等待的超时由一个 3000 ms 截止时间推出。错误：缓冲区满仍未遇到结束符 -> BUF_TOO_SMALL；超时 -> TIMEOUT；对端关闭 -> DISCONNECTED；其他 recv 错误 -> NETWORK。`header_size` = 直到并包括 `\r\n\r\n` 的字节数；`received_size` 可能更大（同一次 recv 中已收到的正文字节）。
2. 响应解析：必须恰好以 `"HTTP/1.1 "`（9 字节）开头，否则 INVALID_DATA；用 `strtol(base 10)` 读取状态码；状态码为 0 -> INVALID_DATA；状态行后面必须还有数据；然后按 3.1 解析头部行。
3. 若状态码 != 200：记录日志；查找头部 `RP-Application-Reason`（区分大小写），按十六进制解析，并记录对应的文本。结果：UNKNOWN。已知原因码：`0x80108b09` 注册失败（可能是 PIN 码错误），`0x80108b02` PSN ID 无效，`0x80108b10` 远程正在使用中，`0x80108b15` 远程游玩崩溃，`0x80108b11` RP-Version 不匹配，`0x80108bff` 未知。
4. 将 `Content-Length`（区分大小写匹配）读取为整数（base 0）。值为 0 或缺失 -> `INVALID_RESPONSE`。`content_size > 1500 - header_size` -> BUF_TOO_SMALL。
5. 从套接字读取，直到 `buf_filled_size >= content_size + header_size`，从此处开始另计一个 3000 ms 截止时间。超时 -> TIMEOUT；recv 返回零/出错 -> NETWORK；EAGAIN/EWOULDBLOCK 则重试。
6. 原地解密正文：以 counter 0 解密，其中 `payload_size = buf_filled_size - header_size`。返回值**不**检查。注意如果收到了多余字节，它可能超过 `content_size`（不截断；**INFERRED** 无害）。
7. 将解密后的正文按 HTTP 风格的头部行解析。

### 3.1 头部解析语义

输入：容忍 NUL 的字节缓冲区（在第一个 `\0` 处停止）。每行为 `Key: value`，以 `\r` 或 `\n` 结束（CR 和 LF 各自都算一个结束符；连续出现会产生空“行”，这些空行被跳过）。规则：
- 键在第一个 `:` 处结束；键为空 -> INVALID_DATA。`:` 后面可选的单个空格会被跳过。若缓冲区在 `:` 之后（或空格之后）立即结束 -> INVALID_DATA。
- 在非空行上遇到任何 `:` 之前就到达结束符 -> INVALID_DATA。
- 值为空（`: ` 后紧跟结束符）-> INVALID_DATA。
- **最后一个头部如果其所在行没有以 CR/LF 结束，会被静默丢弃。** 每一行都要以 `\r\n` 结束。
- 键名比较区分大小写。重复的键：全部按列表顺序处理，而列表顺序是**线路顺序的逆序**（条目是头插的），因此出现重复时，*最早*的那一行最后被处理，对覆盖式字段而言它胜出。

### 3.2 提取的字段（field）

| 线路键名 | 目标字段 | 格式 / 限制 | 必需 |
|---|---|---|---|
| `AP-Ssid` | `ap_ssid` `char[0x30]` | 字符串；若 `len >= 0x30` 记录错误并跳过 | 否 |
| `AP-Bssid` | `ap_bssid` `char[0x20]` | 字符串；`len >= 0x20` 时跳过 | 否 |
| `AP-Key` | `ap_key` `char[0x50]` | 字符串；`len >= 0x50` 时跳过 | 否 |
| `AP-Name` | `ap_name` `char[0x20]` | 字符串；`len >= 0x20` 时跳过 | 否 |
| `PS5-Nickname` / `PS4-Nickname` | `server_nickname` `char[0x20]` | 字符串；`len >= 0x20` 时跳过；键名取决于 **target** | 否 |
| `PS5-RegistKey` / `PS4-RegistKey` | `rp_regist_key` `char[0x10]` | **十六进制字符串** -> 字节（偶数长度，十六进制数字不区分大小写）；最多允许 16 字节，较短的补零（字段先被清零）；奇数长度 / 非十六进制 / 超过 32 个十六进制字符 -> 记录日志，密钥清零，`regist_key_found` 保持为 false | **是** |
| `RP-KeyType` | `rp_key_type` `u32` | 整数，base 0（所以 `"0x.."` 为十六进制，`"0.."` 为八进制，其他为十进制） | 否（默认 0） |
| `RP-Key` | `rp_key` `u8[0x10]` | 十六进制字符串，必须解码为**恰好 16 字节**（32 个十六进制字符），否则记录日志并清零 | **是** |
| `PS5-Mac` / `PS4-Mac` | `server_mac` `u8[6]` | 十六进制字符串，解码为**恰好 6 字节**（12 个十六进制字符，无分隔符），否则清零 | **是** |
| `RP-SupportCmd` | （仅记录日志） | 整数，base 0，记录日志 | 否 |
| 其他任何键 | 忽略（作为未知键记录日志） | | |

注册的主机记录还带有 `target` 和 PIN 码，二者都由调用方填入，并非来自线路。
RegistKey、RP-Key、Mac 中任意一个缺失/无效即失败：INVALID_RESPONSE。
字符串复制使用 `strlen`，要求有 NUL，因此值是纯文本（在较新的主机上 AP 字段通常为空/占位值，**INFERRED**）。

需要持久保存、供之后串流（stream）会话使用的输出：`rp_regist_key`（16 字节，用作“regist key”）、`rp_key`（16 字节，即“RP key”）、`rp_key_type`、`server_mac`、`server_nickname`，以及 `target`。

注意 RegistKey 在线路上是原始字节的十六进制字符串，而不是可打印的密钥文本。**INFERRED**：之后的会话代码使用这 16 个原始字节（会话代码不在本文范围内）。

---------------------------------------------------------------------------

## 4. 错误与超时

| 阶段 | 超时 / 条件 | 结果（错误码） |
|---|---|---|
| 随机数生成 | 失败 | FAILED |
| 载荷格式化 | buf < 0x1e0 -> BUF_TOO_SMALL；表/偏移错误 -> INVALID_DATA；没有 id -> INVALID_DATA | FAILED |
| 请求头部格式化 | `< 0` 或 `>= 0x100` | FAILED |
| getaddrinfo | 非零 | FAILED |
| UDP 搜索 | 总计 3000 ms 未收到匹配的 `RESx` -> TIMEOUT；`send` 错误 -> NETWORK；recv 时收到 ICMP 拒绝（ECONNREFUSED / WSAECONNRESET）-> NETWORK，并提示“保持链接设备 / 添加设备界面打开” | FAILED |
| 搜索后休眠 | 100 ms | 若请求停止则取消 |
| TCP 连接 | 3000 ms | FAILED（停止时为 CANCELED） |
| TCP 发送头部 / 载荷 | 各 3000 ms | FAILED |
| 响应头部 | 3000 ms | FAILED；按 H 分为 DISCONNECTED/NETWORK/BUF_TOO_SMALL |
| 响应不以 "HTTP/1.1 " 开头或 code==0 | | INVALID_DATA |
| HTTP 状态码 != 200 | | UNKNOWN；若有 `RP-Application-Reason` 则记录原因码 |
| Content-Length 缺失/为 0 | | INVALID_RESPONSE |
| content > 1500 - header | | BUF_TOO_SMALL |
| 响应正文 | 3000 ms 截止时间 | TIMEOUT / NETWORK |
| 解析 | 缺少 RegistKey/RP-Key/Mac | INVALID_RESPONSE |
| 停止管道 | 用户在任意等待中取消 | CANCELED 事件 |

最终事件：canceled、failed、success。PIN 码错误表现为 HTTP 非 200（原因 0x80108b09）**或**解密出乱码（**INFERRED**：PIN 码错误时 `bright` 不同，主机无法解密内层头部并回复非 200；客户端除了通过该回复之外无法察觉）。

给 Rust 实现者的说明：把基于 TCP 的 HTTP 交换当作 `Connection: close` 处理；读取响应头部直到 `\r\n\r\n`，然后读取恰好 `Content-Length` 个正文字节。

---------------------------------------------------------------------------

## 5. 测试向量（精确复制；全部经过独立重新实现验证）

### 5.1 注册向量

共用输入：
- `ambassador` = `13 37 de ad be ef c0 ff ee 42 63 68 69 61 6b 69`
- `pin` = `13374201`（十进制 u32）
- `psn_id` = `"TestUser1337"`

**aeropause_ps4_pre10**：`ambassador` 的 pre-10 aeropause 为
`0b e1 2f bb 4c 7c 99 4a 41 1e 2d 4c a4 19 f4 35`。

**pin_bright_ps4_pre10**：`init_regist_ps4_pre10(ambassador, pin)` -> `rpcrypt.bright` =
`3f d0 d6 4f dc bb 3e cc 50 ba ed ef 97 34 c7 c9`。

**request_payload_ps4_pre10**：用 `ambassador`、online id `TestUser1337` 和 PIN 码 13374201 为 PS4_9 构造载荷。预期大小 = 530（0x212 = 0x1e0 + 50），字节为：
- 字节 `0x000..0x11b`（284 字节）：`0x41`
- 字节 `0x11c..0x12b`（16 字节）：`0b e1 2f bb 4c 7c 99 4a 41 1e 2d 4c a4 19 f4 35`（即上面的 aeropause）
- 字节 `0x12c..0x1df`（180 字节）：`0x41`
- 字节 `0x1e0..0x211`（50 字节，密文）：
  `f2 fd 4d dc 86 21 da 3d 9f 35 f3 df 82 58 65 08 6f b5 ee d1 1e dd dd aa 5a ce 28 df 2f 13 9c 0c 66 6f ec 1c 4a dc 85 1d 2b c7 77 72 08 b4 f3 37 58 64`
  明文（50 字节）= ASCII `Client-Type: Windows\r\nNp-Online-Id: TestUser1337\r\n`，密钥 = 5.1 中的 bright，IV = `82 d0 4e 57 4b 5b 5d 30 bf c0 bb 72 7b 57 55 97`（用 pre10 HMAC 密钥和 counter 0 计算）。

（没有完整的 >=10 载荷向量。>=10 的各部分由 5.2 覆盖。）

### 5.2 加密向量

**bright_ambassador_ps4_pre10**，目标 PS4_9（认证流程，不是注册，但展示了 pre10 变换）：
- nonce `43 09 67 ae 36 4b 1c 45 26 62 37 7a bf 3f e9 39`
- morning `d2 78 9f 51 85 a7 99 a2 44 52 77 9c 2b 83 cf 07`
- bright 预期值 `a4 4e 2a 16 5e 20 d3 0f aa 11 8b c7 7c a7 dc 11`
- ambassador 预期值 `1d a8 b9 1f 6e 26 64 2e bc 08 8b 00 4f 01 5b 52`

**bright_ambassador**，目标 PS4_10（认证流程；需要 keys_a/keys_b 表，**注册不需要**；为完整起见列出；这些表是 `keys_a_ps4`、`keys_a_ps5`、`keys_b_ps4` 和 `keys_b_ps5`，每个都是 `[u8; 0x70*0x20 = 3584]`）：
- nonce `ae 92 e7 64 88 26 51 ef 89 01 8c fa 69 6c 69 38`
- morning `74 a5 9c 96 93 c2 08 3b a6 a8 4b a0 50 fa 8e 5a`
- ambassador 预期值 `92 be e2 19 b9 d5 b1 ab c6 49 45 77 a4 21 e9 bd`
- bright 预期值 `67 40 8c 5e 65 66 5a d2 91 a8 32 eb e2 d9 0a bb`

**iv_ps4_pre10**：`init_auth(PS4_9, nonce, morning)`，使用上面 pre10 测试的 nonce/morning：
- IV(counter=0) = `06 29 be 04 e9 91 1c 48 b4 5c 02 6d b7 b7 88 46`
- IV(counter=0x0102030405060708) = `3f d0 83 0a c7 30 fc 56 75 2d be b8 2c 68 a7 04`

**iv_regist_ps4**：`init_regist(PS4_10, ambassador, key_0_off=0, pin=0)`，ambassador = `3e 7e 7a 82 59 73 ad ab 2f 69 43 46 bd 44 da b5`，IV(counter 0) = `ac 48 99 77 f9 2a c5 5b b9 09 3c 33 b6 11 3c 46`。

**iv_regist_ps5**：`init_regist(PS5_1, <same ambassador>, 0, 0)`，IV(counter 0) = `90 44 40 82 73 f8 04 4d ca 76 7b 5a 16 39 4d 64`。

**bright_regist_ps4**：`init_regist(PS4_10, ambassador = dc a1 c8 4d fe 50 d6 57 22 da 09 65 42 31 e7 c2, key_0_off = 0x1e, pin = 78703893)`，预期 bright = `ed fc 1d c5 a2 fe 2d 7f 09 19 85 75 33 6c 13 16`。

**bright_regist_ps5**：相同输入，改用 `PS5_1`，预期 bright = `e2 9d 64 4c 14 1b 9d 61 74 31 a5 6d 34 cf c1 7f`。

**encrypt_ps4_pre10**：`init_auth(PS4_9, nonce, morning)`（pre10 的 nonce/morning），`encrypt(counter = 0x0102030405060708, in-place)`：
- a（5 字节）：输入 `13 37 c0 ff ee` -> `40 48 63 eb b4`
- b（16）：输入 `df a8 a3 d2 6a d7 f3 4c 4f 87 4c eb 8c 57 fb 3f` -> `8c d7 00 c6 30 25 3a 18 15 20 eb 26 f7 ed ab 15`
- c（20）：输入 `08 0d 80 c7 b2 2b 9f f3 e2 d7 c8 a5 b0 92 d5 00 8d e6 d7 74` -> `5b 72 23 d3 e8 d9 56 a7 b8 70 6f 68 cb 28 85 2a 06 a5 d2 e0`
- d（32）：输入 `a1 06 91 1b 49 74 e0 73 03 e8 47 42 08 4d 83 4e f3 26 14 7b de 2d f6 7d 47 96 8c 3b 66 95 7e 5d` -> `f2 79 32 0f 13 86 29 27 59 4f e0 8f 73 f7 d3 64 9d 80 7e 90 d1 f5 d8 18 e7 be 16 29 fb 48 2b f8`

**decrypt_ps4_pre10**：相同的密钥设置，`decrypt(counter = 0x0102030405060708)`：
- a（4）：`8d d2 1d fb` -> `de ad be ef`
- b（16）：`eb 22 4e b7 73 94 6a 31 6e dd e5 87 29 dc d5 6b` -> `b8 5d ed a3 29 66 a3 65 34 7a 42 4a 52 66 85 41`
- c（20）：`2b d8 1d 86 39 0e 2d d7 de 2d b5 bc ba 5e e9 78 ee c9 3b 18` -> `78 a7 be 92 63 fc e4 83 84 8a 12 71 c1 e4 b9 52 f2 bb cd 39`
- d（32）：`2b 80 da a0 5e 8d 2e 1d e1 95 16 b1 ed d2 c3 8a b8 cc 6c 42 57 8d c5 7d f1 5c 04 42 97 25 3a 91` -> `78 ff 79 b4 04 7f e7 49 bb 32 b1 7c 96 68 93 a0 86 a6 56 38 79 2a a8 03 67 9b f2 82 2d 1a 08 29`

测试向量的缺口：没有完整 >=10 请求载荷、`aeropause`（>=10）或响应解析的向量。建议自行检查：重新实现 `aeropause` 以及 PS4/PS5 注册推导，并与上面的 `bright_regist` 和 `iv_regist` 向量比较。响应解析器没有向量。

---------------------------------------------------------------------------

## 6. 通过 PSN 注册（无 PIN 码）

已实现，仅限 PS5。尚未作为一次独立配对（pairing）在主机上验证过（每个 `rp play --psn` 会话都运行同样的交换）。

**输入。** 一个与主机建立的 PSN 会话，并且第一个打洞已完成（`psn::Remote::punch`）。`Remote::regist_secret()` 给出 `customData1`（主机发布到会话中）、`data1` 和 `data2`（本客户端随启动命令发送的随机值）以及 8 字节 account id。它们代替 PIN 码。

**请求。** `Request::new_psn`（`crates/playstation/proto/src/regist.rs`）构造与第 1 节相同的头部和载荷，但使用 PSN 推导：`customData1` 按注册密码算法在 counter 0 下加密，bright=`data1`，ambassador=`data2`（AES-CFB128），然后代替 PIN 码异或进 `keys_0` 列；以及 PSN aeropause（`aeropause[i] = ((ambassador[i] - i + w) as u8) ^ keys_1[i*0x20+off]`，PS5 的 `w` = 0x2B，PS4 为 -0x29）。身份始终是 account id。Host 头部写的是打洞套接字的本地地址（读不到时为 `DEFAULT_LOCAL_ADDR`）。`new_psn` 拒绝低于 `PS4_10` 的目标，而引擎总是请求 `PS5_1`，所以这条路径仅限 PS5。

**传输。** 在打洞套接字上进行一次 RUDP 交换（`RudpChannel`）：INIT 和 COOKIE 握手（handshake），请求作为一条会话消息，整个响应在一个数据报中，然后是一个确认（ACK）和主机的 FINISH。响应按第 3 节解析。

**两个调用方，一个辅助函数。** `crates/playstation/engine/src/engine/remote.rs` 中的 `regist_on` 为二者执行上述步骤：
- `rp play --psn`：会话请求和控制登录随后在同一通道上进行。密钥只在该会话中存在。
- `engine::register_remote`（`rp psn register`）：注册后即停止。没有会话请求，也没有控制连接。它把密钥连同链路一起返回，调用方在丢弃链路之前先保存密钥（丢弃链路会离开 PSN 会话，这是一次网络调用，第二次 Ctrl-C 可能将其打断）。`RegistFile::from_result` 把结果转成一个普通的 `.regist` 文件（target、昵称、MAC、两个密钥），由 `RegistFile::save` 像 PIN 码配对一样保存。

**已有配对。** 不带 `--replace` 时 CLI 检查两次。在 PSN 之前，若某个 `.regist` 文件的昵称与输入的主机名称相同，则拒绝，且不做任何改动。MAC 只能从主机的回答中得知，因此 MAC 检查在主机已注册本设备之后才进行。此时若冲突（相同 MAC，或主机自己的昵称），旧文件保持不变，新密钥写入一个旁置文件 `<mac>.regist.new`（若已被占用则为 `.new2`……），以模式 0600 新建（`RegistFile::save_aside`）。读取方只看 `.regist` 文件，因此在有人把旧配对移走并重命名旁置文件之前，它不会被使用。保存失败时也写入旁置文件。带 `--replace` 时，`save` 把同一 MAC 的旧文件移为 `.bak`。仅昵称相同的另一台主机的文件保持原样。

**错误。** 收不到 RUDP 回答即为“console unreachable”。主机返回的 HTTP 错误报告为“The console did not accept this PSN account for Remote Play”，并附上第 4 节中的错误码和原因。

**未解决的问题**（需要主机）：
- 通过 PSN 注册得到的密钥能否用于局域网 TCP 会话（`rp play <ip> <file>`），还是只能通过 PSN 使用？
- 每次注册是否会在 PS5 上新增一个已链接设备条目（设置 > 系统 > 远程游玩），从而多次运行会堆积条目，还是主机对每个账户和设备复用同一个条目？

注册未使用：`aeropause` 的逆运算（注意它使用 PSN 公式：`ambassador[i] = ((aeropause[i] ^ k) + i - w)`，所以它求的是 PSN aeropause 的逆，而不是普通 aeropause 的逆）。

---------------------------------------------------------------------------

## 7. Rust 移植检查清单

1. 常量：4 个表 x 512 B（`ps4_keys_0`、`ps5_keys_0`、`ps4_keys_1`、`ps5_keys_1`），`echo_b`，`regist_aes_key`，3 个 HMAC 密钥，`client_type` 字符串。
2. Crate：`hmac` + `sha2`（HMAC-SHA256），`aes` + `cfb-mode`（或 `cipher` 的 CFB128 整块变体），`rand`，`base64`（account ID）。
3. 实现 `iv(ambassador, counter)`、`crypt(bright, iv, data)`（两个方向用同一个函数，做 CFB 解密/加密，**不是** CTR/CBC）。
4. 实现载荷构造器（1.3/1.4）以及三种推导（2.2、2.3）。
5. UDP SRC2/SRC3 -> RES2/RES3 探测，100 ms 休眠，TCP 连接，发送，读取响应，解密（counter 0），解析（3.1/3.2）。
6. 在接触硬件之前，先用 5.1 和 5.2 的向量验证。
