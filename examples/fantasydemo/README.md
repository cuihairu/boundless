# FantasyDemo reference project (BW-14-01)

The BigWorld reference revision's bundled game, mirrored as the Boundless
template project: five entity types (Account, Avatar, Guard, Space, ClientOnly),
Base/Cell/Client scripts, `entities.xml`/`alias.xml`/`db.xml` and
`server/bw.xml`.

## Provenance

- Source: `programming/fantasydemo/res/` at the reference revision recorded in
  `todo.md` (generator `programming/bigworld/scripts/generate-fantasydemo-assets.py`,
  registry `docs/review/bw14-01-06-resource-generation-registry.md`).
- **Byte-identical mirror** of the tracked fixture
  `docs/review/fixtures/fantasydemo_def/res/` (21 files) — do not edit here and
  there independently; both trees must stay in lockstep.
- Art resources are not part of this tree (the generator emits scripts/config
  only; no art substitute is produced).

## Acceptance status (BW-14-01)

| Item | Status |
|---|---|
| 01-01 Load entity definitions & config | ✅ 845831f |
| 01-02 Account login & character creation | ✅ c68667c |
| 01-03 Entry, movement, AOI | ✅ 41b6f2b |
| 01-04 Guard & Space scripts | ✅ cb820db |
| 01-05 Log out / log back in | ✅ b96b2a4 |
| 01-06 Resource generation registry | ✅ fccd8bd |

## Layout

```
examples/fantasydemo/
└── res/
    ├── scripts/
    │   ├── base/    Account Avatar Guard Space
    │   ├── cell/    Avatar Guard Space
    │   ├── client/  Account Avatar ClientOnly Guard Space
    │   ├── entity_defs/  5 .def + alias.xml
    │   ├── db.xml         seed accounts/characters
    │   └── entities.xml   entity registry (generated banner, see docs note)
    └── server/
        └── bw.xml        server config (self-contained; no parent defaults)
```
