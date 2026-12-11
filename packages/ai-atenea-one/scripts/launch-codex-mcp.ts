// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { join } from "node:path";

const target = process.argv[2];
if (!target) {
  console.error("Falta el servidor MCP de destino.");
  process.exit(64);
}

// Codex materializa los plugins locales sin los enlaces de node_modules de pnpm: reinstalar si falta el SDK.
const sdkEntry = join(process.cwd(), "node_modules", "@modelcontextprotocol", "sdk", "dist", "esm", "server", "mcp.js");

if (!existsSync(sdkEntry)) {
  // Solo instalación reproducible: el lockfile junto al plugin fija las versiones y no se ejecutan scripts de ciclo de vida.
  const plan: [string, string[]] | undefined = existsSync(join(process.cwd(), "pnpm-lock.yaml"))
    ? ["pnpm", ["install", "--prod", "--frozen-lockfile", "--ignore-scripts"]]
    : existsSync(join(process.cwd(), "package-lock.json"))
      ? ["npm", ["ci", "--omit=dev", "--ignore-scripts"]]
      : undefined;
  if (plan === undefined) {
    console.error(
      "Faltan node_modules y un lockfile junto al plugin: no se instalan dependencias sin uno. Ejecuta `pnpm install --frozen-lockfile` en el monorepo o incluye pnpm-lock.yaml o package-lock.json con el plugin.",
    );
    process.exit(1);
  }
  const [command, args] = plan;
  const install = spawnSync(command, args, { cwd: process.cwd() });
  if (install.error !== undefined) {
    console.error(`No se pudo ejecutar ${command} para instalar las dependencias del MCP.`);
    process.exit(1);
  }
  // stdout del MCP está reservado a JSON-RPC: la salida de la instalación va a stderr.
  if (install.stdout) process.stderr.write(install.stdout);
  if (install.stderr) process.stderr.write(install.stderr);
  if (install.status !== 0 || !existsSync(sdkEntry)) {
    console.error("No se pudieron preparar las dependencias del MCP para Codex.");
    process.exit(install.status || 1);
  }
}

// process.execPath: el hijo usa exactamente el runtime que lanzó este script.
const child = spawn(process.execPath, [target], { cwd: process.cwd(), stdio: "inherit" });
const [code] = (await once(child, "close")) as [number | null];
process.exit(code ?? 0);
