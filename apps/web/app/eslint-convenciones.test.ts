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

  it('h1 a mano falla en una pantalla y no en ui.tsx, panel.tsx ni root.tsx', async () => {
    const h1 = 'export const A = () => <h1>Hola</h1>;';
    expect(await rules(h1)).toContain('no-restricted-syntax');
    expect(await rules('export const A = () => <PageHeader title="Hola"/>;')).toEqual([]);
    for (const exempt of ['app/ui.tsx', 'app/panel.tsx', 'app/root.tsx']) expect(await rules(h1, exempt)).toEqual([]);
  });

  it('<form> a mano falla en una pantalla y ActionForm o ui.tsx no', async () => {
    const form = 'export const A = () => <form onSubmit={go}><input/></form>;';
    expect(await rules(form)).toContain('no-restricted-syntax');
    expect(await rules('export const A = () => <ActionForm fields={[]} submit={go}/>;')).toEqual([]);
    expect(await rules(form, 'app/ui.tsx')).toEqual([]);
    expect(await rules(form, 'app/panel.tsx')).toContain('no-restricted-syntax');
  });

  it('un ternario con isPending que pinta un bloque falla; Status, un texto o ui.tsx no', async () => {
    const q = (body: string) => `export const A = () => ${body};`;
    expect(await rules(q('q.isPending ? <p>Cargando</p> : <p>Listo</p>'))).toContain('no-restricted-syntax');
    expect(await rules(q('<Status query={q}/>'))).toEqual([]);
    expect(await rules(q("<p>{q.isPending ? 'Consultando' : 'Listo'}</p>"))).toEqual([]);
    expect(await rules(q('q.isPending ? <p>Cargando</p> : <p>Listo</p>'), 'app/ui.tsx')).toEqual([]);
  });
});
