# 02 · 技术选型与架构

## 技术选型

| 层 | 选择 | 理由 |
| --- | --- | --- |
| 语言 | Rust 2024 edition | 本机 1.100.1；工具链固定到 1.100.x（`mise.toml` 写具体版本，另加 `rust-toolchain.toml` 兜底），三平台一致 |
| UI | gpui-kit 1.0.0（精确锁定 `=1.0.0`） | 一条依赖带齐 gpui 0.3.0、gpui-base、gpui-component、图标资源；已有商业桌面应用验证；组件覆盖表格、虚拟列表、diff、命令面板、停靠布局 |
| Git 读 | git2 0.21（libgit2，`vendored-libgit2`） | 结构化、快、无进程开销；不开启 https / ssh（网络走命令行） |
| Git 写 / 网络 | 系统 `git` 命令行 | hooks、LFS 过滤器、签名、credential helper、ssh-agent、新版本特性全部与终端一致 |
| 文件监听 | notify 9 | 三平台统一封装（macOS FSEvents / Windows ReadDirectoryChangesW / Linux inotify） |
| 文件对话框 | ~~rfd 0.18~~ → gpui 平台层 `prompt_for_paths` | 跨平台原生目录 / 文件选择（ADR 0015：移除 rfd） |
| 配置 | serde + toml；状态缓存 serde_json | 文本配置便于手工编辑与备份 |
| 错误 / 日志 | thiserror（core）、anyhow（边界）、tracing + tracing-subscriber | 与其他 Rust 项目一致 |
| 异步 | 不引入 tokio | gpui 自带执行器；core 保持同步阻塞 API，测试简单 |

暂不考虑：`gpui-fast` 后端（默认用上游 gpui）、WASM（需要本地文件系统）、`gpui-shell` JS 扩展。

## 仓库结构

```
Elk/
├─ Cargo.toml / Cargo.lock       # workspace 根
├─ rust-toolchain.toml           # 工具链兜底
├─ mise.toml                     # 已有（rust = "latest" → 固定到 1.100.x）
├─ README.md / LICENSE / .gitignore
├─ .github/workflows/ci.yml      # 三平台 fmt / clippy / test
├─ assets/
│  ├─ icons/                     # 应用图标：svg / png / icns / ico
│  └─ fixtures/                  # 测试用仓库夹具（脚本生成）
├─ docs/
│  ├─ plan/                      # 本计划
│  └─ adr/                       # 决策记录
├─ scripts/                      # 截图压缩等维护脚本
└─ crates/
   ├─ elk_core/                  # 领域 + git 引擎 + 配置 + 任务；不依赖 gpui
   ├─ elk_ui/                    # gpui-kit 视图、组件、主题、i18n、快捷键
   └─ elk/                       # 二进制：组装 core + ui
```

`elk_core` 内部模块：

```
model/     纯数据结构：RepoSnapshot、RepoStatus、FileChange、Task、Workspace
config/    config.toml / workspaces.toml 读写、路径展开
discover/  目录扫描、仓库识别与去重
read/      libgit2 只读封装：snapshot、status、diff、refs、log
cli/       git 可执行探测、命令构造、流式输出、取消、版本特性判断
ops/       写操作语义：stage / unstage / discard / commit / push / fetch / pull
scan/      扫描调度：限流、single-flight、light / full 两级
watch/     notify 封装与节流
task/      任务队列与批处理语义
```

`elk_ui` 内部模块：`app`（入口、窗口）、`state`（AppModel / RepoStore / 选择 / 设置）、`dashboard`、`repo`（先只有 `changes`，后续加 `history`、`branches`）、`tasks`、`dialogs`、`components`、`i18n`、`theme`、`keymap`。

### 依赖规则

- `elk_core` 不依赖 gpui / gpui-kit，也不依赖任何 UI 库；所有函数是同步阻塞的，耗时与否由调用方决定。
- `elk_ui` 依赖 `elk_core` 与 `gpui-kit`；只通过 `gpui_kit::*` 访问 GPUI（gpui-kit 重导出了 gpui），不要在 `Cargo.toml` 里单独加 `gpui`。
- `elk` 只做组装：解析启动参数、初始化日志、构造 `AppModel`、打开窗口。
- 这条边界让 git 逻辑可以用普通 `cargo test` 快速验证，也让未来升级 gpui-kit 的影响面限制在 `elk_ui`。

## gpui-kit 使用约定

- 入口固定为：`gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(...)` → `gpui_kit::init(cx)` → `gpui_kit::open_window(options, cx, ...)`（内部会挂载 Base `Root`）。
- 特性：阶段 0 先用默认特性跑通；稳定后裁剪为 `default-features = false, features = ["gpui-pre", "component", "assets", "x11"]`（去掉仅 WASM 需要的 `web-threads`）。
- 语法高亮：按 diff 组件的实际需要，在 `tree-sitter-*` 与 `syntect` 之间选一组（阶段 0 验证）。
- 版本：精确锁定并提交 `Cargo.lock`；gpui-kit 仍在快速迭代，升级单独成 PR，先跑 UI 测试再合。
- 开发辅助：安装官方技能 `npx skills add longbridge/gpui-kit`（`gpui-kit`：组件目录与用法；`gpui-kit-design-guides`：设计规范），让后续开发会话直接拿到组件目录。
- 参考实现：`examples/tig`（历史浏览 + Diff）、`examples/dock`、`examples/sidebar`、`examples/table_in_scrollable`、`examples/app_assets`（自定义图标资源）。

## 状态模型（gpui）

| 实体 | 职责 |
| --- | --- |
| `AppModel`（Global） | 工作区列表、仓库注册表、设置、当前选择、语言 / 主题 |
| `RepoStore` | 每个仓库最近一次 `RepoSnapshot`（内存 + 磁盘缓存），刷新状态（加载中 / 错误） |
| `DashboardView` | 看板表格、筛选 / 排序 / 分组、行选择 |
| `RepoView` | 单仓库标签页；内含 `ChangesView`（文件列表、diff、提交框） |
| `TaskCenter` | 任务队列与每个任务的进度 / 日志 |
| `Dialogs` | 添加 / 扫描仓库、确认框、设置页 |

约定：

- core 的快照结构是纯数据（`Clone + PartialEq`），视图只在快照变化时重绘。
- 实体之间用 `cx.observe` / `cx.subscribe` 传播变化；避免把每个单元格都做成实体。
- 耗时工作放后台执行器，结果通过 `AsyncApp` 或 channel 回到 UI 线程更新实体；UI 线程不做任何 git 调用。
- gpui 的后台执行器、阻塞 spawner 等 API 的确切名称在阶段 0 对照 gpui 0.3 文档核实。

## 线程与并发

```
[文件监听] ─┐
[窗口聚焦 / 定时] ─┼─> RefreshRequest ─> ScanPool（限流 + single-flight）─> elk_core::read（libgit2）
[操作完成] ─┘                                                            │
                                                                        v
UI 线程（gpui 实体）<── 快照事件 <── RepoStore（内存 + 缓存）
        │
        └─ 用户操作 ─> TaskCenter ─> CliRunner（git 子进程，独立线程）─> 进度 / 日志事件 ─> 任务面板
```

- **UI 线程**：只做渲染与交互。
- **扫描池**：`elk_core::scan` 内部的固定大小线程池（默认 `clamp(CPU/2, 2, 8)`），避免 20 个仓库同时 status 打满 CPU；同一仓库的并发请求合并成一次（single-flight）；可见 / 选中的仓库优先。
- **命令执行**：每个 git 子进程一个线程，读 stdout / stderr 并把行事件送回 UI；取消 = 置取消标记 + 结束子进程（Unix 杀进程组，Windows 用 `taskkill /T`），防止 ssh 子进程残留。
- **监听线程**：notify 事件 → 节流（300ms）→ 生成刷新请求。
- libgit2 的 `Repository` 不是 `Send`：每次扫描在 worker 线程里自行打开仓库，用完即弃，不跨线程共享。

## 配置与数据目录

所有用户数据放一个目录，默认 `~/.config/elk`（三平台统一），可用环境变量 `ELK_HOME` 覆盖：

```
~/.config/elk/
├─ config.toml        # 设置
├─ workspaces.toml    # 工作区与仓库列表（可手工编辑、可备份）
├─ state.json         # 窗口尺寸、打开的标签、上次选择
├─ cache/repos.json   # 上次快照缓存，用于启动即显
└─ logs/elk.log       # 滚动日志（ELK_LOG=debug 调整级别）
```

`config.toml` 草案：

```toml
[ui]
language = "auto"          # auto | zh-CN | en
theme = "system"           # system | light | dark

[git]
executable = ""            # 留空 = 自动探测
scan_concurrency = 6
task_concurrency = 3

[refresh]
interval_seconds = 300
watch = true

[external]
editor = ""                # "在编辑器中打开" 的命令
terminal = ""              # "在终端中打开" 的命令
```

`workspaces.toml` 草案：

```toml
[[workspace]]
name = "个人"
repos = ["~/WorkSpace/personal/Elk", "~/WorkSpace/personal/Heron"]

[[workspace]]
name = "公司"
repos = ["~/WorkSpace/9k/code/zl_vpp"]
```

## 错误处理与日志

- `elk_core` 用 `thiserror` 定义类型化错误（`RepoError`、`GitCliError`、`ConfigError`…），错误种类要能映射到界面文案 key。
- UI 层把错误转成"用户能看懂的一句话 + 可展开的原始输出"，不直接显示 Rust 错误串。
- 不在 UI 线程 panic；异步任务用 `detach_and_log_err`。
- `tracing` 记录：扫描耗时、操作命令（脱敏）、任务结果；日志文件滚动，单文件上限 5MB × 3。

## 测试策略

| 层 | 方式 |
| --- | --- |
| core·read | 用脚本生成的临时仓库（普通 / 分离 HEAD / 未出生分支 / 合并中 / 变基中 / 带 worktree / 带子模块 / 空仓库）断言 `RepoSnapshot` |
| core·cli | 断言命令参数、环境变量、输出解析、取消；版本特性判断 |
| core·task | 批处理语义：并发上限、失败隔离、取消 |
| graph（阶段 4） | 提交图谱布局算法的快照测试 |
| ui | gpui-kit `test-support` 的无头窗口测试：渲染、输入、断言状态与焦点 |
| 人工 | 每个大功能后：真实运行截图核对明暗主题、窄窗口、长列表、悬停提示、滚动；再给一份分组的手动测试清单。Windows / Linux 真机验证由用户完成 |

仓库固定检查：

```bash
cargo fmt --all --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --workspace
```

## CI

GitHub Actions，三平台矩阵（macos-latest / windows-latest / ubuntu-latest）：`fmt` → `clippy` → `test`。只跑这三步，不加额外脚本。

- libgit2 用 vendored 构建，未开启 https / ssh，Linux 上不需要 OpenSSL。
- Linux runner 需要 gpui 的一组系统依赖（X11 / xcb、xkbcommon、fontconfig、Vulkan、cmake 等），阶段 0 按 gpui / Zed 的 CI 配置补齐。
- 发布流程等确定要发布时再加。
