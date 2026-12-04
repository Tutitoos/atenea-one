// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import js from '@eslint/js';
import ts from 'typescript-eslint';
import a11y from 'eslint-plugin-jsx-a11y';

const browserGlobals = Object.fromEntries(
  ['window', 'document', 'navigator', 'localStorage', 'fetch', 'WebSocket', 'URL', 'Request', 'Response', 'setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'File', 'FormData', 'console'].map((name) => [name, 'readonly']),
);

export default [
  { ignores: ['build/**', '.react-router/**', '**/schema.d.ts'] },
  js.configs.recommended,
  ...ts.configs.recommended,
  { files: ['**/*.{ts,tsx}'], languageOptions: { globals: browserGlobals } },
  { files: ['**/*.tsx'], plugins: { 'jsx-a11y': a11y }, rules: a11y.flatConfigs.recommended.rules },
  { files: ['scripts/*.mjs'], languageOptions: { globals: { process: 'readonly' } } },
  // Convenciones del panel. Las llamadas a la API pasan por `@atenea/api-client` (CSRF, errores y 401 en un solo sitio).
  {
    files: ['app/**/*.{ts,tsx}'],
    // accounts.tsx: sin sesión no hay CSRF y esas rutas no pasan por el cliente (ver su comentario).
    ignores: ['app/**/*.test.{ts,tsx}', 'app/accounts.tsx'],
    rules: {
      'no-restricted-globals': ['error', { name: 'fetch', message: 'Usa el cliente de @atenea/api-client en lugar de fetch directo.' }],
    },
  },
  // Ya se cumplen en todo el panel (0 infracciones al activarlas): se fijan para que no se pierdan.
  {
    files: ['app/**/*.{ts,tsx}'],
    rules: {
      '@typescript-eslint/consistent-type-imports': 'error',
      'no-console': 'error',
    },
  },
  // El estado de carga y de error de una consulta lo pinta `<Status query={…}/>` (app/ui.tsx), no un ternario con
  // `isPending` en línea. Convención: AGENTS.md. Línea base: los dos sitios de join-network.tsx, con su
  // `eslint-disable-next-line`; `reportUnusedDisableDirectives` falla cuando uno ya no incumple (solo encoge).
  {
    files: ['app/**/*.{ts,tsx}'],
    ignores: ['app/ui.tsx', 'app/**/*.test.{ts,tsx}'],
    linterOptions: { reportUnusedDisableDirectives: 'error' },
    rules: {
      'no-restricted-syntax': ['error', {
        selector: "ConditionalExpression[test.type='MemberExpression'][test.property.name='isPending'][consequent.type='JSXElement']",
        message: 'Usa <Status query={…}/> de ui.tsx para el estado de carga y de error. Convención: AGENTS.md.',
      }],
    },
  },
  // `domain.ts` es lógica pura (validación y modelos): sin React ni router, para poder probarla sin DOM.
  {
    files: ['app/domain.ts'],
    rules: {
      'no-restricted-imports': ['error', { patterns: [{ group: ['react', 'react-dom', 'react-dom/*', 'react-router', 'react-router/*', '@react-router/*', 'radix-ui', 'motion', 'recharts'], message: 'domain.ts debe seguir libre de UI.' }] }],
    },
  },
];
