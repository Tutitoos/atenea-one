// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
// Pruebas de las reglas de convenciones de `eslint.config.js`: cada una falla (rojo) donde debe y deja pasar (verde)
// el código que la cumple. Una regla rota se ve igual que una que todo el mundo cumple.
import { ESLint } from 'eslint';
import { describe, expect, it } from 'vitest';

const eslint = new ESLint({ cwd: process.cwd() });

async function rules(code: string, filePath = 'app/probe.tsx') {
  const [result] = await eslint.lintText(code, { filePath });
  return result.messages.map(message => message.ruleId);
}

describe('convenciones del panel', () => {
  it('schema.parse falla y safeParse o Date.parse no', async () => {
    expect(await rules('export const a = nameSchema.parse(x);')).toContain('no-restricted-syntax');
    expect(await rules('export const a = nameSchema.safeParse(x);')).toEqual([]);
    expect(await rules('export const a = Date.parse(x) + Number(JSON.parse(y));')).toEqual([]);
  });
});
