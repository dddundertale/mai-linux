# ADX3 / Noron 通信协议速查表

> 本文档通过提取 [Noron.exe](file:///mnt/data/maimai-linux/noron/app/Noron.exe)（v2.2.0.0）内嵌 Tauri 2 前端 JS 逻辑，并结合 [noron_bridge.log](file:///mnt/data/maimai-linux/logs/noron_bridge.log) 与实机抓包整理而成，用于 Linux 原生实现 [noron-native/](file:///mnt/data/maimai-linux/noron-native/)。

---

## 1. 支持的 USB 设备列表（VID / PID 与报告参数）

| 玩家 | 模式 | VID:PID | 十进制 | Windows `outId`/`inId`/`inOffset` | Linux Raw USB (`rusb`) | USB 接口（Linux） | 备注 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **1P** | Keyboard | `2e3c:5767` | `11836:22375` | `0x00` / `0x00` / `1` | `wValue=0x0200` / `0x0100`，32B 无前置 ID | 动态探测非 Boot 键盘 HID 接口 | 需避开 Boot Keyboard (`bInterfaceProtocol=1`)；前端键盘测试键位 `1P: wedcxzaq`, `SYS: 973*` |
| **1P** | HID | `2e3c:5750` | `11836:22352` | `0x01` / `0x01` / `1` | `wValue=0x0200` / `0x0100`，32B 无前置 ID | `If#3` | 实机描述符 `29B`：`06 00 ff ... 95 20 81 00 ... 95 20 91 00 c0`（32 字节 Input/Output、无 Report ID） |
| **1P** | IO4 | `0ca3:0021` | `3235:33` | `0x10` / `0x01` / `0` | `wValue=0x0210` / `0x0101`，64B 前置 `0x10` | `If#4` | SEGA IO4 模式，64 字节 Control + EP `0x83` |
| **2P** | Keyboard | `2e3c:5768` | `11836:22376` | `0x00` / `0x00` / `1` | `wValue=0x0200` / `0x0100`，32B 无前置 ID | 动态探测非 Boot 键盘 HID 接口 | 2P 键盘模式；前端键盘测试键位 `2P: 89632147`, `SYS: 973*` |
| **2P** | HID | `2e4c:5750` | `11852:22352` | `0x01` / `0x01` / `1` | `wValue=0x0200` / `0x0100`，32B 无前置 ID | `If#3` | 2P HID 模式 |
| **2P** | IO4 | `0ca3:0022` | `3235:34` | `0x10` / `0x01` / `0` | `wValue=0x0210` / `0x0101`，64B 前置 `0x10` | `If#4` | 2P IO4 模式 |
| **DFU** | Bootloader | `0e8f:8901` | `3727:35073` | - | - | - | 固件刷写模式（原生版禁用） |

### 枚举值定义
- **Player（高位掩码 `0xF0`）**：
  - `P1 = 0x00`
  - `P2 = 0x80`
- **Mode（低位掩码 `0x0F`）**：
  - `Keyboard = 0`
  - `HID = 1`
  - `IO4 = 2`

---

## 2. HID 控制命令协议

### 2.1 双版本命令号表（按 `verNum = resp[5]` 自动切换）
先以 `LEGACY.GET_MODE` (`0x47`, `'G'`) 查询设备信息；若返回的 `verNum >= 100`（实机 `4.113` 返回 `0x71 = 113`），后续写/读操作切换为 `V100` 命令号。**注意：部分指令的响应首字节仍回显 `LEGACY` 枚举值（已在下表注明）。**

| 命令名 | `LEGACY` (`verNum < 100`) | `V100` (`verNum >= 100`) | 响应首字节校验 | 用途 |
| :--- | :--- | :--- | :--- | :--- |
| `GET_MODE` | `71` (`0x47`, `'G'`) | `71` (`0x47`, `'G'`) | `0x47` | 读取模式/玩家/UUID/硬件与固件版本 |
| `SET_MODE` | `77` (`0x4D`, `'M'`) | `112` (`0x70`, `'p'`) | 无回读校验 | 设置模式与 1P/2P |
| `GET_SENS` | `82` (`0x52`, `'R'`) | `113` (`0x71`, `'q'`) | `0x52` (`'R'`) | 分 3 段读取 34 区触摸灵敏度 |
| `SET_SENS` | `87` (`0x57`, `'W'`) | `114` (`0x72`, `'r'`) | `0x57` (`'W'`) | 分 3 段写入 34 区触摸灵敏度（带 CRC-8） |
| `GET_TPDS` | `69` (`0x45`, `'E'`) | `115` (`0x73`, `'s'`) | 当前 `command.GET_TPDS` | 读取触屏延迟（滞留 / 队列） |
| `SET_TPDS` | `68` (`0x44`, `'D'`) | `116` (`0x74`, `'t'`) | 无回读校验 | 写入触屏延迟 |
| `GET_RGBT` | `72` (`0x48`, `'H'`) | `118` (`0x76`, `'v'`) | `0x48` (`'H'`) | 读取框体灯亮度与 RGB 颜色 |
| `SET_RGBT` | `73` (`0x49`, `'I'`) | `117` (`0x75`, `'u'`) | 无回读校验 | 写入框体灯亮度与 RGB 颜色 |
| `SET_OTA` | `66` (`0x42`, `'B'`) | `66` (`0x42`, `'B'`) | - | `[0x42, 0x4F, 0x54, 0x41]` (`"BOTA"`)，**原生版禁止调用** |
| `SET_MRAW` / `GET_MAPP` / `SET_MAPP` | `65` / `78` / `79` | `65` / `78` / `79` | - | 前端定义了枚举常量，v2.2.0.0 UI 未调用 |

### 2.2 控制传输帧结构（Linux Raw USB 实测差异）
- **Windows `HidD_*` 与 Linux Raw USB 的差异**：Windows `HidD_SetOutputReport` / `HidD_GetInputReport` 会自动处理/补齐前导 Report ID 字节（所以 `Noron.exe` 在 HID/Keyboard 下设置 `inOffset = 1`）。Linux 直接走 `libusb` (`rusb`) 控制传输时按描述符实际报文走线：
  - **IO4 (`0ca3:0021`/`0022`)**：64 字节，`SET_REPORT` (`wValue=0x0210`) 首字节前置 `0x10`，命令从 `buf[1]` 开始；`GET_REPORT` (`wValue=0x0101`) 返回即从 `buf[0]` 为响应首字节。
  - **HID (`2e3c:5750`/`2e4c:5750`) 与 Keyboard (`2e3c:5767`/`5768`)**：32 字节且**无 Report ID**，`SET_REPORT` (`wValue=0x0200`) 从 `buf[0]` 直接放命令字节（不前置 `0x00`/`0x01`）；`GET_REPORT` (`wValue=0x0100`) 返回即从 `buf[0]` 为响应首字节（实测 `47 01 a1 04 04 71 00 01 ...`）。
- 事务顺序：发送前先轮询排空 Interrupt IN（`EP 0x83`），发送 `SET_REPORT` 后在 `100ms` 窗口内持续排空 Interrupt IN，再执行 `GET_REPORT`。

### 2.3 各 HID 指令详情

1. **`GET_MODE` (`0x47`)**
   - 发送：`[0x47]`
   - 响应（`in_offset` 之后）：
     - `resp[0] == 0x47`
     - `player = resp[1] & 0xF0`（`0x00`=1P, `0x80`=2P）
     - `mode = resp[1] & 0x0F`（`0`=Keyboard, `1`=HID, `2`=IO4）
     - `uuid = f"{resp[2]:02X}"`
     - `hVer = f"{resp[3]:02X}"`
     - `fVer = f"{resp[4]}.{resp[5]:02d}"`（`verNum = resp[5]`）
   - 实机示例：`47 02 a1 04 04 71 ...` → `1P IO4`, `uuid=A1`, `hVer=04`, `fVer=4.113` (`verNum=113`)。

2. **`SET_MODE` (`0x4D` / `0x70`)**
   - 发送：`[cmd.SET_MODE, player | mode]`（例如 `P1 | HID` 在 V100 为 `[0x70, 0x01]`）。
   - 执行后设备将断开并按新 VID:PID 重枚举。

3. **`GET_SENS` (`0x52` / `0x71`)**
   - 分 `chunk = 0, 1, 2` 发送 3 次：`[cmd.GET_SENS, 0x45, 0x41, 0x44, chunk]`（`"EAD"` + `chunk`）。
   - 响应校验：`resp[0:5] == [0x52, 0x52, 0x53, 0x50, chunk]`（`'R'`, `"RSP"`, `chunk`）。
   - 数据解析：从 `resp[5]` 起每段包含 12 个大端 `uint16`（共 36 个槽位，取前 34 个），对应顺序为：
     `[d1, a8, d8, a7, d7, a6, d6, a5, d5, a4, d4, a3, d3, a2, d2, a1, e1, e8, e7, e6, e5, e4, e3, e2, b8, b7, b6, b5, b4, b3, b2, b1, c2, c1]`
   - 数值含义：范围 `0..1000`，数值越小越灵敏，越大越不灵敏。

4. **`SET_SENS` (`0x57` / `0x72`)**
   - 34 个灵敏度值末尾补两个 `0` 凑齐 36 个 `uint16`，分 `chunk = 0, 1, 2` 发送 3 次。
   - 载荷（30 字节）：`[cmd.SET_SENS, 0x52, 0x49, 0x54, chunk]`（`"RIT"` + `chunk`）+ 12 个大端 `uint16`（24 字节）+ 1 字节 CRC-8/MAXIM（多项式反射 `0x8C`，初值 `0x00`，覆盖前 29 字节）。
   - 响应校验：`resp[0] == 0x57` (`'W'`), `resp[1] == 0x4F` (`'O'`), `resp[2] == 0x4B` (`'K'`), `resp[4] == chunk`（`resp[3]` 忽略）。

5. **`GET_TPDS` (`0x45` / `0x73`) & `SET_TPDS` (`0x44` / `0x74`)**
   - `GET_TPDS` 发送：`[cmd.GET_TPDS]`；响应校验：`resp[0] == cmd.GET_TPDS`。
   - 字段：
     - `resp[1]`：`sleep`（触屏延迟-滞留，`0..255`）
     - `resp[2]`：`queue_raw`（触屏延迟-队列，`0..255`，单位 `0.25 ms`，UI 显示为 `queue_raw * 0.25`，仅固件 `verNum >= 110` 且为 `HID`/`Keyboard` 模式可用）
   - `SET_TPDS` 发送：`[cmd.SET_TPDS, sleep, queue_raw]`。

6. **`GET_RGBT` (`0x48` / `0x76`) & `SET_RGBT` (`0x49` / `0x75`)**
   - `GET_RGBT` 发送：`[cmd.GET_RGBT]`；响应校验：`resp[0] == 0x48` (`'H'`)。
   - 解析：`brightness = resp[1]`（`0..255`），`color = [resp[6], resp[7], resp[8]]`（`R, G, B`）。
   - 实机示例：`48 ff a1 04 04 71 ff ff ff ...` → `brightness=255, RGB=(255, 255, 255)`。
   - `SET_RGBT` 发送：`[cmd.SET_RGBT, brightness, r, g, b]`。

---

## 3. HID 按键实时输入帧（Interrupt IN / `EP 0x83`）

`readKeys()` 返回 12 个布尔值：`[BTN1..BTN8, SYS_0, SYS_1, SYS_2, SYS_3]`（其中 `SYS_0..3` 在前端对应键盘测试映射 `'9', '7', '3', '*'`，即 Service / Test / Left / Right）。

### 3.1 HID 模式输入帧（`buf[0] == 0x02`）
- 按钮 1..8 对应字节索引：`[4, 3, 2, 1, 8, 7, 6, 5]`，判断 `buf[idx] == 1`。
- 系统键 0..3 对应字节索引：`[12, 10, 9, 11]`，判断 `buf[idx] == 1`。

### 3.2 IO4 模式输入帧（`buf[0] == 0x01`）
按 `(byte_idx, bit_pos, idle_val)` 解析，按下条件为 `((buf[byte_idx] >> bit_pos) & 1) != idle_val`：
- 按钮 1..8（低电平有效，`idle_val = 1`）：
  - `BTN1`: `(29, 2, 1)`
  - `BTN2`: `(29, 3, 1)`
  - `BTN3`: `(29, 0, 1)`
  - `BTN4`: `(30, 7, 1)`
  - `BTN5`: `(30, 6, 1)`
  - `BTN6`: `(30, 5, 1)`
  - `BTN7`: `(30, 4, 1)`
  - `BTN8`: `(30, 3, 1)`
- 系统键 0..3（高电平有效，`idle_val = 0`）：
  - `SYS_0` (`9`): `(25, 0, 0)`
  - `SYS_1` (`7`): `(29, 1, 0)`
  - `SYS_2` (`3`): `(28, 1, 0)`
  - `SYS_3` (`*`): `(28, 6, 0)`

---

## 4. 串口协议

### 4.1 触摸串口（`/dev/mai_touch`，`COM3`，`9600 8N1`）
- 初始化序列：依次发送 ASCII 指令 `{HALT}`、`{RSET}`、`{STAT}`；退出时发送 `{HALT}`。
- 触摸帧格式：以 `(` (`0x28`) 开头、`)` (`0x29`) 结尾，中间固定 **7 字节** payload。
- 34 区域位映射 `(byte_idx, bit_pos)`，满足 `(payload[byte_idx] >> bit_pos) & 1 != 0` 即表示该区域被触摸：
  - `A1..A5`: `(0,0)..(0,4)`；`A6..A8`: `(1,0)..(1,2)`
  - `B1..B2`: `(1,3)..(1,4)`；`B3..B7`: `(2,0)..(2,4)`；`B8`: `(3,0)`
  - `C1..C2`: `(3,1)..(3,2)`
  - `D1..D2`: `(3,3)..(3,4)`；`D3..D7`: `(4,0)..(4,4)`；`D8`: `(5,0)`
  - `E1..E4`: `(5,1)..(5,4)`；`E5..E8`: `(6,0)..(6,3)`

### 4.2 LED 灯光串口（`/dev/mai_led`，`1P=COM21` / `2P=COM23`，`115200 8N1`）
- 协议帧（SEGA LED 板协议）：
  - 帧头：`0xE0`
  - 正文：`[dst=0x11, src=0x01, len(1 + payload), cmd, ...payload]`
  - 校验和：`sum(body) & 0xFF`（不含帧头 `0xE0`）
  - 转义：帧头 `0xE0` 之后的所有字节（正文 + 校验和）若等于 `0xE0` 或 `0xD0`，则替换为 `[0xD0, byte - 1]`。
- LED 测试指令：
  1. 设置全灯 RGB（`cmd = 0x32` = `50`）：payload `[0, 32, 0, r, g, b, 0]`
  2. 间隔 `10ms` 后刷新提交（`cmd = 0x3C` = `60`）：payload `[]`

---

## 5. `.cfg` 灵敏度导出格式
- 明文格式：`Sens:<34个冒号分隔整数>:\n`（按 `Ee.objectToArray` 顺序，即 `d1, a8, d8, ... , c2, c1`）。
- 剪贴板分享码：先对明文做 raw DEFLATE 压缩并 Base64 编码，前后包裹 `======` 区块及注释头。
