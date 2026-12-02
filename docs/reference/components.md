# Engine crates component reference

The mainline faces (networking, database, entitydef, python-host, load,
clients, tools) are covered in the topic sections. This page registers the
remaining engine crates so every crate in the workspace has a documented
landing point; delivery state follows `todo.md` (BW-nn anchors).

| Crate | Scope | Delivery anchor | Status |
| --- | --- | --- | --- |
| `compiled-space` | Compiled space binary container readers (BWTB/BWST/BWAL/BWCS) | BW-10-02-01 | delivered, crate-local; space assembly flows documented in [Architecture: resource system](/architecture/resource-system) |
| `launcher` | BigWorld launcher (`tools/bwlauncher`) | BW-13-05-05 | delivered; usage in [Guide: standalone server](/guide/standalone-server) |
| `message_logger` | Log ingestion protocol, component registration, fields and queries | BW-12-02 | delivered; operations face in [Operations: analytics](/operations/analytics) |
| `physics` | Collision faces (BSP trees, world triangles) | BW-10-03 | delivered; consumed by navigation/waypoint chain |
| `profiler` | Profiler frame and counter compatibility layer | BW-12-03-01 | delivered; used by load testing ([Operations: load testing](/operations/load-testing)) |
| `waypoint-gen` | Waypoint flood generation | BW-10-05 | delivered; patrol validation in [Operations: load testing](/operations/load-testing) |

## VS Code extension

`extensions/vscode` carries the Boundless helper extension (task-source
views, log tooling). Its own README is authoritative; the docs site does
not mirror it.

## Doc-map for the repo-root ledgers

Three root-level ledgers intentionally stay outside the docs site:

- `README.md` — repository entry point and quick start.
- `COVERAGE-LEDGER.md` — per-crate coverage bookkeeping (audit artifact).
- `todo.md` — task ledger with acceptance evidence (the `docs/review/`
  per-task audit notes are excluded from the site build via `srcExclude`
  and remain the seats' evidence area).
- `crates/test-support/RUNS.md` — test-support run bookkeeping.
