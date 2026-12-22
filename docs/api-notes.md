# API 备忘

记录当前使用中的 CPUI 0.4、git2 0.21、notify 9 与 elk_core 接口中核实过的行为。
旧的 GPUI 实现已经移除，相关笔记不再保留。

## git2 0.21 踩坑点

- `Repository::commondir()`（不是 `common_dir`），主工作树判定：`repo.path() == repo.commondir()`。
- `StringArray::iter()` 的 item 是 `Result<Option<&str>, Error>`，取名字要
  `.iter().flatten().flatten()`。
- `RepositoryState` 变体：`RebaseMerge`（无 `RebaseMailbox`）。
- 重命名文件的 `StatusEntry::path()` 返回旧路径，文件列表要用
  `delta.new_file().path()`。
- bare 仓库不能 `statuses()`，light snapshot 对 bare 返回全零计数。
- 未出生分支：`repo.head()` 返回 `ErrorCode::UnbornBranch`。
- `Patch::to_buf` 需要 `&mut self`；`line_stats()` 返回 `(context, add, del)`。
- `Status` 没有 `WT_COPIED`。

## elk_core 契约

- 只读 = `elk_core::read`（libgit2）；写 = `elk_core::ops` 构造 `GitCommand`
  参数数组，`cli::GitCli::run` 执行（`LC_ALL=C`、`GIT_TERMINAL_PROMPT=0`、
  只读加 `GIT_OPTIONAL_LOCKS=0`、`GIT_EDITOR=true`）。
- 取消：`CancelToken` 置标记 + 杀进程组（Unix `killpg`，Windows
  `taskkill /T /F`），hooks / ssh 子进程一并结束。
- 两级扫描：`ScanLevel::Light`（看板）/ `Full`（详情）；`Scanner` 限流 +
  single-flight（排队 / 扫描中的重复请求合并，运行中请求补一次）。
- 任务：`TaskQueue` 并发上限、同一仓库写操作串行（每仓库锁）、失败隔离、
  pull 前置检查（脏 / 中间状态 → `TaskState::Skipped("skip.dirty")` 等）。
  `TaskKind::Commit { push }` 在同一子任务内顺序执行提交 + 推送。
## 阶段 4（历史与引用）实施记录

- `read::history_page(path, skip, limit)`：revwalk `TOPOLOGICAL | TIME`，从 HEAD
  与所有分支 / 标签 tip 出发；`decoration_map` 把分支 / 标签名挂到提交上。
- `read::commit_detail` / `diff_commit_file`：first-parent tree diff；每文件补丁
  复用 `patch_for_path`。
- `read::refs_snapshot`：branches / tag_names / remotes / stash_foreach 汇总。
  注意 `StringArray::iter()` 双层 Option、`Remote::url()` 返回 `Result`、
  `stash_foreach` 需要 `&mut repo`。
- `graph::layout`：纯函数车道分配（父提交并入更低车道）；5 个快照测试锁定布局。
- 写操作全部走 `ops::*` 命令构造器 + `TaskQueue`；`SwitchBranch { create_from }`
  在同一子任务内"检出失败则创建"，实现跨仓库同名分支；merge / rebase 有
  脏树 / 中间状态前置检查（Skipped）。
- UI：仓库页有「变更 / 历史」两页，分支面板可停靠在仓库页右侧；历史行是提交图谱 +
  提交详情，点击文件在主区域查看统一或分栏 diff；引用操作在分支面板内完成。
- 批量分支 / 标签入口在看板工具栏，作用于"选中或全部"目标集。
## 阶段 5（冲突与高级操作）实施记录

- 冲突读取：index stage 位（flags>>12&7：1=base 2=ours 3=theirs）→
  `read::conflict_files` 返回三方 blob 内容；`conflict::parse_conflict_markers`
  纯函数解析 `<<<<<<< / ||||||| / ======= / >>>>>>>`（含 diff3 与未闭合块）。
- 解决：`ResolveOirs/ResolveTheirs` = `checkout --ours|--theirs` + `add`
  同一子任务顺序执行；`MarkResolved` = `add`；`ConflictContinue/Abort/Skip`
  按 `RepoState` 选择 `merge|rebase|cherry-pick|revert --continue/--abort`。
- hunk 暂存：`read::split_patch` 把补丁切成文件头 + hunks；
  `ops::apply_hunks` = `git apply --cached [-R]`（补丁走 stdin），
  `StageHunks { patch, reverse }` 承载选中 hunk 的补丁文本。
- worktree/子模块：libgit2 `worktrees()` + `find_worktree`（locked/prunable）、
  `submodules()`；写操作走 `git worktree add/remove/prune`、
  `git submodule update --init --recursive`。
- 交互式 rebase 移交：`ops::interactive_rebase_todo`（纯函数，pick 行）+
  `cli::open_in_terminal`（terminal 模板，`{cmd}` 占位）+ 编辑器模板
  （`{file}` 占位打开生成的 todo 文件）。
- 外部 diff：`[external] diff` 配置 + diff 面板按钮（经 shell 分离启动）。
- `.gitignore` 快速添加：未跟踪行按钮 → `ops::gitignore_add` 追加模式。

## CPUI 0.4 踩坑点（2026-12-18，UI 重做时核实）

- 主题：`Theme { ..Theme::light().with_accent(Color::hex(0x1F5F4A)) }` 覆盖令牌；
  `with_accent` 会派生 hover / active / ring / selection 与 accent 上的文字色。
  `Options::themes(light, dark)` 设明暗两套，`Ui::theme()` 读当前主题。
- `overflow_hidden()` 不能用在高度随内容自适应的容器上：内容会被整块裁掉
  （任务面板曾因此不显示）。固定高度或 `fill()` 的容器上才安全。
- `ui.resizable(size)` 的 `size` 是第一个面板的尺寸；让第二个面板固定要加
  `.size_second()`（`.min()` / `.max()` 约束它，`.min_rest()` 约束另一个）。
- 容器 `children_with_response` / `hover(|style| …)` 可做悬停与点击；
  `ui.separator()` 是直接方法（不是 Element），画一条主题边框色的线。
- `ui.badge(..).success() / .warning() / .danger()`、`ui.chip` 类小标签用
  `Ui::badge` + 主题色的 14% 淡底（`theme::tint`）自绘。
- 离屏渲染：`Offscreen::new_transparent(w, h, scale)` + `Context::new(theme)` +
  `ctx.frame(&mut target, &mut app)`，`target.snapshot().pixels` 为 `0xAARRGGBB`
  （预乘 alpha）。截图时把 `theme.motion` 设为 0，否则动画停在起始帧。
- 包里有多个二进制时，`cargo run -p elk` 需要 `default-run = "elk"`。

## CPUI 0.4 补充（2026-12-18，设置窗口 / 侧边栏 / 红绿灯）

- macOS 红绿灯：`Options::decorations(false)` 会连系统窗口按钮一起去掉。要保留按钮又要自绘
  标题栏，用 `.decorations(true).integrated_title_bar(true)`（可与 `.transparent(true)` 同用），
  再用 `ui.title_bar_insets()` 的 `left` / `height` 给标题栏留出位置；标题栏本身用
  `.drag_window()` 拖动窗口。
- 多窗口：`ui.open_window(Window::named(key), Options::new(..))`，所有窗口共用一个 `App`，
  `ui.window()` 判断正在构建哪个窗口。每个窗口有自己的 `Context`，但主题 / 外观 / locale /
  缩放由 runner 在帧后同步到其他窗口（`runner.rs` 的 `style`），所以在设置窗口里
  `ui.set_appearance(..)` 会带动主窗口；新窗口的 `options` 里这些字段被忽略。
- 关闭最后一个窗口默认退出（`App::update`）；设置窗口用默认装饰即可，不必再画标题栏。
- `ui.tree(&mut selected).children(|tree| tree.item(value, label).icon(..).children(..))`：
  单选模式下点击把 `selected` 设为该值并让 `Response::changed()` 为真（已选中再点不触发）；
  分支的子节点只在展开时构建，双击或点箭头切换展开。`T: PartialEq + Hash`。
- 文本元素没有内边距，只有外边距（`.mx()` / `.mb()` 等）；要留白就套一层容器。
- `ui.canvas(w, h).paint(|p| ..)`：`p.theme()` 借用 `p`，要先取出颜色再画；
  `p.line(from, to, width, color)`、`p.rounded(Rect, radius, color)`（可画实心圆）、
  `p.circle(center, radius, width, color)` 是描边圆。
- `ui.select(&mut value, &[(V, T)])`、`ui.number_input(&mut n, range)`（`usize` / `u64` / `f64` 都支持）、
  `ui.switch(&mut on, text)`、`ui.slider(&mut n, range).step(..)`，都用 `.changed()` 取结果。

## CPUI 0.4 补充（2026-12-18，去掉标题栏 / 可关闭标签）

- `ui.tabs(&mut value, &tabs).line().closable(&mut closed)`：每个标签带关闭按钮，点击它、
  中键点标签、或标签栏有键盘焦点时按 Delete（Apple 键盘上 Backspace 也算）都会把该标签的值写进
  `closed`，由应用自己从列表里删掉。选中的标签被关掉后，控件在**下一帧**自动选中顶上来的那个，
  所以这一帧要先自己兜底：`value` 可能已经不在列表里。`disabled_tabs` 的标签没有关闭按钮，但也会
  变灰且不能点，不能用它来「保护」某个标签。
- 没有标题栏时，窗口按钮的位置仍用 `ui.title_bar_insets()`（`left` / `height`）留出来：
  哪一块在最左就在哪一块留；`.drag_window()` 的容器里放控件是安全的（内部控件进
  `title_bar_widgets`，按下它们不会拖窗口），所以标签行、侧边栏顶部的空白条都能拖窗口。

## CPUI 0.4 补充（2026-12-18，红绿灯进岛 / 隐藏分隔线）

- macOS 红绿灯是系统画的，位置固定在窗口左上角，`title_bar_insets().left` 是它们的右边界再加一份
  同样的留白；界面卡片只要带外边距，按钮就会落在卡片外。侧栏岛现在四角都圆、离窗口边缘留
  「面板间距」（默认 4px）：红绿灯离窗口角约 20px，仍落在卡片里（圆角上限 10px、面板弧度 14px
  时弧线也切不到它们），顶部条用 `pl(insets.left)` 让出位置。
- `ui.resizable` 的分隔条没有开关：5px 宽的把手中间画 1px 线，颜色取 `theme.border`，悬停混入
  `theme.accent`，键盘聚焦画 `theme.ring`。要保留拖拽而不画线，用
  `ui.with_theme(把 border / accent / ring 置为透明的主题, |ui| …)` 包住整个 split，
  再在 `first` / `second` 闭包里 `ui.with_theme(原主题, …)` 还原。`Theme: Copy`，
  `with_text_scale` 在缩放相同时原样返回，嵌套不会叠加。
- 平面布局（不用孤岛卡片）时要注意：`ui.resizable` 的把手有 5px 宽、自身不画底色，面板贴边后它露出的是
  外面容器的底色。所以左侧面板不能再画自己的底色（否则两块之间会出现 5px 的缝），靠右侧面板的底色
  分出左右即可。
- 侧栏做「岛」：外框直接画在 `shell` 的 stack 里（宽度 = 侧栏宽度，收起动画时外套一层
  `overflow_hidden` 裁剪，避免行重排）；`island` 的底色由 `pane_fill` 按侧栏底色不透明度着色，
  macOS 的 `NSVisualEffectView` 放在窗口内容视图下方，只覆盖侧栏的可见区域，并跟随缩放与动画进度。
  岛不要加外阴影：外层裁剪会把阴影削成直角，深色主题下会在圆角后面透出一块方形底色。
- 侧栏与主内容之间的分隔条改成自己画（`ui/mod.rs` 的 `divider`）：一条 5px 宽、居中压在缝上的
  透明 `children_with_response` 容器，按下那帧记下起点，之后跟 `ui.input().down` + 指针位移改宽度，
  悬停时 `ui.set_cursor(CursorIcon::ResizeHorizontal)`。不用 `ui.resizable` 的原因：它的把手固定
  5px 且紧贴第一个面板，面板又要留在把手两侧，缝就窄不到 5px 以下；把 split 画在面板之上又会让
  空的 `first` / `second` 面板吃掉下面所有点击。代价是失去把手的键盘拖拽与无障碍角色。
- 毛玻璃由两部分组成：侧栏底色不透明度只改变绘制颜色，背景模糊材质（关闭 / 系统侧边栏 / 窗口底层）
  由 AppKit 选择；没有连续调节模糊半径的系统接口。
- 三块面板（侧栏岛 / 主内容 / 底部状态栏）四角都按 `theme.radius_lg` 圆角，弧度跟随「圆角」设置
  （0–10 px）。外层 shell 用 `.p(gap).gap(gap)` 统一留出窗口边缘与面板之间的缝，`gap` 来自
  `UiConfig.pane_gap`（「面板间距」，默认 4，滑块 0..=16）；macOS 上窗口透明，缝里透出桌面，
  其他平台由 shell 铺 `theme::chrome` 底色。状态栏不再画接缝，整条就是一块面板。
  侧栏的 `NSVisualEffectView` 跟着侧栏矩形走（`shell` 返回的 `Rect`），四角都遮罩。
- 可配置的块间距：`UiConfig.block_gap`（默认 8，滑块 0..=32）在「外观」里改，界面统一用
  `ui::parts::Spacing::new(block_gap)` 派生 `gap`（块间）与 `inset = gap + 4`（页边），再显式传给
  `shell` → `main_column` → `dashboard` / `repo_view` / `task_panel` / `status_bar` 与设置窗口。
  块间距只驱动页面内部卡片，不驱动侧栏与主窗口之间的缝（那是 `pane_gap`）。
  `elk-shot` 加 `--gap` / `--pane-gap` / `--radius` 可预览。

## CPUI 0.4 补充（2026-12-18，自绘标签栏）

- 内置 `ui.tabs(...).line().closable(..)` 样式写死：纯文字 + 2px 下划线，不能加图标 / 背景 / 圆点。
  要丰富的标签就自己用 `children_with_response` 画卡片：点击/中键选中、卡内的 × 按钮关闭，
  结果用 `Cell<Option<V>>` 上报，帧末再改状态（避免构建期借用冲突）。
- 点在容器内按钮上时，容器的 `clicked()` 不会触发（按钮自己消费），所以 × 关闭不会误选中；
  但中键点按钮会同时让容器 `middle_clicked()` 为真，二者都上报时以「关闭」为准即可。
- 自绘控件放在 `.drag_window()` 行里是安全的：容器与按钮都自动进 `title_bar_widgets`，
  按下它们不会拖窗口。
- 2026-12-22 标签栏改用 `ui.reorderable(&mut tabs, |item| item.value.clone()).row().gap(4).show(..)`：
  拖拽抬起标签、邻居让位、松手改 `tabs` 顺序，Alt+方向键移动聚焦的那一个，Esc 取消。
  **标签主体不能再用 `children_with_response`**：`drag_source` 只在按下那帧 `ctx.active == Some(条目 id)`
  时才起拖，内层容器一旦成为 active 就永远拖不动。点击 / 中键 / 悬停都改用 `show` 给的条目 `Response`
  （悬停底色自己算，不再用 `.hover(..)`），只有关闭按钮是自己的控件。
  顺序只在内存里（`open_tabs` + `dashboard_open`），`moved` 为 `Some` 的那帧写回。
