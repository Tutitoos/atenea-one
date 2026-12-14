// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const launcher = fileURLToPath(new URL("../scripts/launch-codex-mcp.ts", import.meta.url));

describe("launch-codex-mcp", () => {
  it("sin node_modules ni lockfile no instala libremente y falla con un mensaje claro", () => {
    const dir = mkdtempSync(join(tmpdir(), "atenea-one-launch-"));
    writeFileSync(join(dir, "package.json"), "{}");
    const r = spawnSync(process.execPath, [launcher, "mcp/server.ts"], { cwd: dir, encoding: "utf8" });
    expect(r.status).toBe(1);
    expect(r.stdout).toBe("");
    expect(r.stderr).toMatch(/lockfile/);
  });
});
