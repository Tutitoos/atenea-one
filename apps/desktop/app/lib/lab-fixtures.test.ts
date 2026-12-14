// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { network } from './networks';
import { reply } from './status';

// La salida del núcleo móvil (Rust) debe cumplir los mismos esquemas que la del agente de escritorio. Los datos
// salen del laboratorio: `tests/network-lab/run-e2e.sh e2e-mobile.sh > log` y `ATENEA_ONE_E2E_LOG=log pnpm test`.
const log = process.env.ATENEA_ONE_E2E_LOG;
const fixture = (name: string): unknown => {
  const line = readFileSync(log ?? '', 'utf8').split('\n').find((l) => l.startsWith(`FIXTURE ${name} `));
  if (!line) throw new Error(`falta FIXTURE ${name} en el registro`);
  return JSON.parse(line.slice(`FIXTURE ${name} `.length));
};

describe.skipIf(!log)('salida del núcleo móvil', () => {
  it('network_list cumple el esquema de red, detenida y conectada', () => {
    for (const name of ['list-pending', 'list-running']) {
      const list = network.array().parse(fixture(name));
      expect(list).toHaveLength(1);
    }
    expect(network.array().parse(fixture('list-running'))[0]?.state).toBe('conectada');
  });

  it('network_status cumple el esquema de respuesta del agente con su salud', () => {
    const parsed = reply.parse(fixture('status'));
    expect(parsed.health.level).toBe('ok');
    expect(parsed.status.peers.length).toBeGreaterThan(0);
  });
});
