# FasTab v2.x 架构迁移计划：Rust Core + 原生 AppKit / SwiftUI

> **核心目标**：以「极致性能、极致轻量、100% 原生 macOS 质感」为标准，将 UI 层从 vendored GPUI/Metal 全面迁移至 **SwiftUI（设置页）+ 纯 AppKit `NSPanel`（补全弹窗）**，Rust 专注做高性能核心（补全引擎、PTY、CLI、IPC、IME、权限、更新与文件监听）。

---

## 一、性能与体积目标（v1.0.1 实测 vs v2.0 目标）

> **测量口径**：目标值和实测值必须在同一台机器、同一 macOS 版本、安装后的 release 包上比较，各取三轮。内存用 `footprint`（`scripts/memory-usage.sh`），空闲值在最后一次补全后静置 30 秒再读。上屏延迟从 `EditBufferHook` 到达桌面进程算起，到弹窗的 `CATransaction` 提交为止，用 signpost 记录，取 200 次的 p50 和 p95；`< 1 ms` 指 p50，不含引擎耗时和屏幕刷新。没有按此口径测过的数字只算预期，不写进发行说明。

| 指标 | v1.0.1（GPUI 0.3.0 实测） | v2.0 目标（Rust Core + AppKit/SwiftUI） | 核心收益来源 |
| --- | --- | --- | --- |
| **常驻主进程 `phys_footprint`** | `18 MB` | **`8–12 MB`** | 彻底移除 GPUI/Metal/resvg/taffy/font-kit |
| **设置窗口打开 `phys_footprint`** | `33 MB`（峰值 `38 MB`） | **`15–22 MB`** | 无 `14.4 MB` Metal 双缓冲表面，原生 SwiftUI `Form` |
| **补全弹窗按键到上屏延迟** | `~2–4 ms` | **`< 1 ms`** | 纯 AppKit `NSPanel` + CoreText/CALayer 零拷贝直绘 |
| **安装包 DMG 体积（arm64）** | `14.26 MB` | **`6–8 MB`** | 裁剪 200+ 图形/渲染 crate 与 Metal shader |
| **Rust CI 全量编译耗时** | 基准 `1.0×` | **`~0.45×`（提速 2×+）** | 不再编译 `gpui` / `resvg` / `taffy` / `objc2-metal` |
| **`fterm` 单 tab 内存** | `~3.0 MB` | **保持 `~3.0 MB`** | `fterm` / `ftab` / `FastabInputMethod` 零回退 |

---

## 二、目录布局

**Rust 在 `crates/`，macOS 原生 UI 在 `macos/`，构建打包在 `scripts/`。** 目录随阶段建立，不提前放空骨架。

```text
macos/                              # SwiftPM 包，无 Xcode 工程
├── Package.swift                   # Swift 6，macOS 13+
├── Sources/
│   ├── SettingsCore/               # [Phase 1] 协议、socket、状态与首次设置流程；不依赖窗口，可单测
│   ├── FastabSettings/             # [Phase 1] AppKit 窗口 + SwiftUI 页面
│   ├── FastabOverlay/              # [Phase 2b] NSPanel、行绘制、描述浮窗、图标缓存
│   └── FastabApp/                  # [Phase 2c] 主进程入口与 NSStatusItem
└── Tests/

crates/fastab_desktop/src/
├── settings_process.rs             # 启动设置应用、连接生命周期
├── settings_session.rs             # [Phase 1] 代设置应用执行权限、登录项、更新、设置写入
├── settings_theme.rs               # [Phase 1] 主题目录（GPUI 与原生共用）
└── settings_ui/                    # GPUI 设置页，Phase 1 验证后删除

crates/fastab_core_ffi/             # [Phase 2b] Rust ↔ Swift 的唯一 C 边界
```

---

## 三、架构

```mermaid
flowchart LR
    FTERM["fterm"] <-->|"Unix socket + Protobuf"| CORE
    IME["FastabInputMethod.app"] -->|"光标坐标"| CORE
    subgraph App["Fastab.app（app.fastab，常驻）"]
        CORE["Rust Core：引擎、IPC、AX、更新、权限"]
        UI["补全弹窗与托盘<br/>Phase 2 前为 GPUI，之后为 AppKit"]
        CORE <--> UI
    end
    subgraph Settings["FastabSettings.app（app.fastab.settings，短命）"]
        SUI["SwiftUI 窗口"]
    end
    CORE <-->|"settings-pid.sock，逐行 JSON"| SUI
```

两条边界：

1. **设置应用只画窗口。** 它有自己的 bundle ID，在它那里调用 `AXIsProcessTrusted`、`SMAppService.mainApp` 得到的是它自己的答案，不是 FasTab 的。因此权限检查与修复、登录项、更新、`settings.json` 写入全部留在主进程，窗口只发请求、收完整状态。协议由 `crates/fastab_desktop/testdata/settings-protocol.json` 固定，Rust 与 Swift 的测试读同一份文件。
2. **设置应用不走 FFI。** FFI 只服务 Phase 2 的弹窗和托盘。

---

## 四、迁移路线

工作在 `v2/native-macos-ui` 分支，版本号 `2.0.0-beta.x`。每个阶段都遵守：

- **先切换，后删除。** 新实现上线时旧实现保留为回退开关；在安装版上验证过一个 beta 后，才在下一个 beta 删除。
- **阶段门槛。** CI 通过只说明能编译、单测和冒烟通过。焦点、光标、授权、内存要在安装版上实测，通过后才进入下一阶段。

### Phase 0 + 1：SwiftUI 设置应用（`2.0.0-beta.1`）

- [x] `macos/` SwiftPM 包，CI 的 Swift 任务（测试、release 构建、真实窗口冒烟测试）。
- [x] 主进程侧 `settings_session.rs` 与共享协议文件。
- [x] 6 个页面（外观、通用、补全、权限、更新、关于）、首次授权页、「设置完成」页、中英双语、应用内更新。
- [x] 界面按确认过的设计稿（2026-12-15）：顶部图标标签栏，窗口 640 宽、高度随页面变化。外观、通用、补全是左标签右控件的表单；权限、更新、关于和首次设置是 SnipLite 的条目卡片。
- [x] 更新用独立弹窗：检查一有结果（有新版、已是最新、失败）就弹出，下载进度、跳过、稍后、重试都在弹窗里；从托盘检查时只出弹窗，不打开设置窗口。
- [x] `Contents/Helpers/FastabSettings.app` 的组装、签名、安装、卸载。
- [x] 回退开关 `app.legacySettingsWindow`：`ftab settings app.legacySettingsWindow true` 后重新打开设置，即用 GPUI 窗口。
- [ ] 安装版验证（见第五节），设置打开时 `phys_footprint < 22 MB`。 CI 实测（1x 显示）单页 21–25 MB，切完所有页 27 MB；空白 SwiftUI 窗口 11 MB，带五个控件 17 MB。补全页目前超出目标约 3 MB，能关的只剩工具栏（约 1.8 MB）。
- [ ] 验证后的下一个 beta：删除 `settings_ui/` 与 GPUI 设置进程。隐藏的 AI 页（`AI_SETTINGS_VISIBLE = false`）此时必须决定移植还是放弃，因为它的配置与凭据写入路径会随之变成死代码。

### Phase 2a：补全控制器与 GPUI 解耦（无可见变化）

- `overlay.rs` 的 `OverlayController` 到处传 `&mut App`。先把它依赖的 UI 能力收成一个 trait（显示快照、隐藏、定位、主线程定时器与派发），GPUI 作为第一个实现。
- 快照是扁平值类型：行、选中项、光标矩形、主题、描述、AI 预览。
- **验收**：现有 overlay 测试全部通过；弹窗行为与内存没有变化。

### Phase 2b：AppKit 弹窗

- 新增 `fastab_core_ffi`（cbindgen 生成头文件，CI 校验同步）与 `FastabOverlay`。
- Swift 在启动时向 Rust 注册一张回调函数表，Rust 不直接引用 Swift 符号，`cargo test` 和 `clippy` 因此不需要 Swift 工具链。
- `ProcessInfo`、字体、图标、`NSPanel` 只在主线程访问；跨边界传递的内存由分配方释放，回调不得在 Rust 锁内发生。release 是 `panic = "abort"`，panic 不会穿过边界展开。
- bundled spec 图标目前由 `fastab_gpui` 用 `include_bytes!` 内嵌，需要在这里迁到新位置。
- 保留行为：隐藏即 `orderOut`、10 秒后释放窗口；描述浮窗、跑马灯、鼠标点击插入、多显示器坐标（`NSScreen.screens[0]`）。
- 开关 `app.legacyOverlay` 回退到 GPUI。
- **验收**：第五节的终端矩阵；p50 上屏 `< 1 ms`；空闲内存不高于 v1.0.1。

### Phase 2c：Swift 主入口与托盘

- Swift `main` 链接 Rust staticlib，替代 `tao`、`muda`、`gpui_host.rs`。可执行文件仍叫 `fastab`，bundle ID 不变，否则已授予的辅助功能权限和登录项会失效。
- 受影响：`clap` 参数入口、`build-spec-inputs.mjs`（一次 cargo 构建四个二进制）、dSYM 收集、LTO、`LSEnvironment` 中的 `MallocSpaceEfficient`（不得改回 re-exec，macOS 27 上会丢托盘图标）。
- 主循环必须在 `tokio::Runtime::block_on` 之外运行。`heap_trim` 的触发点要从 GPUI 的空闲缓存回调迁出。
- **验收**：托盘、深链、单实例、退出与重启、更新后重启；空闲 `phys_footprint < 12 MB`。

### Phase 3：移除 GPUI（`2.0.0`）

- 删除 `vendor/gpui*`、`fastab_gpui`、`fastab_overlay_spike` 与全部回退开关；重新生成 `THIRD_PARTY_NOTICES.txt`。
- `ci.yml` 里按数量固定的 `resource_ownership` 测试随之移除或改写。
- 按第一节口径复测全部指标，更新 README、官网与 CHANGELOG 后发布。
- **发布前置条件**：见下节「macOS 12」。

---

## 五、安装版验证

CI 没有辅助功能授权和真实终端，以下由人在安装版上完成。

| 范围 | 检查 |
| --- | --- |
| 设置窗口 | 托盘、Dock、`ftab`、`fastab://` 深链打开；已打开时再次打开会置前；关闭与 Cmd-W 后进程退出；Cmd-Q 退出整个 FasTab；`ftab quit` 后无残留 |
| 首次设置 | 撤销权限后出现授权页；Grant 打开系统设置和引导卡片（27.3 以下为拖拽，27.3 起为开关）；授权后自动进入「设置完成」并在 6 秒后关闭 |
| 设置项 | 每项修改后补全弹窗立即生效；外部改动 `settings.json` 后窗口同步；登录项状态与系统设置一致 |
| 更新 | 从设置页、托盘和后台检查都只弹出更新弹窗；下载、取消、跳过、稍后、安装重启；安装期间弹窗不能关闭 |
| 辅助使用 | 全键盘操作；VoiceOver 能读出每个控件；减弱动态效果时窗口不做缩放动画；12 个主题与深浅色 |
| 弹窗（Phase 2） | Terminal、iTerm2、Ghostty、Otty、Kitty、WezTerm、Alacritty、Zed、VS Code、Cursor：不抢焦点、位置正确、全屏与多 Space、外接显示器、点击插入 |
| 升级 | 从 v1.0.1 应用内升级后，已打开的 Ghostty / Otty 窗口仍有光标跟踪（IME 进程未重启） |

---

## 六、风险与应对

| 风险 | 应对 |
| --- | --- |
| **macOS 12 用户升级后无法启动** | SwiftUI 设置需要 macOS 13，而 v1.0.1 的应用内更新不检查 `LSMinimumSystemVersion`。检查已加入 `update.rs`，但只对带它的版本有效：**稳定版 v2.0.0 之前必须先发布一个带此检查的 v1.0.x**。beta 是预发布，不会推给稳定版用户。README 与官网的「macOS 12+」在 v2.0.0 发布时再改。 |
| **IME 被替换，已打开终端丢光标** | `MACOSX_DEPLOYMENT_TARGET`、workspace `[profile]`、编译器版本和锁定依赖都计入 IME 的 `FastabCodeDigest`。Rust 的部署目标保持 12.0，只把 app 的 `LSMinimumSystemVersion` 提到 13.0。改 profile 或升级工具链前先确认 digest 影响。 |
| **旧主进程启动新设置应用** | 安装中途两端可能版本不一致。协议带版本号，不匹配时窗口提示重新启动 FasTab。 |
| **设置应用卡死或主进程退出** | 连接即生命周期：EOF 后退出，主线程卡住时 2 秒后强制退出。 |
| **界面主题的原生化差异** | SwiftUI 卡片由系统绘制，具名主题只设置深浅色、强调色和窗口背景，不再逐像素复刻 GPUI 配色。这是有意的差异。 |
| **Swift 与 Rust 头文件漂移**（Phase 2） | CI 校验 cbindgen 输出与提交的头文件一致。 |
| **弹窗抢焦点、跨 Space 闪烁**（Phase 2） | 沿用 `crates/fastab_gpui/src/macos.rs` 已验证的 `NSPanel` 样式、`collectionBehavior`、`orderFrontRegardless` 与窗口层级。 |
| **本地禁止编译** | Rust 与 Swift 都由 `macos-26` CI 编译；本地只做源码、格式和 `git diff --check` 检查。 |
