# FasTab v2.x 架构迁移计划：Rust Core + 原生 AppKit / SwiftUI

> **核心目标**：以「极致性能、极致轻量、100% 原生 macOS 质感」为标准，将 UI 层从 vendored GPUI/Metal 全面迁移至 **SwiftUI（设置页）+ 纯 AppKit `NSPanel`（补全弹窗）**，Rust 专注做高性能核心（补全引擎、PTY、CLI、IPC、IME、权限、更新与文件监听）。

---

## 一、性能与体积目标（v1.0.1 实测 vs v2.0 目标）

| 指标 | v1.0.1（GPUI 0.3.0 实测） | v2.0 目标（Rust Core + AppKit/SwiftUI） | 核心收益来源 |
| --- | --- | --- | --- |
| **常驻主进程 `phys_footprint`** | `18 MB` | **`8–12 MB`** | 彻底移除 GPUI/Metal/resvg/taffy/font-kit |
| **设置窗口打开 `phys_footprint`** | `33 MB`（峰值 `38 MB`） | **`15–22 MB`** | 无 `14.4 MB` Metal 双缓冲表面，原生 SwiftUI `Form` |
| **补全弹窗按键到上屏延迟** | `~2–4 ms` | **`< 1 ms`** | 纯 AppKit `NSPanel` + CoreText/CALayer 零拷贝直绘 |
| **安装包 DMG 体积（arm64）** | `14.26 MB` | **`6–8 MB`** | 裁剪 200+ 图形/渲染 crate 与 Metal shader |
| **Rust CI 全量编译耗时** | 基准 `1.0×` | **`~0.45×`（提速 2×+）** | 不再编译 `gpui` / `resvg` / `taffy` / `objc2-metal` |
| **`fterm` 单 tab 内存** | `~3.0 MB` | **保持 `~3.0 MB`** | `fterm` / `ftab` / `FastabInputMethod` 零回退 |

---

## 二、v2.x 目标目录布局

保持现有仓库根结构清晰、职责单一：**Rust 核心全在 `crates/`，macOS 原生 UI 全在 `macos/`，协议全在 `proto/`，构建打包全在 `scripts/`**。

```text
easy-complete/
├── Cargo.toml                     # Rust workspace（移除 vendor/gpui* patch，新增 fastab_core_ffi）
├── crates/
│   ├── fastab_core_ffi/           # [新增] 唯一 Rust ↔ Swift 边界（C ABI / cbindgen 生成 FastabCore.h，输出 libfastab_core.a）
│   │   ├── Cargo.toml             # crate-type = ["staticlib", "rlib"]
│   │   ├── cbindgen.toml          # 生成 macos/Sources/CFastabCore/include/FastabCore.h
│   │   └── src/
│   │       ├── lib.rs             # 生命周期 init/start/shutdown、回调注册
│   │       ├── overlay.rs         # 补全列表/选中项/坐标/AI 预览/主题的扁平 C struct 推送
│   │       ├── settings.rs        # 设置读写、权限检查/修复、登录项、更新状态、诊断导出
│   │       └── tray.rs            # 状态栏事件与菜单命令转发
│   ├── fastab_desktop/            # [精简] 去掉 GPUI UI 代码，保留核心宿主状态机（overlay 控制器、IPC、AX/IME 监听、更新、权限）
│   ├── fastab_engine/             # [不变] 零拷贝补全引擎、specs-ir、typed hooks、排序
│   ├── fastab_term/               # [不变] fterm PTY（仅链 libSystem，~3 MB/tab）
│   ├── fastab_cli/                # [不变] ftab CLI
│   ├── fastab_input_method/       # [不变] FastabInputMethod.app（IMKit 独立 helper）
│   ├── fastab_hitoolbox/          # [不变] CoreFoundation HIToolbox 读写
│   ├── fastab_ipc/                # [不变] 本地 Unix socket + Protobuf
│   ├── fastab_remote_ipc/         # [不变] SSH/远程 WebSocket IPC
│   ├── fastab_integrations/       # [不变] Shell / IME / LoginItem 集成
│   ├── fastab_settings/           # [不变] SQLite + settings.json 持久化
│   ├── fastab_proto/              # [不变] Protobuf 生成类型
│   ├── fastab_util/               # [不变] 通用 leaves（严禁链 AppKit）
│   ├── fastab_log/                # [不变] 滚动日志
│   ├── alacritty_terminal/        # [不变] 裁剪后的终端状态机
│   └── ...                        # （Phase 3 移除 fastab_gpui、fastab_overlay_spike）
│
├── macos/                         # [新增] 独立 SwiftPM 包（零 Xcode 工程文件腐化，CI 直接 `swift build -c release`）
│   ├── Package.swift              # macOS 13+ / Swift 6，定义 CFastabCore、FastabCore、FastabOverlay、FastabSettings、FastabApp
│   ├── Sources/
│   │   ├── CFastabCore/           # systemLibrary / binaryTarget 包装 libfastab_core.a + 自动生成的 FastabCore.h
│   │   │   └── include/
│   │   │       ├── module.modulemap
│   │   │       └── FastabCore.h   # 由 crates/fastab_core_ffi/build.rs（cbindgen）生成并校验同步
│   │   ├── FastabCore/            # Swift 安全封装层（将 C ABI / Socket 协议转为 Sendable 值类型与 Observable 状态）
│   │   │   ├── CoreBridge.swift
│   │   │   ├── Models.swift       # SuggestionItem, OverlayState, SettingsSnapshot, PermissionSnapshot
│   │   │   └── SettingsClient.swift # Phase 1 复用现有 Unix socket 协议，Phase 2/3 可选直连
│   │   ├── FastabOverlay/         # [纯 AppKit] 极致性能补全弹窗
│   │   │   ├── OverlayPanel.swift         # NonActivatingPanel（永不抢焦点、跨 Space、全屏终端置顶）
│   │   │   ├── SuggestionListView.swift   # 自绘/复用行视图（CoreText 一次排版 + 虚拟化可见行，零 SwiftUI diff 开销）
│   │   │   ├── DescriptionPopoutView.swift# 侧边描述浮窗 + AI 预览条
│   │   │   ├── IconCache.swift            # 原生 NSWorkspace.icon(forFile:) + SF Symbols 缓存
│   │   │   └── ThemePalette.swift         # 原生 NSVisualEffectView / 跟随系统暗黑 + 自定义主题 JSON
│   │   ├── FastabSettings/        # [纯 SwiftUI] 100% 原生 macOS 系统设置体验
│   │   │   ├── SettingsWindowController.swift # 独立进程入口 / 窗口管理（关闭释放）
│   │   │   ├── SettingsRootView.swift         # NavigationSplitView 左侧边栏 + 右侧详情
│   │   │   ├── OnboardingView.swift           # 首次授权一屏页 + macOS 27.3+ 辅助功能引导浮窗 + All Set 页
│   │   │   ├── Pages/
│   │   │   │   ├── AppearancePage.swift
│   │   │   │   ├── BehaviorPage.swift
│   │   │   │   ├── KeybindingsPage.swift
│   │   │   │   ├── PermissionsPage.swift
│   │   │   │   ├── AIPage.swift
│   │   │   │   ├── UpdatesPage.swift
│   │   │   │   └── AboutPage.swift
│   │   │   └── Components/                    # 原生 Form/Section/LabeledContent 复用组件
│   │   └── FastabApp/             # [可执行入口] 最终替代 Rust 主进程入口（Phase 2/3）
│   │       ├── main.swift         # NSApplication + AppDelegate + NSStatusItem 托盘 + 调用 fastab_core_start()
│   │       └── StatusBarController.swift
│   └── Tests/
│       ├── FastabOverlayTests/    # 布局算高、贴边定位、主题解析、跑马灯边界单测
│       └── FastabSettingsTests/   # 协议编解码、状态流转单测
│
├── vendor/                        # Phase 3 彻底删除 vendor/gpui、vendor/gpui_platform_apple、vendor/gpui_platform_macos
├── proto/                         # [不变]
├── bundle/                        # [不变] specs + specs-ir
├── themes/                        # [不变]
└── scripts/
    ├── build-app.sh               # [更新] 编译 Rust staticlib/bin → 编译 SwiftPM release → 组装 Fastab.app
    └── ...
```

---

## 三、架构通信拓扑

```mermaid
flowchart LR
    subgraph Shell["终端进程"]
        FTERM["fterm (Rust PTY, ~3MB)"]
        IME["FastabInputMethod.app (IMKit)"]
    end

    subgraph App["Fastab.app (单二进制: Swift 壳 + libfastab_core.a)"]
        CORE["Rust Core (fastab_desktop + fastab_engine)"]
        FFI["C ABI (fastab_core_ffi / FastabCore.h)"]
        OVERLAY["FastabOverlay (纯 AppKit NSPanel)"]
        TRAY["NSStatusItem (原生托盘)"]
        CORE <-->|"零拷贝回调 / 指令"| FFI
        FFI <--> OVERLAY
        FFI <--> TRAY
    end

    subgraph Settings["FastabSettings (独立短命 SwiftUI 进程)"]
        SUI["SwiftUI Form(.grouped) + Onboarding"]
    end

    FTERM <-->|"Unix Socket + Protobuf"| CORE
    IME -->|"Unix Socket (光标坐标)"| CORE
    CORE <-->|"Unix Socket (settings-pid.sock)"| SUI
```

> **为什么保留「设置独立短命进程」**：设置页依然独立成轻量 SwiftUI 进程（`FastabSettings`），打开时仅占 ~15–20 MB，关闭即彻底退出归零，**绝不污染常驻 `Fastab.app`（`8–12 MB`）**。

---

## 四、4 阶段渐进式迁移路线（每阶段均可独立出 beta 验证）

所有迁移工作在独立分支 **`v2/native-macos-ui`** 上进行，版本号切至 **`2.0.0-beta.x`**，不影响 `v1.0.x` 稳定线。

### Phase 0：目录骨架与混合构建打通（`v2.0.0-beta.1`）
- 创建 `macos/Package.swift` 骨架与 `crates/fastab_core_ffi`（含 `cbindgen` 自动生成 `FastabCore.h`）。
- 在 `scripts/build-app.sh` 与 `.github/workflows/ci.yml` 中接入 `swift build -c release` 与 `swift test`。
- **验收标准**：CI 同时跑通 Cargo + SwiftPM 编译与测试，现有功能 0 变更。

### Phase 1：设置界面迁移至纯 SwiftUI（`v2.0.0-beta.2`）
- 将 `macos/Sources/FastabSettings` 编成独立轻量子进程 `Contents/Helpers/FastabSettings`（或 `Contents/MacOS/fastab-settings`）。
- 直接复用现有 [settings_process.rs](../crates/fastab_desktop/src/settings_process.rs) 的 Unix socket JSON 协议，宿主端几乎零改动即可无缝切换！
- 完整实现 7 个设置页 + 首次授权一屏页 + macOS 27.3+ 辅助功能引导卡片 + 「设置完成」页 + 中英双语 + 应用内更新。
- 删除 `crates/fastab_desktop/src/settings_ui/`（~5500 行 GPUI 手绘代码）。
- **验收标准**：设置页打开 `phys_footprint < 22 MB`，功能与 v1.0.1 100% 对齐，关闭自动退出归零。

### Phase 2：补全弹窗迁移至纯 AppKit `NSPanel`（`v2.0.0-beta.3`）
- 实现 `macos/Sources/FastabOverlay`（`NSPanel` + 虚拟化行绘制 + CoreText + 跑马灯 + 描述浮窗 + AI 预览 + 图标缓存 + 主题/模糊）。
- `crates/fastab_core_ffi` 提供零拷贝/扁平快照推送接口，按键事件与点击插入走同步 C 回调，彻底消除中间层开销。
- 实现 `macos/Sources/FastabApp` 原生入口与 `NSStatusItem`（替代 `tao` + `muda` + `gpui_host.rs`）。
- **验收标准**：
  - 按键到补全上屏 `< 1 ms`；
  - 严禁抢焦点（Ghostty / Otty / iTerm2 / Terminal / Kitty / WezTerm / Zed / VS Code 全验证）；
  - 常驻主进程 `phys_footprint < 12 MB`。

### Phase 3：彻底清除 GPUI 依赖 & 性能封版（`v2.0.0`）
- 删除 `vendor/gpui`、`vendor/gpui_platform_apple`、`vendor/gpui_platform_macos`、`crates/fastab_gpui`、`crates/fastab_overlay_spike`。
- 清理 `Cargo.toml` / `Cargo.lock` 中 200+ 个图形/渲染传递依赖，重新生成 `THIRD_PARTY_NOTICES.txt`。
- 更新 `AGENTS.md`、`README.md`、`README.zh-CN.md`、`CHANGELOG.md`、`CHANGELOG.zh-CN.md`。
- 跑完整 `Release smoke & perf` + `Binary size` + `footprint` 实测对比，发布 **`v2.0.0`**！

---

## 五、关键风险与应对

| 风险 | 应对方案 |
| --- | --- |
| **本地禁止编译（`AGENTS.md`）** | Rust 与 Swift 全部走 GitHub Actions `macos-26` CI 验证；本地只做源码编写、格式检查、`git diff --check` 与 `Cargo.lock` 解析。 |
| **Swift / Rust 头文件漂移** | CI 增加 `cbindgen --check` 步骤，任何 `FastabCore.h` 不一致直接阻断合并。 |
| **IME 热更新身份不受影响** | `crates/fastab_input_method` 与 `fastab_hitoolbox` 完全独立，不碰其代码与 digest，升级 `v2.0` 不会断开已打开终端的 IMK 连接。 |
| **补全弹窗抢焦点 / 跨 Space 闪烁** | 严格复用已在 `crates/fastab_gpui/src/macos.rs` 验证过的 `NSWindowStyleMaskNonactivatingPanel` + `collectionBehavior` + `orderFrontRegardless` + `CGWindowLevel` 配置。 |
