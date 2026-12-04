# BW-16-02-03 — Database driver isolation

Acceptance: **可单独启用后端** — each storage backend enables on its own;
the configured `<db><type>` selects the engine, and a name no linked
engine answers to fails the DBApp startup.

## The reference mechanism

`lib/db_storage/db_engine_creator.{hpp,cpp}` — `DatabaseEngineCreator`
registers itself into one global collection from a static initialiser, so
**the binary's link set decides which engines exist**. The engine TUs sit
beside the app for that reason (`server/dbapp/xml_engine_creator.cpp`,
`server/dbapp/mysql_engine_creator.cpp`): link `xml_engine_creator.o` and
the `xml` name answers; leave `mysql_engine_creator.o` out and no creator
answers `mysql` at all.

`DatabaseEngineCreator::createInstance(type, data)` walks the registered
creators in registration order; `create(type, data)` answers when
`type.empty() || type == typeName_`. No engines registered logs
`"No database engines registered."` and returns NULL.
`DBApp::initDatabase` (`server/dbapp/dbapp.cpp:427-440`) reports
`Database engine = %s` first, then calls `createInstance`; NULL fails the
init with
`DBAPP::initDatabase: Failed to create database of type: %s`.

## The port

- **`crates/db/src/engine.rs`** (new) — `DatabaseEngineCreator`,
  `DatabaseEngineData` (config + the parsed def map the engine indexes
  over), `register`, `create_instance`. The XML creator ships with the db
  crate and is seeded into the registry on first use — the reference's
  default backend, linked in every build. Rust has no static
  initialisers, so a backend crate calls `register` instead.
- **`crates/db-postgres/src/lib.rs`** — `POSTGRESQL_ENGINE_CREATOR`
  answers the `postgresql` name and connects on the config's
  `<db/postgresql>` child section; `register_database_engine()` registers
  it. The driver crate is the enablement unit (a separate crate, no
  feature needed): a binary that registers it can start on `postgresql`.
- **`crates/server-runtime/src/dbapp.rs`** — `DbApp::create_engine(defs)`,
  the `initDatabase` consumer face: the reported engine is the built
  engine; a `<db><type>` no linked creator answers to fails with the
  configured string.
- **`crates/db/Cargo.toml` + `lib.rs`** — the SQLite secondary store's
  bundled C build is the crate's only native dependency and is now behind
  `feature = "sqlite"` (default on; `rusqlite` is optional). Builds that
  leave the secondary store out (`--no-default-features`) compile without
  the bundled sqlite3. The DBApp engines themselves need no feature: xml
  is in-crate, the drivers are their own crates.

## The enablement proof

`crates/server-runtime/tests/db_backend_isolation.rs` —
`the_linked_creators_build_their_own_engines`:

| name | linked in this build | outcome |
| --- | --- | --- |
| `xml` | yes (built-in) | engine builds and serves the contract (`all_entities() == Ok([])`) |
| `postgresql` | yes (registered by the driver crate) | creator answers; the driver then fails on **its own** connection (`DbError::LostConnection`, port pinned to 1) |
| `mysql` | no (driver crate not merged yet) | no creator answers → startup fails with `Failed to create database of type: mysql` |
| memory | n/a (contract backend, never behind a creator) | serves reads with no database process |

The distinction under test is **selection succeeded vs no engine linked**:
`postgresql` reaching its connection attempt proves the creator was
found; `mysql` failing with `UnknownBackend` proves the name is
selectable in the config yet unavailable because no driver is linked.

## Tests

- `cargo test -p db --lib engine::` — **4 passed** (registry answer,
  unlinked-name failure, registered creator extending the link set, XML
  default shape).
- `cargo test -p server-runtime --lib dbapp::` — **5 passed** (the
  startup builds the engine it reports; an unlinked engine fails the
  startup).
- `cargo test -p server-runtime --test db_backend_isolation` — **5
  passed**.
- `cargo test -p db` — **551 passed**, 0 failed; `cargo test -p db
  --no-default-features` — **542 passed** (the 9 secondary-store tests
  drop out with the module, and the bundled sqlite3 compile is skipped).
- `cargo build -p db --no-default-features` — compiles without rusqlite.
- `cargo test -p db-postgres` — **165 passed**, 0 failed.
- `cargo test -p server-runtime --lib` — **1837 passed**, 0 failed.
- `cargo clippy -p db -p db-postgres -p server-runtime --all-targets
  --no-deps` — the touched files carry 0 warnings (the pre-existing
  workspace `blowfish` unused-dep note and the db-postgres test-lane
  warnings are untouched, outside this row).
- `cargo fmt -p db -p db-postgres -p server-runtime` — clean.
- `cargo run -p test-support --bin check-deps` — "layering check passed:
  no cycles, all edges point downward" (the new
  `server-runtime → entitydef` edge is the same downward edge the db
  crate already carries); `cargo test -p test-support --lib layering` —
  9 passed.

## Deviations (honest register)

1. **Registration**: the reference uses static initialisers; the port
   registers explicitly (`register_database_engine`). The XML creator is
   seeded lazily by the db crate itself, playing the binary-link-set role
   for the default backend.
2. **NULL fall-through**: a reference `createImpl` that returns NULL
   makes `createInstance` continue to the next creator. The port resolves
   the creator **by name first**, then invokes that one factory — a
   failed construction reports its own `DbError` instead of silently
   falling through to a creator whose name could not have matched.
3. **No-engines WARNING**: the reference logs "No database engines
   registered." and returns NULL; the port folds that outcome into the
   same `DbError::UnknownBackend` the DBApp failure path reports.
4. **XML production warning**: the reference warns "The XML database is
   suitable for demonstrations and evaluations only" when
   `DBAppConfig::isProduction()`; the port's `DatabaseConfig` carries no
   production flag, so that warning belongs to the app layer when the
   config grows one.
5. **MySQL driver**: the real driver is still on `lane/bw19-docs`
   (未并 main). It is a drop-in — a `db-mysql` crate calls
   `db::engine::register` with the `mysql` name, no further wiring.

## Boundary

This row enables the engines and wires the DBApp's engine-creation face.
The `dbapp` role's full startup wiring (parsing the def map from the
resource tree at role start, then handing it to `create_engine`) rides the
dbapp logOn face (the BW-14-02-01 remainder), not this row.