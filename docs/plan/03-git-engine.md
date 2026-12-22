# 03 · Git 引擎设计

## 边界：libgit2 只读，命令行负责写与网络

| | libgit2（git2 0.21） | git 命令行 |
| --- | --- | --- |
| 用途 | 状态、引用、领先落后、提交历史、diff、贮藏列表、worktree 列表、仓库状态 | 暂存、取消暂存、丢弃、提交、推送、拉取、合并、变基、标签、worktree 变更、子模块…… |
| 特点 | 进程内、结构化、无解析成本 | 与终端行为完全一致 |

写操作全部走命令行的原因：

- **hooks**：libgit2 不触发 `pre-commit` / `commit-msg` 等钩子，会绕过团队的提交规范。
- **LFS 与过滤器**：libgit2 不执行 `filter.lfs` 等 clean / smudge 过滤器，直接写 index 可能提交错误内容。
- **签名与配置**：`commit.gpgsign`、`commit.template`、`core.autocrlf` 等在 libgit2 下需要逐一重新实现。
- **凭据**：命令行直接复用 credential helper（osxkeychain、Git Credential Manager 等）与 ssh-agent；libgit2 需要自己实现。
- **新特性**：worktree、sparse checkout、partial clone、rebase 的新选项，命令行总是最新。

这是对"libgit2 + CLI 混合"的一次收紧：最初设想是暂存 / 提交也用 libgit2，权衡后改为只读。代价是写操作多一次进程启动（毫秒级，用户感知不到），换来的是行为可预期。两种方式你都觉得可以，方案按此执行。

回退路径：读操作遇到 libgit2 不支持或明显更慢的场景（见 `06-risks.md` 的开放问题），按仓库回退到命令行只读调用（例如 `git status --porcelain=v2 -z`、`git log -z`）。gpui-kit 的 `examples/tig` 就是用 `git log` / `git show` + NUL 分隔解析，可作为回退实现与补丁管线的参考。

## 仓库发现与身份

- **添加单个仓库**：用户选目录 → `Repository::discover` 向上查找 → 命中则加入；路径规范化（解析 `~`、符号链接、大小写）。
- **扫描目录**：用 `ignore` 遍历（遵守 .gitignore，深度默认 3），把含 `.git`（目录或文件）的目录视为仓库，命中后不再下钻（子模块不自动加入）。
- **去重**：按规范化路径去重；同一仓库的多个 worktree 归为一组（用 `common_dir` 判断），看板默认只显示主工作树，其余在行内以 "N worktrees" 标记。
- **失效路径**：启动时路径不存在 → 标记"路径失效"，提供"重新定位 / 移除"。

## 数据模型（草案）

```rust
pub struct RepoSnapshot {
    pub head: HeadState,          // Unborn | Detached(oid) | Branch { name, upstream }
    pub state: RepoState,         // Clean | Merge | Rebase | CherryPick | Revert | Bisect | ApplyMailbox
    pub counts: ChangeCounts,     // staged / unstaged / untracked / conflicted
    pub ahead: Option<usize>,     // 相对上游
    pub behind: Option<usize>,
    pub last_commit: Option<CommitSummary>,   // oid / 摘要 / 作者 / 时间
    pub worktrees: u8,
    pub remotes: Vec<String>,
    pub last_fetched: Option<SystemTime>,
    pub flags: RepoFlags,         // bare / shallow / linked-worktree / has-submodules / lfs
    pub scanned_at: SystemTime,
    pub scan_ms: u32,
}

pub struct RepoStatus {            // 详情视图用
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub untracked: Vec<FileChange>,
    pub conflicted: Vec<PathBuf>,
}

pub struct FileChange {
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
    pub status: ChangeKind,
    pub binary: bool,
}
```

## 两级扫描

| 级别 | 触发 | 内容 | 成本 |
| --- | --- | --- | --- |
| light | 看板刷新、监听事件、定时 | `RepoSnapshot`：HEAD、上游、领先落后、变更计数（不做重命名检测）、最后提交、仓库状态 | 低 |
| full | 打开仓库详情、操作前后 | `RepoStatus`：完整文件列表（含重命名检测）、冲突文件 | 中 |

diff 只对当前选中的文件按需生成，不预计算。

## libgit2 读清单

| 数据 | 做法 |
| --- | --- |
| HEAD / 分支 / 上游 | `head()`、`head_detached()`、分支的 `upstream()` |
| 领先 / 落后 | `graph_ahead_behind(local, upstream)` |
| 变更计数 | `statuses()`，开启 untracked + 递归 untracked 目录，关闭重命名检测 |
| 仓库状态 | `state()` → 是否处于 merge / rebase / cherry-pick / bisect / revert |
| 最后提交 | `head().peel_to_commit()` |
| 提交历史（阶段 4） | `revwalk`（拓扑 + 时间排序），分页拉取 |
| diff | `diff_tree_to_workdir_with_index` / `diff_tree_to_tree` + `Patch::from_diff` 生成补丁文本 |
| 贮藏 / worktree / 远端 | `stash_foreach`、`worktrees()`、`remotes()`；上次 fetch 时间取 `FETCH_HEAD` 的 mtime |
| 子模块 | 只在详情视图调用 `submodules()` + 状态 |

具体 API 以 git2 0.21 文档为准；`Repository` 不可跨线程，每个任务自行打开。

## 命令行写操作（阶段 2–3）

| 操作 | 命令 |
| --- | --- |
| 暂存 | `git add -- <paths>`（文件多时用 `--pathspec-from-file=-`，NUL 分隔） |
| 暂存全部 | `git add -A` |
| 取消暂存 | `git restore --staged -- <paths>` |
| 丢弃更改 | `git restore --worktree -- <paths>`；未跟踪文件 `git clean -f -- <paths>`（必须确认） |
| 提交 | `git commit -F -`（信息走 stdin，不弹编辑器；hooks 正常触发）；`--amend --no-edit` |
| 推送 | `git push` / `git push --set-upstream origin <branch>` |
| 拉取 | `git fetch --all --prune --progress`；`git pull --ff-only` |
| 版本 | `git --version`（启动时探测） |

所有命令：用参数数组构造，不拼 shell 字符串；路径一律放在 `--` 之后。

## 命令运行器

- **git 探测顺序**：`ELK_GIT` / 设置里的 `executable` → `PATH` → 各平台常见位置（macOS `/usr/bin/git`、`/opt/homebrew/bin/git`；Windows `C:\Program Files\Git\cmd\git.exe`；Linux `/usr/bin/git`）。设置页显示探测到的路径与版本，版本过低给出提示。
- **环境变量**：`LC_ALL=C`；`GIT_TERMINAL_PROMPT=0`（绝不阻塞在终端提示上，失败就报错）；只读命令加 `GIT_OPTIONAL_LOCKS=0`；需要编辑器时 `GIT_EDITOR=true` 或直接用 `-F` / `-m` / `--no-edit`。
- **输出**：stdout / stderr 分开流式读取；fetch / push 的进度来自 stderr，用于任务面板进度条。
- **取消**：结束子进程；Unix 上把子进程放进独立进程组后整组结束，Windows 用 `taskkill /T /F`；Windows 启动时加 `CREATE_NO_WINDOW` 避免闪黑框。
- **版本特性**：按 `git --version` 做能力判断（例如 `--pathspec-from-file` 需要 2.25+），不满足时换等价写法。

## 刷新策略

触发源：

1. 启动（先用缓存快照立即显示，再后台全量刷新）。
2. 文件监听事件（`.git` 目录 + 工作树）。
3. 窗口重新获得焦点。
4. 定时（默认 5 分钟，只刷可见仓库）。
5. 任何写操作完成后（强制刷新该仓库）。
6. 手动（按钮 / 快捷键）。

规则：

- 同一仓库 1 秒内的重复请求合并；正在扫描时的新请求在结束后补一次。
- 扫描池限流；看板只需要 light 级别。
- 网络操作（fetch / pull / push）永远只在用户明确触发时执行，不做后台自动 fetch。

## 文件监听

- 始终监听每个仓库的 `.git` 目录（HEAD、index、refs、packed-refs、状态文件），成本低，能覆盖提交、切分支、暂存、fetch 更新引用。
- 工作树监听：macOS / Windows 用递归监听；Linux 注意 `fs.inotify.max_user_watches` 上限，超过阈值时只监听 `.git`，工作树改为聚焦 / 定时刷新。
- 事件节流 300ms 后触发一次 light 扫描；忽略 `.git/objects` 等内部噪音。
- 可在设置里关闭。

## 任务队列与批量语义

- `Task { id, kind, repos[], state, progress, log, started_at, finished_at, error }`；批任务为每个仓库生成子任务。
- 并发上限默认 3（设置可调）；同一仓库的写操作串行，避免互相踩踏。
- **失败隔离**：批量操作中单个仓库失败不影响其他仓库；结束时汇总"成功 N / 失败 M / 跳过 K"，可一键重试失败项。
- **前置检查**：pull 前检查工作区是否干净、是否处于 merge / rebase 等中间状态；不满足则跳过并给出原因，不强行执行。
- **安全默认值**：批量 pull 只做 `--ff-only`；丢弃、清理、强推等破坏性操作必须弹确认框并列出受影响的仓库与文件。

## 凭据

- 不保存任何令牌或密码；命令行继承用户的 credential helper 与 ssh-agent。
- 认证失败时给出明确提示（例如"请先在终端执行一次 `git push` 完成认证，或用 `ssh-add` 加载密钥"）。
- 后续如需应用内输入密码，再做 `GIT_ASKPASS` 弹窗方案（首批功能不做）。

## 边界场景清单（测试必须覆盖）

空仓库（未出生分支）、分离 HEAD、合并中 / 变基中 / cherry-pick 中 / bisect 中、冲突文件、linked worktree、bare 仓库、shallow 克隆、sparse checkout、partial clone、子模块、Git LFS、非 ASCII 与含空格路径、符号链接、大小写不敏感文件系统（macOS / Windows）、Windows 长路径与 UNC、`.git/index.lock` 存在（短暂重试）、远端分支已删除（prune 后）、无上游分支。

## 阶段 4：提交图谱

- `revwalk` 拓扑 + 时间排序，按页拉取（每页 500），虚拟列表渲染。
- 车道（lane）布局算法独立成纯函数模块并做快照测试；结果按 HEAD oid 缓存在内存，可选落盘。
- 补丁文本 → `DiffFile` 的解析与 `Entity<DiffState>` 的持有方式参考 `examples/tig`。
