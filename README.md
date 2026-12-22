# Elk

**Elk — 多仓库 Git 工作台。** 已移除 gpui / gpui-kit，改用 [CPUI](https://cpui.io)（`cpui = "0.4.0"`）；
当前保留领域层、Git 引擎与基于 docs/plan/04 的 UI 框架：
窗口只有左右两块——左侧是可展开收起的侧边栏（工作区 → 仓库 → 目录，`⌘B` 切换），
右侧是主体内容（可关闭的标签页、看板、仓库视图、任务面板），底部一行状态栏（含设置入口）。
没有标题栏：macOS 的红绿灯直接叠在侧边栏顶部，标签行与侧边栏顶部的空白处可拖动窗口。
看板（汇总卡片 + 仓库表格）、仓库视图（文件列表 / 分栏 diff / 提交框 / 提交图谱与详情 / 可停靠的分支面板）。
界面已接上 Git 引擎：`crates/elk/src/data.rs` 汇总工作区与仓库快照，后台扫描池
（elk_core::scan）提供状态与文件列表，全部写操作走任务队列（elk_core::task），
在「任务」面板里可以看到进度、取消与重试。仓库列表存于 `workspaces.toml`，
「添加仓库 / 扫描目录」用系统目录框选，侧栏可拖拽调整分类与顺序并即时持久化。
`crates/elk/src/ui/mock.rs` 只剩截图工具与交互测试用的示例数据集。
设置集中在独立的设置窗口（`⌘,` 或状态栏的设置按钮）。左侧可搜索设置项，右侧按分组列出名称、说明和控件。在「外观」中可选择跟随系统、浅色、深色、海洋蓝、雾紫、纸色、墨色或暮色，
挑选强调色（跟随主题、七种品牌色或自定义的十六进制颜色），并调整字体大小、圆角（0–10 px）、界面密度、减少动画、侧栏底色不透明度、背景模糊材质、底部状态栏不透明度、块间距与面板间距；左侧侧边栏、主内容与底部状态栏都是四角圆角的浮动面板，彼此之间和窗口边缘留同样宽的缝（面板间距，默认 4 px），侧边栏可透出桌面毛玻璃。
主题与语言切换会立即生效，选择保存到 `config.toml`。

## 快捷键

下表是默认绑定，`⌘` 在 Windows / Linux 上对应 `Ctrl`。在「设置 → 快捷键」中点击当前绑定即可录入新组合键或恢复默认。修改立即生效，已被占用的组合键会提示冲突。

| 快捷键 | 操作 |
| --- | --- |
| `⌘,` | 打开设置 |
| `⌘K` | 查看快捷键 |
| `⌘⇧T` | 循环切换主题 |
| `⌘B` / `⌘J` | 显示或隐藏侧边栏 / 任务面板 |
| `⌘F` | 打开看板并聚焦搜索 |
| `⌘1`–`⌘9` | 按从左到右的顺序切换标签页 |
| `⌘W` | 关闭当前标签页或设置窗口 |
| `⌘⇧I` | 检查界面：焦点描边，以及最近一帧的耗时 |

![看板（深色）](docs/screenshots/dashboard-dark.png)

## 仓库结构

```
crates/elk_core   领域模型 + git 引擎 + 配置 + 扫描 + 监听 + 任务队列（无 UI 依赖）
crates/elk        CPUI 桌面入口：启动日志、UI（ui/）、数据层（data.rs）、品牌主题（theme.rs）、语言（i18n.rs）、毛玻璃背景
  src/bin/elk-shot.rs  离屏渲染界面为 PNG 的截图工具（无需开窗口）
```

主题令牌在 `crates/elk/src/theme.rs`：深林绿 `#1F5F4A` 主色、鹿角金 `#D9A441` 强调色、
默认是暖中性灰的明暗两套（docs/plan/07-branding.md），浅色一套是不刺眼的近白，不是纯白，另有海洋蓝、雾紫、纸色、墨色与暮色；界面使用语义主题令牌。

Git 引擎边界（docs/adr/0001）：libgit2 只读（状态 / 引用 / diff / 历史），
全部写操作与网络操作走系统 `git` 命令行（hooks、LFS、签名、凭据与终端一致）。

## 开发

```bash
mise install          # Rust 1.100.1（rust-toolchain.toml 兜底）
cargo run -p elk      # 打开 Elk 窗口
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

### 界面截图

```bash
cargo run -p elk --bin elk-shot -- docs/screenshots   # 看板 / 任务面板 / 仓库视图（变更·历史·分支面板）/ 设置 × 明暗
python3 scripts/compress-png.py docs/screenshots/*.png # 截图工具不压缩，顺手压一下
# --gap 20 可放大块间距预览，--scale 1 输出更小的图
```

`--size 1280x820`、`--scale 2`、`--only repo-dark` 可选。截图里的毛玻璃用一张柔和的底图代替。

## 数据目录

macOS、Linux 和 Windows 都保存在用户主目录的 `.config/elk`：macOS / Linux 为 `~/.config/elk`，Windows 为 `%USERPROFILE%\.config\elk`。可通过 `ELK_HOME` 显式覆盖。

```
config.toml      设置（主题、语言、块间距、自定义快捷键、Git 路径、并发、刷新间隔等）
workspaces.toml  工作区与仓库列表（可手工编辑）
state.json       界面状态（总览置顶仓库等，保留旧字段以兼容）
cache/repos.json 上次快照缓存
logs/elk.log     滚动日志（ELK_LOG=debug 调整级别）
```

## 测试

`crates/elk_core/tests/`：临时仓库夹具覆盖空仓库、分离 HEAD、合并 / 变基中、
linked worktree、bare、重命名、二进制、非 ASCII 路径等边界场景；
任务队列的失败隔离、跳过、取消（含 hook 进程组终止）。

历史设计文档位于 `docs/plan/`：`04` 的布局与交互原则仍作参考，其余 UI 部分已不适用。

## 许可证

MIT，见 [LICENSE](LICENSE)。
