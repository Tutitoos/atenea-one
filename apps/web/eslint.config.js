// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import js from '@eslint/js';
import ts from 'typescript-eslint';
import a11y from 'eslint-plugin-jsx-a11y';

const browserGlobals = Object.fromEntries(
  ['window', 'document', 'navigator', 'localStorage', 'fetch', 'WebSocket', 'URL', 'Request', 'Response', 'setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'File', 'FormData', 'console'].map((name) => [name, 'readonly']),
);

const zodParse = {
  selector: "CallExpression[callee.property.name='parse']:not([callee.object.name=/^(JSON|Date)$/])",
  message: 'Usa `safeParse` y lanza `issues[0].message`, como app/rename.tsx. `parse` lanza un ZodError cuyo mensaje es JSON, y `ActionForm`/`RunButton` muestran `error.message` tal cual.',
};
const pageTitle = {
  selector: "JSXOpeningElement[name.name='h1']",
  message: 'El título de página es `<PageHeader title>` (app/ui.tsx), que renderiza el h1.',
};
const rawForm = {
  selector: "JSXOpeningElement[name.name='form']",
  message: 'Los formularios usan `<ActionForm>` (app/ui.tsx, @tanstack/react-form; docs/architecture/dependencies.md). Ejemplo: app/service-tokens.tsx.',
};
const statusInline = {
  selector: "ConditionalExpression[test.type='MemberExpression'][test.property.name='isPending'][consequent.type='JSXElement']",
  message: 'El estado de carga y de error de una consulta es `<Status query>` (app/ui.tsx), no un ternario con `isPending` en línea. Ejemplo: app/overview.tsx.',
};

export default [
  { ignores: ['build/**', '.react-router/**', '**/schema.d.ts'] },
  js.configs.recommended,
  ...ts.configs.recommended,
  { files: ['**/*.{ts,tsx}'], languageOptions: { globals: browserGlobals } },
  { files: ['**/*.tsx'], plugins: { 'jsx-a11y': a11y }, rules: a11y.flatConfigs.recommended.rules },
  { files: ['scripts/*.mjs'], languageOptions: { globals: { process: 'readonly' } } },
  // Convenciones del panel. Las llamadas a la API pasan por `@atenea-one/api-client` (CSRF, errores y 401 en un solo sitio).
  {
    files: ['app/**/*.{ts,tsx}'],
    // accounts.tsx: sin sesión no hay CSRF y esas rutas no pasan por el cliente (ver su comentario).
    ignores: ['app/**/*.test.{ts,tsx}', 'app/accounts.tsx'],
    rules: {
      'no-restricted-globals': ['error', { name: 'fetch', message: 'Usa el cliente de @atenea-one/api-client en lugar de fetch directo.' }],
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
  // Convention: ver el mensaje de cada selector. Las infracciones previas están en `eslint-suppressions.json`: solo puede
  // encogerse. Tras migrar un fichero, ESLint falla hasta que se ejecuta `pnpm exec eslint . --prune-suppressions`.
  // Con varias reglas sobre los mismos ficheros, las opciones del último bloque que coincide sustituyen a las anteriores:
  // por eso cada bloque repite la lista de selectores que le toca.
  {
    files: ['app/**/*.{ts,tsx}'],
    ignores: ['app/**/*.test.{ts,tsx}', 'app/domain.ts', 'app/ui.tsx', 'app/panel.tsx', 'app/root.tsx'],
    rules: { 'no-restricted-syntax': ['error', zodParse, pageTitle, rawForm, statusInline] },
  },
  // `ui.tsx` define `PageHeader` y `ActionForm`.
  {
    files: ['app/ui.tsx'],
    rules: { 'no-restricted-syntax': ['error', zodParse] },
  },
  // `panel.tsx` (acceso y sin sesión) y `root.tsx` (carga) son pantallas fuera del shell: sin `PageHeader`.
  {
    files: ['app/panel.tsx', 'app/root.tsx'],
    rules: { 'no-restricted-syntax': ['error', zodParse, rawForm, statusInline] },
  },
  // `domain.ts` es lógica pura (validación y modelos): sin React ni router, para poder probarla sin DOM.
  {
    files: ['app/domain.ts'],
    rules: {
      'no-restricted-imports': ['error', { patterns: [{ group: ['react', 'react-dom', 'react-dom/*', 'react-router', 'react-router/*', '@react-router/*', 'radix-ui', 'motion', 'recharts'], message: 'domain.ts debe seguir libre de UI.' }] }],
    },
  },
];
