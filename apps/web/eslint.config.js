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
  // Convention: validar con `safeParse` y lanzar `issues[0].message` (ejemplo: app/rename.tsx). `schema.parse` lanza un
  // `ZodError` cuyo `.message` es un JSON, y `ActionForm`/`RunButton` muestran `error.message` tal cual.
  // Las infracciones previas están en `eslint-suppressions.json`: solo puede encogerse. Tras migrar un fichero, ESLint
  // falla hasta que se ejecuta `pnpm exec eslint . --prune-suppressions`.
  {
    files: ['app/**/*.{ts,tsx}'],
    ignores: ['app/**/*.test.{ts,tsx}', 'app/domain.ts'],
    rules: {
      'no-restricted-syntax': ['error', {
        selector: "CallExpression[callee.property.name='parse']:not([callee.object.name=/^(JSON|Date)$/])",
        message: 'Usa `safeParse` y lanza `issues[0].message`, como app/rename.tsx. `parse` lanza un ZodError cuyo mensaje es JSON.',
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
