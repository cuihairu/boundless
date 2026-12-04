# BW-16-04-01 原版目标 → 新版模块/测试路径登记

**验收** 每个目标有模块与测试路径。本档登记原版构建目标（lib 库、服务端角色、
服务端工具、工具链、客户端）在新版树中的模块与测试位置；**未建目标**标注其计划
归属与解锁项，使 BW-16 开篇「登记原版构建目标、功能编号、新 crate/模块及测试位置」
的映射面完整，且可随各解锁项增量补齐。

**参考锚点**：`/home/cui/workspaces/BigWorld`，HEAD `dc3b0b59`（`bigworld-14.4.1-369-gdc3b0b59`）。
原版构建目标名 = `programming/bigworld/{lib,server,tools,client}/<dir>` 目录名
（`BW_ADD_LIBRARY(<dir>)` / `BW_ADD_EXECUTABLE(<dir>)`，目录名即目标名）。

## 1. 已合入目标（有模块与测试路径）

### 1.1 库（`lib/*` → `crates/*`）

| 原版目标 | 新版模块 | 测试路径 | 备注 |
|---|---|---|---|
| `cstdmf` | `crates/foundation` | 内联 `#[test]`（`crates/foundation/src/*`） | 基础工具/日志/时间 |
| `math` | `crates/foundation` | 同上 | `Matrix`/`Vector*` 等（BW-01） |
| `network` | `crates/mercury` | 内联（`crates/mercury/src/*`，323 测） | 流编解码 5/5（BW-01-02）；`platform::{interface,socket}` 面在禁区分块 |
| `entitydef` | `crates/entitydef` | `crates/entitydef/tests/*`（3 文件）+ 内联（238 测） | BW-04 全勾 |
| `entitydef_script` | `crates/entitydef` | 同上 | Python 绑定面 |
| `pyscript` | `crates/python-host` | 内联（145 测，含 62 场景 out-of-process） | BW-03-01 全勾 |
| `script` | `crates/python-host` | 同上 | `Script::init` 序列（BW-03） |
| `resmgr` | `crates/resources` | 内联（`crates/resources/src/*`，212 测） | `BWResource`/`DataSection`（BW-01-04） |
| `asset_pipeline` | `crates/asset-pipeline` | 内联（62 测） | BW-13-01-01/02/03 已由 tools 席位勾 |
| `server`（`lib/server`） | `crates/server-runtime` | 内联（134 测） | 角色生命周期面随 BW-06..10 |
| `chunk` | `crates/chunk` | 内联（175 测）+ tests（5 文件） | BW-10-01（标识符/边界/portal/流式绑定） |
| `connection`/`connection_model` | `crates/connection` | 内联（38 测） | 客户端连接栈 wire face（BW-14-02-01） |
| `waypoint` | `crates/waypoint` | 内联（103 测）+ tests（6 文件） | 旧图 navmesh decode/邻接（BW-10-04） |
| `waypoint_generator` | `crates/waypoint-gen` | 内联（119 测） | 生成面（BW-10-05） |
| `compiled_space` | `crates/compiled-space` | 内联（127 测）+ tests（2 文件） | space.bin 二进制格式（BW-10-02-01） |
| `terrain` | `crates/terrain` | 内联（83 测）+ tests（3 文件） | Terrain2 readers（BW-10-03） |
| `scene` | `crates/scene` | 内联（38 测） | 服务端消费切片（BW-10-02-04） |
| `physics2` | `crates/physics` | 内联（104 测）+ tests（2 文件） | worldtri/BSP/portal 碰撞面（BW-10-03） |
| `bw_profile` | `crates/profiler` + `crates/profile` | 内联（43+44 测）+ tests（6 文件） | frames/counters 兼容层（BW-12-03） |
| `testing` | `crates/test-support` | 内联（113 测） | 共享测试框架（BW-18）+ 分层检查器（BW-16-01-01/02-05） |
| `unit_test_lib` | `crates/test-support` | 同上 | 同上 |
| `db`/`db_storage`/`db_storage_mysql`/`db_storage_xml`/`sqlite` | `crates/db` + `crates/db-postgres` | `db` 551 测（引擎注册面 BW-16-02-03：`db::engine` 工厂，SQLite 收进 `feature="sqlite"`）+ `db-postgres` 165 测（BW-09-06..07） | **部分**：MySQL 驱动随 db-mysql crate 落地即插（BW-16-02-03 偏差 #5）；三端矩阵（BW-15-05-03/04）待 |

### 1.2 服务端角色（`server/*` → `apps/server`）

原版 8 角色**各自成 app**；新版以**单二进制 8 角色**（`boundless-server <role>`，
BW-00-03-05）承载：

| 原版目标 | 新版模块 | 测试路径 |
|---|---|---|
| `baseapp` | `apps/server` | `apps/server/tests/role_lifecycle.rs`（8 角色启动/停止） |
| `baseappmgr` | `apps/server` | 同上 |
| `cellapp` | `apps/server` | 同上 |
| `cellappmgr` | `apps/server` | 同上 |
| `dbapp` | `apps/server` | 同上 |
| `dbappmgr` | `apps/server` | 同上 |
| `loginapp` | `apps/server` | 同上 |
| `reviver` | `apps/server` | 同上 |

（原版角色**业务逻辑**——登录链路、实体、AOI——未移植，属 BW-06..10；`role_lifecycle.rs`
只覆盖启动/停止面。）

### 1.3 服务端扩展与工具

| 原版目标 | 新版模块 | 测试路径 | 备注 |
|---|---|---|---|
| `baseapp_extensions`/`cellapp_extensions`/`dbapp_extensions` | `crates/python-module`（`boundless.so`）+ `crates/python-host` 宿主 | `crates/python-module/tests/import.rs` | **部分**：模块面（BW-00-03-03）绿；扩展**内容**（各角色 API，BW-03-03/04）待 |
| `process_defs` | `crates/entitydef` bin | `crates/entitydef/src/bin/process_defs.rs` + install 布局自检（BW-04-04-01） | CLI 与参考逐项对齐（BW-14-04-01）；EL7 互证见 `bw15-02-05-el7-baseline.md` §6 |
| `plugin_system`（tools） | `crates/plugin-host` | `crates/plugin-host/tests/*`（1 文件）+ 内联 | `PluginLoader` 移植（BW-13-06-03） |
| `client`（`bwclient`） | `crates/client` | 内联（862 测）+ tests（14 文件） | BW-11（窗口/设备/渲染后端，`render/` 建模参考 `IDirect3DDevice9` 生命周期） |
| `client`（可执行） | `apps/client`（`boundless-client`） | `crates/client/tests/map_display_baseline.rs`（BW-15-02-03） | Linux 腿 headless 软件渲染 |
| `modeleditor`/`worldeditor`（可执行腿） | `apps/editor`（`boundless_editor`） | `apps/editor/tests/edit_reload.rs`（BW-15-02-03） | 走 WorldEditor 保存路径；编辑器**库面**（modeleditor_core/worldeditor_ui 等）仍随 BW-13 |
| `bots` | `crates/bots` + `apps/bots`（`bots` bin） | `crates/bots` 内联（63 测）+ `crates/load`（场景/驱动，BW-15-02-02/BW-17-03） | 参照 `server/tools/bots/` |
| `message_logger` | `crates/message_logger` | 内联（228 测）+ tests（3 文件） | BW-12-02；EL7 互通 `opt-02-01-04-el7-mixed-deploy.md` |
| `bwlauncher` | `crates/launcher` | 内联（45 测） | BW-13-05-05（`tools/bwlauncher/`） |
| `bw_lsp` | `crates/entitydef-lsp`（bin） | `crates/entitydef-lsp/src/main.rs`（LSP 传输面）+ .def 语义测试承载于 `crates/entitydef` | BW-27-01：stdio LSP over 权威 entitydef 解析 |
| `offline_processor`/`resourcechecker` | `crates/asset-pipeline`（`offline_processor`/`resource_checker` 模块） | 内联（BW-13-02 面，530 测） | BW-15-02-02 离线工具腿 |
| `assetprocessor`/`batch_compiler`（tools） | `crates/asset-pipeline` | 内联（`asset_compiler.rs`/`batch_compiler.rs`/`task_processor.rs` 等，62 测） | BW-13-01-01/02/03 已由 tools 席位勾 |

## 2. 未建目标（有归属，无模块/测试路径）

| 原版目标 | 计划归属 | 解锁项 | 现状 |
|---|---|---|---|
| `appmgr`/`memhook`/`moo`/`romp`/`model`/`particle`/`speedtree`/`post_processing`/`scaleform`/`fmodsound`/`web_render`/`ual`/`gizmo`/`guimanager`/`guitabs`/`controls`/`input`/`camera`/`duplo`/`space`/`open_automate`/`emptyvoip`/`visual_manipulator`/`delegate_interface`/`ashes` | `crates/`（客户端/渲染/工具库） | BW-11 / BW-13 | 未建（`moo` 的设备生命周期面已由 `crates/client/src/render` 建模，完整渲染器待 BW-11；`space` 的服务端空间切片由 `crates/scene`+`crates/compiled-space` 承载，独立 crate 未建） |
| `chunk_loading`/`chunk_scene_adapter` | `crates/chunk` | BW-10 余卡 | `crates/chunk` 已承载标识符/边界/portal/流式绑定（BW-10-01），两目标为加载/场景适配切片，随 BW-10 余行并入 |
| `navigation_recast` | `crates/`（导航） | BW-10-05-03（选用范围待用户明示，行保持开不擅动） | 未建 |
| `bwentity` | 独立 crate 或并入 `crates/python-host` | BW-03 余行 | 实体 Python 绑定面已由 `crates/python-host/src/entity_runtime.rs`（`BigWorld.Entity`/`Proxy`）承载，独立 crate 未建 |
| `modeleditor`/`worldeditor`/`worldeditor_ui`/`particle_editor`/`modeleditor_core`/`editor_shared`（库面） | `crates/` + `apps/editor` | BW-13（编辑器立项） | **可执行腿已建**（`apps/editor` `boundless_editor`，BW-15-02-03，走 WorldEditor 保存路径）；编辑器库面未建 |
| `navgen` | `crates/`（导航） | BW-13 | 未建；`lib/waypoint_generator` 由 `crates/waypoint-gen` 承载（BW-10-05），navgen 本体（OpenGL 预览后端见 BW-15-06-01）未建 |
| `visualexporter`/`animationexporter`/`mayavisualexporter` | `crates/`（导出器） | BW-13-02 | 未建；宿主矩阵见 BW-15-06-02 |
| `bwmachined` | `crates/`（machined） | BW-15-02 | 未建；`server-runtime` 已有 machine_guard/reviver 面（BW-15-02-01），machined 守护进程本体未建；RPM 基线见 BW-15-02-05 |
| `clear_auto_load`/`consolidate_dbs`/`remove_db`/`snapshot_helper`/`sync_db`/`transfer_db` | `crates/`（DB 工具） | BW-09 | 未建（无 bin；`crates/db/src` 顶层孤儿副本未声明，活树为 `src/tools/*`） |
| `jit_compiler`/`bw_world_machine_import`/`visual_studio`/`exporter_common`/`common` | `crates/`（工具） | BW-13 | 未建 |
| `urlrequest` | `crates/` | BW-09 | 未建 |

## 3. 覆盖与卡点（2026-12-05 对账更新）

- **已合入**：28 个库目标（§1.1：基础/网络/实体/脚本/资源/资产管线/server/chunk/
  connection/waypoint 族/compiled-space/terrain/scene/physics2/bw_profile/db 族/test-support）、
  8 个角色目标（单二进制面 §1.2）、3 个扩展目标（模块面 §1.3）、
  12 个应用/工具（`client` 库+可执行、`apps/editor` 可执行腿、`bots`、`message_logger`、
  `bwlauncher`、`bw_lsp`、`process_defs`、`plugin_system`、`assetprocessor`/`batch_compiler`/
  `offline_processor`/`resourcechecker`）——**均已有模块与测试路径**（§1）。
- **未建**：客户端/渲染库约 25 个（含 `appmgr`/`memhook`/`urlrequest`）、编辑器库面 5 个、
  3 个导出器、`bwmachined`、6 个 DB 工具、其余工具与两 chunk 切片——
  **无模块与测试路径**（§2），各随 BW-09/10 余行/11/13 立项解锁。
- **部分**：`db`（MySQL 驱动即插待落地、三端矩阵 BW-15-05-03/04）、3 个扩展（扩展内容）、
  编辑器（可执行腿已建、库面待 BW-13）、`bwentity`（绑定面在 python-host、独立 crate 待）、
  `space`（切片在 scene/compiled-space、独立 crate 待）。

**卡点**：§2 目标的「模块与测试路径」依赖对应席位立项（BW-09/10 余行/11/13）；§1.2
角色业务逻辑依赖服务端运行时（BW-06..10）。本项按「已合入部分勾证据、未建部分记
归属与解锁项」的登记面交付，验收「每个目标有模块与测试路径」待 §2 全部立项后闭合。

## 4. 边界

本档只**登记**目标映射与测试路径，不新建 crate、不改代码；原版目标清单以
`programming/bigworld/{lib,server,tools,client}/` 目录为准（与 BW-15-06-01/02 的
后端/宿主登记同源）。