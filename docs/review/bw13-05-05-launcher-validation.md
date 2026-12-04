# BW-13-05-05 验证 launcher

**验收** 按配置启动同一产品入口。
**状态** ✅ 已交付（2026-12-05）。

组契约（BW-13-05 组头）：「盘点 `bwlauncher` …实际目标。验证导出语义和文件，
**单独列宿主及 SDK 的平台矩阵**」——平台矩阵归 BW-15 各平台行；本行验证的是
launcher 的**启动语义**。

## 交付面

`crates/launcher`——参考 `tools/bwlauncher/`（`bwlauncher.cpp`、`launch_db.*`、
`utils.*`）的移植：`bigworld://` 协议处理器。`.db` 文件（`<exePath>`）登记
产品入口；registry 登记安装位置；`bigworld://launch/<gameID>/<user>/<pass>`
按 gameID 查 `.db` → 启动该 exe 并带凭据。Windows 特有面（registry 布局、
UAC 提权重启、self-delete 批处理）经 `RegistryHost`/`FlowHost` 缝建模，语义
在任意平台可测。

## 验证（46 测全绿，`crates/launcher/src/tests.rs`）

- **验收句逐字**：`the_same_config_launches_the_same_product_entry`——同一配置
  （`crab.db` → `c:\games\crab.exe`）两次 `bigworld://launch/crab/user/pass`
  启动，两次落点逐字段相等（同配置 ⇒ 同一产品入口，`.db` 而非调用序决定入口）。
- 协议分发：`installed_flow_dispatches_the_protocol_url`（config→exe+凭据三元组
  逐字）、`installed_flow_launches_the_library_on_browse`（browse→library URL、
  不启动 exe）、`trailing_slash_is_stripped_before_parsing`、
  `an_unknown_command_is_reported_verbatim`。
- 配置登记：`register_game_writes_the_db_file`、`register_game_without_an_install`
  /`_with_missing_args`/`_denied_write_restarts_with_privileges`。
- 安装面：install flow 三态（未装询问/拒绝即停/装后分发）、registry 五值校验、
  current-user 优先回落 all-users、Windows 路径布局、self-delete 批处理两步。

## 门禁

`cargo test -p launcher` **46 passed** 0 failed；`cargo clippy -p launcher
--all-targets --no-deps` 触文件 0 告警；`cargo fmt -p launcher --check` 清。

## 边界（已注）

真实 Windows 的 `bigworld://` shell 注册与 UAC 提权是 OS 面，随 BW-15-03
Windows 行复测；本行验收（启动语义：按配置启动同一产品入口）以移植语义套件
满足，不需要 Windows 宿主。
