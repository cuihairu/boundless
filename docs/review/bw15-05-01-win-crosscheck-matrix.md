# BW-15-05-01 / BW-15-03-01 — Windows 交叉编译矩阵（windows-gnu check 面）

日期：2026-12-05。主机：Linux（fleet 无 Windows/macOS 能力主机，`ops_caps-query` 当日复核=空）。
工具链：cargo 1.100.0，rustup target `x86_64-pc-windows-gnu`（mingw 链接器在位）、`aarch64-apple-darwin`。
方法：`cargo check --workspace --all-targets --keep-going --target <triple>`，逐 crate 取错误面。

这是「本地编译+单测兜底」腿：check 不需链接、不需真机；实弹（启动/关服/互通）仍待窗口（三端 runner）。

## 修复面（本批，六处）

| # | 面 | 修法 | 参照依据 |
|---|---|---|---|
| 1 | `crates/profiler/src/lib.rs` `create_new_json_dump_file` | `localtime_r` → `local_time` cfg(unix/windows) 双臂（windows=`localtime_s(tmDest, sourceTime)`，libc 0.2.191 windows 绑定携带） | `profiler.cpp:1299` 裸 `localtime`；`_r`/`_s` 是各平台 CRT 的可重入拼法 |
| 2 | `crates/profile/src/profiler.rs` `local_stamp` | 同上双臂 | `profiler.cpp:1305-1315` 档名墙钟 |
| 3 | `crates/python-host/src/bw_profile.rs` | `BW_W_OK` 常量 cfg 双臂（windows=字面 2） | `bw_profile.cpp:18-23` 参照自带 Windows 臂（`BW_ACCESS=_access`/`BW_W_OK=2`）；libc windows 已把 `access` 链到 `_access`，只缺常量 |
| 4 | `crates/python-host/src/resmgr.rs` ×3（`int_object`/`coerce_plain_int64`/`WriteKind::Int64`）+ `interpreter.rs` 测试 + `tests/bridge_baseline.rs` | `PyLong_FromLong`/`PyLong_AsLong` 按 CPython ABI 取平台 `long`：FFI 边界处 `as std::os::raw::c_long`/`as i64` 精确收放 | LLP64（Windows `long`=32 位）vs LP64（Linux=64 位）；C++ 参照在 Windows 上同样是 `long` 变量赋值收窄，port 写死 i64 只在 LP64 上侥幸成立 |
| 5 | `crates/load/src/resource.rs` | `ticks_per_second()` cfg 双臂（非 unix=POSIX 默认 `CLK_TCK==100`，仅注入 parse 面可达——无 procfs 主机 `take` 先失败） | `/proc/self/stat` tick 缩放 `_SC_CLK_TCK`；libc windows 无 `sysconf` |
| 6 | `crates/resources/src/file_system.rs` `symlinks_follow_stat_semantics` | 测试门 `#[cfg(unix)]` | `symlink(2)` 面无 CRT 直译（`CreateSymbolicLinkW` 需特权）；lib 面不受影响 |

## windows-gnu 终态矩阵

**全 workspace 绿，除**：

| 单元 | 错误 | 根因（精确到模块臂） | 归属行 |
|---|---|---|---|
| `mercury` lib（19 错）/ lib test（34 错）——**2026-12-05 下午二收窄至 10 错（全是 3 个 import 根的级联）**：`std::os::fd`、`platform::interface`、`platform::socket` 在 endpoint.rs 缺 windows 面（RawFd/接口名索引/socket 层），E0277/E0308 的 str 尺寸错全是这三根的下游噪声；test 34 错中 darwin 同族已被同批门掉 | `platform::interface`/`platform::socket` 在 windows 靶缺席（`crates/platform/src/lib.rs` 门 `cfg(unix)`）；darwin 同族的 `event_dispatcher`/`udp_channel`/`network_interface` 消费模块已随接口门掉（见 darwin 面收窄节） | 深水区平台移植：platform 的 socket/interface Windows 臂（`endpoint.rs` 的 `std::os::fd` 随之换 `AsRawSocket`）+ `WSAPoll` 事件面 | BW-15-05-01/BW-15-02/BW-15-03 的既登记「剩余」 |
| `platform` 3 个测试夹具（`process_exit_baseline`/`mmap_library_baseline`/`io_timer_baseline`） | 各 1 错：import `platform::process`/`file`+`mmap`/`wakeup`——全为 `cfg(unix)` 模块 | 夹具是 BW-15-01-03/05+OPT-15-01-01 的三端验收面，头部明书「同码编译三端」；Windows 后端（`CreateProcess`/`CreateFileMapping`/`WSAPoll`）按行注记随 BW-15-03/BW-15-05 落地——**不门控夹具**，编译红正是该缺口的真实面 | BW-15-01-03/BW-15-01-05/OPT-15-01-01 |

## 勘误（stale 卡点，KB#27 族）

旧断言「Windows 端构建被 `crates/resources` unix-only 代码挡（`std::os::unix`/`Metadata::uid`，E0433/E0599）」**已过时**：`bwresource.rs` 的 `proc_self_uid` 双臂早已在树（`#[cfg(not(unix))]` 返 None），本批把唯一残余 unix 测试（symlink）门控后，`resources` 在 windows-gnu **lib+tests 全绿**。真挡面=上表两行。

## 实弹腿（不变，待窗口）

启动/关服/控制事件/互通验收需三端 runner：BW-14-04-04、BW-15-03-01..04、BW-15-04-01..05、BW-15-05-01..06 各行行尾注记保持「待窗口」。本矩阵只收窄**构建**腿。

## darwin 面

`aarch64-apple-darwin` check 终态（同法 keep-going）：**全 workspace 除 `mercury` lib（9 错：`event_dispatcher`/`network_interface`/`udp_channel`/`packet_receiver` 的 linux 门 + `socket` 模块缺 `IP_RECVERR` darwin 臂）外全绿——含 platform 三夹具（unix 模块在 darwin 在门内）、python-host/python-module（修 #7 后）。**

修复 #7：`MODULE_DEF` 的 `link_section` 按 ABI 分臂——ELF/COFF 用 `.data`（windows-gnu 已验证 COFF 接受），Mach-O 用 `__DATA,__data`（`crates/python-module/src/lib.rs` + `crates/python-host/src/bw_profile.rs`，RELRO 可写段语义两 ABI 各自保持）。首轮 darwin run 的 `libsqlite3-sys`/`alloca` build-script 失败在复跑未复现（build script 缓存命中）；若在三端 runner 上复现，属三方 dep 需真机 SDK，记待窗口。

## darwin 面收窄（2026-12-05 下午二）

`mercury` lib 的 darwin 9 错已落（见随码 commit）：只被 `network_interface`（门内）消费的 `fragmented_bundle`/`packet_sender`/`rate_limiter`/`request_manager` 四模块随接口门 `cfg(target_os = "linux")`；跨平台模块按 `tcp_channel` 的自门惯例补内门——`interface_table::attach`（统计定时器注册在 dispatcher 上）、`udp_bundle::prepare_packets`/`add_reply_orders_to`（通道感知发送半）、`enable_error_queue` darwin 臂=文档化 no-op（BSD 无 `IP_RECVERR` 队列，拒绝经 `SO_ERROR` 浮出，与 `readErrorQueue` 同一劈分）；`strerror` 从门内 `packet_receiver` 迁到 `misc`（本就纯 `std::io::Error` 实现）供门外的 `network_utils` 用。Linux 侧零行为变化（门内代码原样在门内），mercury 378 lib 测+全集成腿绿、server-runtime 全套件绿、workspace check 绿。

**收窄后 darwin 终态**：`cargo check -p mercury --target aarch64-apple-darwin`（lib）绿；`--all-targets` 与 `server-runtime` 的 darwin check 被三方 **C 工具链天花板**挡住——本机无 darwin CC（无 osxcross），`libsqlite3-sys`（bundled sqlite，479f31a 起随 db 默认 feature 进图）与 `alloca`（criterion dev-dep）的 build script 无法交叉编译；af0182b 时代的「server-runtime darwin --all-targets 绿」证据先于 479f31a 的 bundled-sqlite 默认化与 server-runtime 的 mercury 硬依赖，已不描述现势。解挡=三端 runner（真机 CC/SDK）到位后补 server-runtime darwin 臂审计；记录为待窗口。
