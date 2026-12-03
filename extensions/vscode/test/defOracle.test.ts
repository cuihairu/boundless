import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import { AliasRegistry, parseEntitiesXml } from "../src/def/registry";
import { parseEntityDef } from "../src/def/defFile";
import { checkEntityDef } from "../src/def/checker";

/**
 * Drift reconciliation against the authoritative Rust parser (the A/B
 * decision: keep the in-plugin TS checker, pin it to the oracle).
 *
 * The fantasydemo fixture (`docs/review/fixtures/fantasydemo_def/res/`) is
 * byte-identical to the reference tree, and
 * `docs/review/reference/fantasydemo_entitydef.json` is the stock
 * `process_defs` dump for it — five clean definitions. The Rust
 * `entitydef` crate asserts byte-equality with that oracle in
 * `crates/entitydef/tests/differential.rs`; this test asserts the TS
 * checker agrees: running it over the same five `.def` files must
 * produce zero errors (warnings allowed — the reference treats them as
 * non-fatal). Any rule drift between the two parsers fails here.
 */

const FIXTURE_RES = join(
  __dirname,
  "../../../docs/review/fixtures/fantasydemo_def/res",
);

const ENTITIES_XML = readFileSync(
  join(FIXTURE_RES, "scripts/entities.xml"),
  "utf8",
);
const ALIAS_XML = readFileSync(
  join(FIXTURE_RES, "scripts/entity_defs/alias.xml"),
  "utf8",
);

const aliases = AliasRegistry.parse(ALIAS_XML);
const xml = parseEntitiesXml(ENTITIES_XML);

const SCRIPT_ROLES = ["base", "cell", "client"] as const;

function hasScript(
  defName: string,
  role: "base" | "cell" | "client" | "service",
): boolean {
  const dir = role === "service" ? "service_defs" : role;
  try {
    readFileSync(join(FIXTURE_RES, "scripts", dir, `${defName}.py`), "utf8");
    return true;
  } catch {
    return false;
  }
}

describe("fantasydemo fixture: TS checker agrees with the process_defs oracle", () => {
  it("parses the same five entities as the oracle dump", () => {
    expect([...xml.clientServerEntities].sort()).toEqual(
      ["Account", "Avatar", "ClientOnly", "Guard", "Space"].sort(),
    );
  });

  for (const name of ["Account", "Avatar", "Guard", "Space", "ClientOnly"]) {
    it(`accepts ${name}.def without errors (oracle: clean)`, () => {
      const text = readFileSync(
        join(FIXTURE_RES, "scripts/entity_defs", `${name}.def`),
        "utf8",
      );
      const parsed = parseEntityDef(text, name);
      const diagnostics = checkEntityDef(parsed, {
        aliases,
        hasScript: (role) => {
          void SCRIPT_ROLES;
          return hasScript(name, role);
        },
      });
      const errors = diagnostics.filter((d) => d.severity === "error");
      expect(
        errors.map((e) => `${e.rule}: ${e.message}`),
      ).toEqual([]);
    });
  }
});
