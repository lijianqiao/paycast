# 「带薪甩竿（PayCast）」架构设计文档 (Rust + Slint)

## 1. 项目定位与核心指标

**带薪甩竿（PayCast）** 是一款常驻于 Windows 任务栏边缘的轻量级像素风桌面互动小工具。工作间隙可随手进行 5~10 秒的极简垂钓，结合 LLM 动态生成独一无二的 `16×16` 像素海货、职场彩蛋与荒诞图鉴。

* **极致轻量**：常驻内存控制在 **15~25 MB**，空闲挂机时 CPU 占用接近 **0%**。
* **无感防打扰**：透明置顶、精准贴合任务栏顶边、非交互区域完美鼠标穿透。
* **职场安全感**：内置**全局老板键**一键隐身/静音，窗口标题彩蛋默认关闭且本地脱敏。
* **零等待手感**：通过后台预生成缓冲池，实现收杆瞬间弹出 LLM 现场绘制的像素战利品（0ms 延迟）。

---

## 2. 系统总体架构与线程模型

采用 **UI 主线程 + Tokio 后台异步运行时** 的双线程解耦架构，确保网络请求、SQLite 读写与音频合成绝不阻塞界面交互：

```text
+-----------------------------------------------------------------------+
|  UI 主线程 (Slint Event Loop, winit-software 后端)                     |
|  - 常驻透明小窗 (FishingOverlay) & 按需图鉴窗 (EncyclopediaWindow)     |
|  - 像素帧缓冲渲染 (SharedPixelBuffer<Rgba8Pixel>, 脏矩形/按需重绘)      |
|  - 钓鱼状态机 (Idle / Biting / Reeling / Caught / Hidden)              |
+---------------------------+---------------------------+---------------+
                            | mpsc::Sender<AppCommand>  ^ slint::invoke_from_event_loop
                            v                           |
+-----------------------------------------------------------------------+
|  后台异步运行时 (Tokio Runtime)                                        |
|  - LLM 预生成缓冲池 (OpenAI 兼容接口 + 容错降级 + 每日配额守卫)        |
|  - SQLite 持久化 (rusqlite, 战利品/图鉴/摸鱼战绩/配置)                 |
|  - Windows 系统集成 (任务栏贴边、DPI 监听、热区穿透、全局老板键)       |
+-----------------------------------------------------------------------+
```

* **渲染后端选型**：强制启用 Slint 的 **`software` 软件渲染器**（`SLINT_BACKEND=winit-software`）。针对 `240×180` 像素画布，软件渲染零显存占用、无 GPU 上下文开销，可稳定将常驻内存压在 20MB 左右。

---

## 3. 目录结构与模块划分

```text
paycast/
├── Cargo.toml
├── build.rs                 # Slint 编译脚本 (slint_build::compile)
├── ui/                      # Slint 声明式界面
│   ├── fishing_overlay.slint    # 常驻透明钓鱼小窗 (逻辑 120x90 -> 240x180)
│   ├── catch_card.slint         # 鱼获弹出卡片 (悬浮在渔夫上方)
│   ├── encyclopedia.slint       # 独立图鉴、摸鱼战绩 & 设置窗口 (按需创建/销毁)
│   └── components/              # 像素风按钮、稀有度徽章、张力条
└── src/
    ├── main.rs              # 入口：单实例锁、初始化日志/SQLite/Tokio/Slint
    ├── os/                  # Windows 原生集成 (windows-rs)
    │   ├── taskbar.rs           # 任务栏坐标检测、DPI 缩放适配与自动贴边
    │   ├── click_through.rs     # 动态鼠标穿透 (WS_EX_TRANSPARENT 热区判定)
    │   ├── hotkey.rs            # 全局快捷键 (老板键一键隐身 / 快捷收杆)
    │   └── context.rs           # (可选) 时间段 & 活跃进程类型本地脱敏提取
    ├── game/                # 钓鱼核心逻辑与像素渲染
    │   ├── state.rs             # 状态机 (Idle -> Biting -> Reeling -> Caught)
    │   ├── renderer.rs          # 120x90 逻辑画布 -> 整数倍最近邻放大 -> Rgba8Pixel
    │   ├── pixel_decoder.rs     # LLM 16x16 矩阵严格校验、自动修补与解码
    │   └── audio.rs             # 8-bit 极简合成音效 (水花、咬钩、收杆、脱钩)
    ├── llm/                 # 动态海货生成引擎
    │   ├── client.rs            # OpenAI 兼容接口封装 (支持自定义 Base URL/Model)
    │   ├── prompt.rs            # 结构化 JSON Schema Prompt 与职场彩蛋注入
    │   ├── pool.rs              # 预生成缓冲池 (预拉取队列 + 并发防抖 + 限流)
    │   └── fallback.rs          # 断网/限流/解析失败时的本地兜底像素鱼库
    └── storage/             # 本地持久化
        └── db.rs                # SQLite (rusqlite) 图鉴、战绩统计与配置表
```

---

## 4. 关键技术方案与优化设计

### 4.1 双窗口策略与 Windows 原生集成 (`src/os/`)

1. **常驻窗口 (`FishingOverlay`)**：
   * 无边框、透明背景、置顶（`always-on-top`）。
   * 通过 `SetWindowLongPtrW` 添加 `WS_EX_TOOLWINDOW` 样式，彻底隐藏自身在任务栏和 `Alt+Tab` 列表中的图标。
   * **单实例互斥锁**：启动时创建 Windows Named Mutex（`Global\PayCast_SingleInstance`），防止重复打开多个渔夫。
   * **精准贴边与多屏 DPI 适配**：调用 `SHAppBarMessage(ABM_GETTASKBARPOS)` 获取主屏任务栏矩形，结合 `GetDpiForWindow` 计算物理像素偏移，将窗口底部精准对齐任务栏顶边。监听显示分辨率变化，自动重算位置；支持按住渔夫沿任务栏水平拖动并持久化 X 坐标。
   * **动态鼠标穿透**：后台以低频定时器（15Hz，仅在窗口可见时运行）调用 `GetCursorPos` 检测鼠标是否落在可交互热区（渔夫、浮漂、鱼篓、张力条、鱼获卡片）内：
     * **热区内**：移除 `WS_EX_TRANSPARENT`，正常响应悬停与点击。
     * **热区外**：添加 `WS_EX_TRANSPARENT`，点击完全穿透到底层软件或桌面。
2. **老板键极速隐身 (`hotkey.rs`)**：
   * 注册全局快捷键（默认 `Alt + Shift + H`，可自定义），按下后瞬间隐藏常驻窗口、停止音效并挂起渲染定时器；再次按下无缝恢复。
   * 同时支持绑定“快捷收杆键”（如 `Alt + Shift + F`），咬钩时无需移动鼠标即可盲操收杆。
3. **按需窗口 (`EncyclopediaWindow`)**：
   * 平时不实例化；点击鱼篓或托盘菜单时创建并显示（包含图鉴、带薪摸鱼统计、API 配置），关闭窗口时直接 `drop` 释放内存。

### 4.2 自适应帧率与低功耗像素渲染 (`src/game/`)

* **整数倍锐利缩放**：内部在 `120×90` 逻辑画布绘制，通过整数倍最近邻采样写入 `SharedPixelBuffer<Rgba8Pixel>`，保证像素边缘绝对锐利。
* **状态驱动降频**：
  * `Hidden`（老板键隐身）：**0 FPS**，完全挂起渲染定时器。
  * `Idle`（挂机等鱼）：**6~8 FPS**，仅在浮漂位置或气泡帧发生变化时重绘。
  * `Biting` / `Reeling`（咬钩与 3 秒拉扯）：切换至 **30~60 FPS**，保证张力条操作手感丝滑。
  * `Caught`（展示鱼获卡片）：回落至 **10 FPS**，仅保留轻微待机动画。

### 4.3 “零等待” LLM 预生成缓冲池与容错 (`src/llm/`)

1. **预拉取队列 (`pool.rs`)**：
   * 启动或队列余量 `< 2` 时，后台异步向 LLM 请求 1 条海货存入内存队列（内置请求锁，防止并发重复拉取）。
   * 收杆成功瞬间从队列弹出（0ms 延迟），同时后台静默补货。
2. **隐私脱敏与职场彩蛋 (`context.rs`)**：
   * 窗口感知功能**默认关闭**，需用户在设置中手动开启。
   * 开启后仅在本地将活跃进程归类为抽象标签（如 `coding`、`browser`、`meeting`、`document`、`overtime_night`、`friday_afternoon`），**绝不上传任何具体文档名、URL 或聊天标题**给 LLM。
3. **严格解码与降级 (`pixel_decoder.rs` & `fallback.rs`)**：
   * 校验 `matrix` 是否为 16 行×16 列、色值索引是否越界；若出现轻微格式偏差（如少 1 行）则自动补齐透明像素，若严重损坏或断网/限流，则无缝降级至内置本地鱼库，保证游戏永不报错中断。

#### LLM 结构化输出协议 (JSON Schema)

```json
{
  "name": "眼圈发黑的 502 荧光水母",
  "rarity": "epic",
  "weight_g": 404,
  "flavor_text": "常年栖息在网关超时边缘，周五下午五点后会发出微弱的下班信号。",
  "palette": ["transparent", "#1A1C2C", "#5D275D", "#EF7D57", "#73EFF7"],
  "matrix": [
    "0000011111100000",
    "0001122222211000"
  ]
}
```

### 4.4 数据存储 Schema (`src/storage/db.rs`)

单文件 SQLite 存储于 `%APPDATA%/paycast/data.db`：

| 表名 | 核心字段 | 说明 |
| :--- | :--- | :--- |
| `catches` | `id`, `name`, `rarity`, `weight_g`, `flavor_text`, `palette_json`, `matrix_text`, `context_tag`, `ai_extra_note`, `caught_at` | 存储所有战利品与像素矩阵；`ai_extra_note` 缓存图鉴里的“大厨菜谱/古董鉴定”结果，避免重复消耗 Token |
| `daily_stats` | `date`, `cast_count`, `catch_count`, `slacking_seconds` | 记录每日甩竿次数、收获数与带薪摸鱼时长，用于图鉴顶部的“摸鱼战绩”展示 |
| `settings` | `key`, `value` | 存储 API Endpoint、API Key、模型名、咬钩频率、静音开关、老板键绑定、窗口标签彩蛋开关 |

---

## 5. 核心依赖选型 (`Cargo.toml`)

* **UI 框架**：`slint`（启用 `backend-winit`、`renderer-software`）
* **Windows 原生 API**：`windows`（启用 `Win32_UI_WindowsAndMessaging`、`Win32_UI_Shell`、`Win32_UI_HiDpi`、`Win32_Foundation`、`Win32_System_Threading`）
* **全局快捷键 & 托盘**：`global-hotkey`、`tray-icon`
* **异步与网络**：`tokio`、`reqwest`、`serde`、`serde_json`
* **本地存储**：`rusqlite`（启用 `bundled` 特性，零外部 DLL 依赖）
* **音频合成**：`rodio`

---

## 6. 分阶段开发里程碑

| 阶段 | 核心交付物 | 验收标准 |
| :--- | :--- | :--- |
| **M1: 桌面底座** | 单实例锁 + 透明置顶小窗 + 任务栏贴边(含 DPI) + 动态鼠标穿透 + 托盘退出 + 老板键隐身 | 稳稳“坐”在任务栏上，空白处点击穿透，老板键一键秒隐，常驻内存 `< 25MB` |
| **M2: 钓鱼手感** | 状态机 + `120×90` 像素小人/鱼线/浮漂动画 + 3 秒张力条收杆 + 本地 Mock 鱼获卡片 | 跑通“等鱼 → 咬钩 → 拉扯收杆 → 弹出卡片”闭环，空闲 CPU 接近 0% |
| **M3: LLM 盲盒** | OpenAI 兼容客户端 + 预生成缓冲池 + `16×16` 矩阵容错解码器 + SQLite 持久化 | 收杆 0ms 弹出 AI 现场画的像素海货，断网自动降级，重启数据不丢失 |
| **M4: 图鉴与彩蛋** | 按需拉起的图鉴窗口（筛选/搜索/AI 鉴定/摸鱼战绩）+ 本地脱敏职场彩蛋 + 8-bit 合成音效 | 图鉴关闭后内存回落；支持盲操收杆与不同时段彩蛋 |