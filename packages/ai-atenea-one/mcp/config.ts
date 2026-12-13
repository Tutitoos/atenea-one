// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { readFileSync, statSync } from "node:fs";
import { join } from "node:path";

export type Config = { url: string; token: string };

const TOKEN_RE = /^atsvc_[A-Za-z0-9_-]{43}$/;

/** Valores `clave = "valor"` del fichero; el TOML de este fichero no admite nada más. */
function parseToml(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of text.matchAll(/^\s*(\w+)\s*=\s*"([^"\n]*)"\s*(?:#.*)?$/gm)) out[m[1]] = m[2];
  return out;
}

const URL_ERROR = "La URL del control plane debe ser http(s)://host[:puerto].";

/** Solo un origen: http(s), sin ruta, query, fragmento ni credenciales. `new URL` no admite un regex sin anclar. */
function urlOrigin(raw: string | undefined): string {
  let u: URL;
  try {
    u = new URL(raw ?? "");
  } catch {
    throw new Error(URL_ERROR);
  }
  if (!/^https?:$/.test(u.protocol) || u.pathname !== "/" || /[?#]/.test(raw ?? "") || u.username || u.password) throw new Error(URL_ERROR);
  return u.origin;
}

/** `ATENEA_ONE_<sufijo>` o, si falta, `ATENEA_<sufijo>` con aviso por la salida de error (ADR-042). */
// shortcut: la lectura de ATENEA_<sufijo> se borra en la versión de retirada (renombrar-a-atenea-one, fase 11).
function envVar(env: Record<string, string | undefined>, suffix: string): string | undefined {
  const value = env[`ATENEA_ONE_${suffix}`];
  if (value) return value;
  const old = env[`ATENEA_${suffix}`];
  if (old) process.stderr.write(`aviso: ATENEA_${suffix} está obsoleta y se retirará: usa ATENEA_ONE_${suffix}\n`);
  return old;
}

/** Ninguno de los errores incluye el valor del token. */
export function loadConfig(env: Record<string, string | undefined>, homeDir: string): Config {
  let url = envVar(env, "AI_URL");
  let token = envVar(env, "AI_TOKEN");
  if (!url || !token) {
    const file = join(homeDir, ".config", "ai-atenea-one", "config.toml");
    let st;
    try {
      st = statSync(file);
    } catch {
      throw new Error(`Falta configuración: define ATENEA_ONE_AI_URL y ATENEA_ONE_AI_TOKEN o crea ${file} (modo 0600) con url y token.`);
    }
    if ((st.mode & 0o077) !== 0) throw new Error(`${file} debe tener modo 0600 (chmod 600): contiene el token.`);
    const cfg = parseToml(readFileSync(file, "utf8"));
    url = cfg.url;
    token = cfg.token;
  }
  const origin = urlOrigin(url);
  if (!token || !TOKEN_RE.test(token)) throw new Error("El token de servicio debe tener la forma atsvc_<43 caracteres base64url>.");
  return { url: origin, token };
}
