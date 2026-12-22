# 0001 · Git 引擎：libgit2 只读，命令行负责写与网络

- 状态：已定（2026-12-17）
- 出现于：docs/plan/02、docs/plan/03、docs/plan/06（ADR 表）

## 背景

Elk 需要两类 git 能力：高频只读（状态、引用、领先落后、diff、历史）与
写操作 / 网络操作（暂存、提交、推送、拉取）。可选方案：

1. 全部走 `git` 命令行；
2. 全部走 libgit2；
3. 混合：libgit2 只读 + 命令行写与网络。

## 决策

采用方案 3，并把边界收紧为 **libgit2 严格只读**（最初设想是暂存 / 提交也用
libgit2，权衡后放弃）：

- **libgit2（git2 0.21，`vendored-libgit2`，不开 https / ssh）**：`elk_core::read`
  的 snapshot、status、diff、refs、log 等只读路径。进程内、结构化、无解析成本。
- **系统 `git` 命令行**：`elk_core::ops` 的全部写操作与 fetch / pull / push。

写操作走命令行的原因（详见 docs/plan/03）：

- hooks 触发（`pre-commit` / `commit-msg` 等），不绕过团队规范；
- LFS 与 clean / smudge 过滤器行为一致；
- `commit.gpgsign`、`commit.template`、`core.autocrlf` 等配置语义一致；
- 复用 credential helper 与 ssh-agent，Elk 不保存任何凭据；
- worktree、sparse checkout、partial clone 等新特性无需重新实现。

代价：写操作多一次进程启动（毫秒级），换来行为可预期。

## 后果

- `elk_core` 不依赖任何 UI 库，git 逻辑可用普通 `cargo test` 快速验证。
- 读路径遇到 libgit2 不支持或明显更慢的场景（fsmonitor 大仓库等，见
  docs/plan/06 开放问题 2），可按仓库回退命令行只读调用（`git status
  --porcelain=v2 -z` 等），接口不变。
- 测试夹具必须覆盖边界场景清单（空仓库、分离 HEAD、合并 / 变基中、
  linked worktree、bare、shallow、非 ASCII 路径等），见
  `crates/elk_core/tests/read_test.rs`。