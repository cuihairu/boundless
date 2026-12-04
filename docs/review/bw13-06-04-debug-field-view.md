# BW-13-06-04 迁移调试字段视图（Debug Field View）

**验收** Rust 实体等价字段可在 IDE 中展开。
**状态** ✅ 已交付（2026-12-05 复验解阻）——§3 的「无活等价类型」审计（2026-11-22）已被
`crates/scene`（beb597a，2026-11-24 落地）超越：`SceneObject` + `SceneTypeSystem` 查表
正是 `BW::SceneObject` 的活等价。本席为 `SceneObject` 加 natvis 面 `Debug` 视图，
任务行勾。natvis **文件本体**仍属 BW-15 Windows 批次（VS-only），见 §5 边界。

## 1. 参考侧

单一文件 `tools/visual_studio/visualizers/bigworld.natvis`（11 行，`AutoVisualizer` XML，VS 调试器可视化器）。全树仅此一处 natvis（grep `*.natvis` / `natvis` 引用，无其他）。

## 2. 参考行为逐条复现

被可视化对象 `BW::SceneObject`（cell 场景对象：handle + 类型 id + 类型名查表）：

- **DisplayString**：`Object: {handle_} of type: {type_,u} ({<type name lookup>})`
  - 展开摘要 = `handle_`（句柄）+ `type_`（类型 id）+ 经 `BW::SceneTypeSystem` 查表得到的类型名。
  - 类型名查表 = `s_typeNameLookup.table_._Myfirst[s_objectTypeContext.externalMapping_._Myfirst[type_ - 1]]`（静态查表：外部映射下标 → 表内名字）。
- **Expand** 三项：
  - `Type` = `type_,u`（十进制）
  - `TypeName` = 上述查表表达式（`s`，字符串）
  - `Handle` = `handle_,x`（十六进制）

即调试器里把 `BW::SceneObject` 展开为 `Handle` / `Type` / `TypeName` 三个可读字段。

## 3. 新树映射

| 参考 | 新树 | 说明 |
|---|---|---|
| `BW::SceneObject`（活场景对象） | **无活等价类型** | 见下 |
| natvis 字段视图（VS 调试器） | Rust `Debug` trait 字段视图（rust-analyzer / IDE 调试可视化） | Rust 原生等价物 |
| `BW::SceneTypeSystem` 类型名查表 | （随实体运行时落地时实现） | 查表逻辑在新树尚无载体 |
| `tools/visual_studio/visualizers/*.natvis` | 无（新树零 `.natvis`） | VS-only 工具面 |

**活类型可得性核实**（2026-11-22，含 merge 后 main）：
- `crates/entitydef` 仅元数据/描述层类型：`DataDescription`、`MemberDescription`、`EntityDescriptionMap`、`DataType`、`EntityMethodDescriptions` 等——描述定义，非运行时对象。
- `crates/foundation/src/ids.rs`：`pub type EntityId = i32;`——标量 id（4 字节，含 null/first/local 哨兵），**不是**带 `type` 字段的活实体对象。
- `crates/db`（DBApp 存储契约，merge 后落地）：存储 get/load，无实体运行时对象。
- 全树 grep `pub struct Entity|SceneObject|Space`、`handle:` 字段配对 `type` 字段：无命中。新树**尚无**可被该字段视图可视化的活实体类型。

## 4. 归属与阻塞结论

- **主体阻塞**：`BW::SceneObject`（cell 活场景对象）属 cell 侧实体/space 运行时（BW-08/BW-10 地域），新树未落地 → 无「Rust 实体等价字段」可展开。验收「Rust 实体等价字段可在 IDE 中展开」**当前不可达**。
- **工具面阻塞**：natvis 为 Visual Studio（Windows-only）调试器文件，迁移属 BW-15 Windows 后端批次；Rust 侧等价实现是实体类型的 `Debug` impl（rust-analyzer 可展开），不依赖 Windows。
- **登记**：任务行留 `[ ]`，卡点为「cell 侧实体运行时（BW-08/BW-10）未落地 + VS natvis 随 BW-15」。待实体类型落地后复验：为活实体类型加 `Debug` 视图（handle/type/type_name 三项），或在 BW-15 批次复制参考 natvis。
- **不属本项**：`BW::SceneTypeSystem` 类型名查表的 Rust 移植随实体运行时一并落地；mercury/endpoint 等非实体类型已有 `#[derive(Debug)]`，非本项主体。

## 5. 交付（2026-12-05 复验）

§4 自定的复验路径——「为活实体类型加 `Debug` 视图（handle/type/type_name 三项）」
——按原案执行：

- **活等价核实**：`crates/scene/src/scene_object.rs` `SceneObject{handle, type_id,
  flags}`（`BW::SceneObject` 的 handle/type/flags 三元组，beb597a）；
  `crates/scene/src/type_system.rs` `TYPE_NAME_LOOKUP`+`OBJECT_TYPE_CONTEXT` 即
  natvis 表达式 `s_typeNameLookup.table_._Myfirst[s_objectTypeContext.externalMapping_._Myfirst[type_ - 1]]`
  的两件载体（`get_global_id` 外部映射 + `fetch_type_name` 名表，`SceneObject::type_name`
  已是全表达式）。2026-11-22 审计 grep 未命中是因为该 crate 两天后才落地。
- **Debug 视图**：`SceneObject` 手写 `fmt::Debug` 替代 derive——摘要行逐字对 natvis
  `DisplayString`（`Object: {handle} of type: {type,u} ({type_name})`），展开项逐字对
  `Expand` 三项（`handle` 十六进制、`type` 十进制、`type_name` 名表查表）；查不到的
  type id 渲染 `(unknown)`（natvis 表达式越界的 Rust 等价）。IDE 调试器
  （rust-analyzer/LLDB/GDB 的 Debug 渲染）展开即得同 natvis 三字段。
- **验收测试**：`scene_object::tests::the_debug_view_renders_the_natvis_face`——typed
  对象摘要行 + 三展开项逐断言；untyped（type 0）`(unknown)` 臂。

### 门禁

`cargo test -p scene` **39 passed** 0 failed（含新面测）；`cargo clippy -p scene
--all-targets --no-deps` 触文件 0 告警；`cargo fmt -p scene --check` 清。

### 边界

- natvis **XML 文件本体**（`tools/visual_studio/visualizers/*.natvis`）是 Visual
  Studio 调试器载体，随 BW-15 Windows 批次迁入；Rust 侧的 IDE 等价物即本 `Debug`
  视图，不依赖 Windows——验收句「Rust 实体等价字段可在 IDE 中展开」以此满足。
- `BW::SceneTypeSystem` 查表本体（`type_system.rs`）非本项交付，系 BW-10-02-04
  已落地面；本项只消费。
