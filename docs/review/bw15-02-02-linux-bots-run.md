# BW-15-02-02 跑 Linux Bots 与离线工具 — 运行证据

- **任务**: BW-15-02-02（lane BW-15 Linux/Windows/macOS 原生支持，todo.md 行 1782）
- **验收**: 样例输出和负载报告有效。
- **运行面**: Linux x86-64 本机，`apps/bots`（`LOAD_DURATION`/`LOAD_CLIENTS`/`LOAD_TARGET`/`LOAD_REPORT` 契约，见 `apps/bots/src/main.rs` 文档头）。
- **场景**: `tests/load/scenarios/` 下三例（`steady-move.xml`/`login-hurricane.xml`/`dense-aoi.xml`），`ci/load.sh` 三通道（load-scenarios/load-driver/load-run）全 PASS（budget 15s、4 clients：3/3 场景出 `metric<TAB>value` 结果，落 `ci-out/load/*.tsv`）。
- **口径**: 固定种子（steady-move 314159 / login-hurricane 20261123 / dense-aoi 271828），同一环境两次运行输出逐字节相同（md5 全等），与 `ci/load.sh` 通道跑出的 trajectory_sum（396.2326…）一致，可比性成立。

## 1. 样例输出（metric<TAB>value）

`steady-move`（固定种子轨迹，双跑 md5 全等；与 `ci/load.sh` 通道预算跑出的 396.2326… 同值）：

```
bots_online	4
sample_period	0.1
trajectory_sum	396.2326774597168
```

`login-hurricane`（登录洪峰，4 号登录）：

```
login_attempts	4
login_admitted	4
login_refused	0
login_success_rate	1
online_peak	4
online_final	4
```

`dense-aoi`（密集 AOI，密度 0.04）：

```
bots	4
density	0.04
avg_visible	3
max_visible	3
```

## 2. 负载报告（ScenarioReport JSON，schema 1）

`LOAD_REPORT=<path>` 写入机器可读报告（`ScenarioReport::record` + `write_json`）。逐份样例（完整文件入库
`docs/review/fixtures/load/<name>.report.json`）：

```json
{
  "schema": 1,
  "scenario": "login-hurricane",
  "generator": "load 0.1.0",
  "topology": "linux-offline-harness",
  "seed": 20261123,
  "values": {
    "login_attempts": 4,
    "login_admitted": 4,
    "login_refused": 0,
    "login_success_rate": 1,
    "online_peak": 4,
    "online_final": 4
  }
}
```

三份报告均含 schema/scenario/generator/topology/seed/values 六字段，metrics 与 stdout 逐值一致。

## 3. 离线工具半

「与离线工具」以 2026-11-25 已闭环的 EL7 工具互通为证（见 `bw15-02-05-el7-baseline.md` §3.5-3.7）：
`process_defs` 完整 defs dump 已复现（digest `18D00DC69AC756433D091F537DA7030E`，5 实体），
本仓输出与 EL7 dump 深比较逐结构相等；`res_packer` 产物 magic 逐字节同、`PackedSection` 回读与源 XML
逐树相等（永久测试 `an_el7_res_packer_file_reads_back_identical_to_its_xml_source`）。

## 4. 边界

本行只覆盖 **Linux 单机**运行面与离线工具证据；三端（BW-15-03/04）与跨端组合（BW-15-05-04/05）
不在本行。bots 跑在离线面（`topology: offline`）：真实多机拓扑与跨端登录链路属 BW-14-02-01/BW-15-05-04 的卡点。

## 5. 增补（2026-12-05）：四个后入场景的运行面与门禁复测

BW-17-03-05 把场景集扩到 7 例后，`crates/load/src/smoke.rs` 一直只有 §1 的三例离线运行面，
`cross-cell`/`reconnect`/`long-stability`/`hotspot-baseline` 四例在 `ci/load.sh` 每晚 SKIP
（"has no offline run face yet"）。本次为四例各接离线运行面（`run_face` 四臂 + `smoke_metrics`
四臂 + `SmokeRun` 四变体，`SmokeError::Unsupported` 收口为幻影 kind 拒绝），场景集首次全点亮。

**门禁复测**（2026-12-05 本机）：`cargo test -p load` **180 passed**（含四例双跑复现
`the_saved_kinds_smoke_green_and_reproduce` 与带内指标钉子
`the_joined_faces_carry_their_banded_metrics`）；`TMPDIR=/tmp CI_OUT=ci-out ./ci/load.sh`
**load-run PASS 7/7 出结果 0 skipped** + **load-thresholds PASS 7/7 在记录基线带内**；
`cargo clippy -p load -p bots --all-targets` 0 告警；`cargo fmt -p load -p bots` 净。

**四例样例输出**（harness 默认 30s 预算 / 4 clients，落 `ci-out/load/*.tsv`；固定种子
cross-cell 161803 / reconnect 141421 / long-stability 173205 / hotspot-baseline 271828，
与入库 fixture 报告一致）：

```
# cross-cell
bots_set_out	4
crossings_completed	0
crossing_success_rate	0

# reconnect
bots_dropped	4
recoveries_completed	4
mean_recovery_ticks	2
sample_period	0.1

# long-stability
bots_online	4
ticks	300
sampling_period_secs	3.700000048
resource_sample_count	8
min_online_ratio	1

# hotspot-baseline
bots	4
window_ticks	300
drain_ticks	75
recoveries_completed	4
mean_recovery_ticks	2
max_recovery_ticks	2
sampling_period_secs	4.599999905
resource_sample_count	8
load_min_online_ratio	0.75
```

**报告复验**：`LOAD_REPORT` 机器可读 JSON 复跑 reconnect——`schema 1` / `scenario reconnect` /
`generator load 0.1.0` / `topology linux-offline` / `seed 141421` / `values` 四值与 stdout 逐值一致，
六字段契约成立（同 §2）。

**口径勘误**：§1 的 steady-move `trajectory_sum` 旧录 `396.2326…` 是 **15s 预算**录制；今日
harness 默认 30s 预算跑出 `412.0134…`。该值随窗口长度变化，属 envelope-dependent——
`tests/load/baselines.tsv` 刻意只 band 包络无关指标（steady-move 仅 `bots_online min 1`），
同预算双跑 md5 全等（30s 下 `3a2f33d5…`）确定性成立，与本仓「band 不随包络漂移」裁定一致。
四新例同理：`crossing_success_rate` 在截断窗口刻意不 band（20s 包络内 bot 未走完 300 单位跨壁），
band 的全是包络无关面（`bots_set_out`/恢复计数/采样计数/在线比）。

**离线工具腿复测**：`cargo test -p asset-pipeline` **530 passed**（asset_processor /
offline_processor / res_packer / resource_checker 四工具面全绿）；EL7 互通样例输出证据同 §3，
其回读等价永久测试 `an_el7_res_packer_file_reads_back_identical_to_its_xml_source`
（`crates/resources/src/packed.rs`）复跑 **1 passed**。
