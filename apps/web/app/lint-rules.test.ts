// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { ESLint } from 'eslint';
import { expect, it } from 'vitest';

// Reglas de convención del panel, probadas con la configuración real: una regla rota se vería igual que una que todos cumplen.
const lint = async (code: string, filePath: string) => {
  const [result] = await new ESLint({ cwd: process.cwd() }).lintText(code, { filePath });
  return result.messages.filter((message) => message.ruleId === 'no-restricted-syntax');
};

const tsx = (body: string) => `import { useQuery } from '@tanstack/react-query';\nexport function X() { const q = useQuery({ queryKey: ['k'] }); return ${body}; }\n`;

it('rechaza el estado de carga en línea con un ternario sobre isPending', async () => {
  const messages = await lint(tsx('q.isPending ? <p>Cargando</p> : <p>Listo</p>'), 'app/probe.tsx');
  expect(messages).toHaveLength(1);
  expect(messages[0].message).toContain('<Status');
});

it('permite un ternario con isPending que no pinta un bloque, y ui.tsx, donde vive Status', async () => {
  expect(await lint(tsx("<p>{q.isPending ? 'Consultando' : 'Listo'}</p>"), 'app/probe.tsx')).toHaveLength(0);
  expect(await lint(tsx('q.isPending ? <p>Cargando</p> : <p>Listo</p>'), 'app/ui.tsx')).toHaveLength(0);
});

it('una excepción de la línea base que ya no incumple falla', async () => {
  const code = tsx('<p>{/* eslint-disable-next-line no-restricted-syntax -- base */}{q.data}</p>');
  const [result] = await new ESLint({ cwd: process.cwd() }).lintText(code, { filePath: 'app/probe.tsx' });
  expect(result.messages.some((message) => /unused eslint-disable/i.test(message.message))).toBe(true);
});
