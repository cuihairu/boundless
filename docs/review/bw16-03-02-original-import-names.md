# BW-16-03-02 — 原版导入名称和路径

Acceptance: **Demo 无需改导入** — the FantasyDemo scripts import under the
Boundless interpreter with their reference text verbatim: `import BigWorld`
resolves to the per-role registered surface, each script's class statement
subclasses the registered base, and the module names resolve from the
res-root script paths as the reference lays them out.

## Why this row unblocked

The row's blocker note said the demo tree was absent from the repo
(`examples/fantasydemo/` 目标位未入仓，无 Demo 可跑原样导入). That went stale
when BW-14-01 landed: the tree is in at `examples/fantasydemo/res/` (21
files — five entity types, Base/Cell/Client scripts, `entities.xml` /
`alias.xml` / `db.xml`, `server/bw.xml`), delivered by 01-01..01-06
(845831f / c68667c / 41b6f2b / cb820db / b96b2a4 / fccd8bd), self-described
as the byte-identical mirror of the tracked fixture
`docs/review/fixtures/fantasydemo_def/res/`.

The import mechanism itself predates this row: **import names** =
`BigWorld` registered per role (`crates/python-host/src/script_types.rs` —
`Entity` for cell/client, `Proxy` standing on `Base` for baseapp, per the
reference's four registration sites), **import paths** =
`role_paths` (`crates/python-host/src/import_paths.rs`, BW-03-01-02/04) —
`scripts/common`, `scripts/common/Lib`, and on non-Windows
`scripts/server_common/lib-dynload-<platform>[_<config>]`, the same segments
the EL7 synthesis independently confirmed (see
`bw15-02-05-el7-baseline.md` §6.1).

## The proof

`crates/python-host/src/script_types.rs`:

- **Product-tree import scenarios** — the unchanged-import face the
  fixture-mirror scenarios already carry, now over the product tree:
  `scenario_the_product_{cell,base,client}_scripts_import_unchanged`.
  Each imports the role's scripts (`import BigWorld, <Script>`) from
  `examples/fantasydemo/res/scripts/<role>` with the tree's text verbatim
  and asserts the class statement resolved against the registered base
  (`issubclass` + `__bases__[0] is` the very type object the module
  carries): cell → Avatar/Guard/Space on `BigWorld.Entity`; base →
  Account/Avatar on `BigWorld.Proxy`, Guard/Space on `BigWorld.Base`;
  client → Account/Avatar/ClientOnly/Guard/Space on `BigWorld.Entity`.
  Twelve modules, zero edits.
- **Lockstep guard** — `the_product_demo_tree_mirrors_the_fixture_byte_for_byte`:
  the product tree and the fixture mirror carry the same file set with
  byte-identical content (`__pycache__` skipped — import bytecode, and
  gitignored in both trees). An import proof on either tree covers both,
  and the two cannot drift apart silently.

The scenarios keep the harness's one-process-per-scenario contract
(`the_scenarios_run` spawns each with `--exact --ignored
--test-threads=1`): the interpreter refuses a second init in one process,
so batching several scenarios into one process by a shared filter is a
caller error, not a harness one.

## Tests

- `cargo test -p python-host --lib script_types::` — **4 passed**, 0 failed
  (the runner face + the lockstep guard; the scenarios run through
  `the_scenarios_run`, which now carries 11 scenarios including the three
  product-tree ones and passed).
- Each product scenario run standalone (`--exact --ignored`) — **ok ×3**.
- `TMPDIR=/tmp cargo test -p python-host --lib` — **156 passed**, 0 failed.
- `cargo clippy -p python-host --all-targets --no-deps` — 0 warnings in the
  touched file (the pre-existing workspace `blowfish` unused-dep note is
  outside this row).
- `cargo fmt -p python-host --check` — clean.

## Boundary

This row is the **import face**. The Demo's behavioural acceptances —
definitions load (01-01), account login and character creation (01-02),
entry/movement/AOI (01-03), Guard/Space scripts (01-04), logout/log back in
(01-05) — are BW-14-01's own rows, ticked. Art resources are not part of
the tree (the generator emits scripts/config only), so a full client visual
run stays with the platform rows (BW-15-03/04). The Windows DLL/CPython
discovery arm of import paths is `#[cfg(windows)]` in `role_paths` and
follows the Windows platform rows.
