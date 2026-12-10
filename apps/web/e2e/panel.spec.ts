// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { execFileSync } from 'node:child_process';
import { expect, test, type Locator, type Page } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

// Flujo completo (PLAN.md, fase 6): login → crear red → incorporar dos agentes Linux → transferencia →
// bloqueo UDP → relay TLS → revocación. Los pasos de laboratorio los ejecuta tests/e2e-panel/lab.sh.
const LAB = `${process.env.LAB_ROOT ?? '/src'}/tests/e2e-panel/lab.sh`;
const lab = (...args: string[]) =>
  execFileSync('bash', [LAB, ...args], { encoding: 'utf8', env: process.env }).trim();
const labOk = (...args: string[]) => {
  try { lab(...args); return true; } catch { return false; }
};

const row = (page: Page, name: string): Locator => page.getByRole('row').filter({
  has: page.getByRole('button', { name: `Ver detalle de ${name}`, exact: true }),
});
const detail = (page: Page, name: string) => page.getByRole('region', { name: `Detalle de ${name}`, exact: true });

async function open(page: Page, view: string) {
  await page.getByRole('navigation', { name: 'Secciones de red' }).getByRole('link', {
    name: view === 'Dispositivos' ? /^Dispositivos/ : view, exact: view !== 'Dispositivos',
  }).click();
}

async function dismiss(page: Page) {
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toHaveCount(0);
}

async function axeClean(page: Page, label: string) {
  const result = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa']).analyze();
  const bad = result.violations.map(v => `${v.id}: ${v.nodes.length} nodos`);
  expect(bad, `accesibilidad en ${label}`).toEqual([]);
}

test('administrar dos agentes desde el panel: P2P, relay UDP, relay TLS y revocación', async ({ page }) => {
  // --- Inicio de sesión OIDC real (Dex)
  await page.goto('/');
  await expect(page.getByRole('link', { name: 'Iniciar sesión con OIDC' })).toBeVisible();
  await axeClean(page, 'login');
  await page.getByRole('link', { name: 'Iniciar sesión con OIDC' }).click();
  await page.locator('input[name="login"]').fill('admin@example.test');
  await page.locator('input[name="password"]').fill('password');
  await page.locator('button[type="submit"]').click();
  await expect(page.getByRole('button', { name: 'Crear organización' })).toBeVisible();

  // --- Organización y red gestionada: el panel solo pide nombre y direcciones; el servidor custodia la raíz (ADR-028)
  await page.getByRole('button', { name: 'Crear organización' }).click();
  await page.getByLabel('Nombre').fill('laboratorio');
  await page.getByRole('dialog').getByRole('button', { name: 'Crear organización' }).click();
  // La organización nueva se abre sola y el diálogo se cierra.
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByRole('combobox', { name: /^Organización/ })).toHaveText(/laboratorio · owner/);
  await page.getByRole('button', { name: 'Crear red' }).click();
  const create = page.getByRole('dialog');
  await create.getByLabel('Nombre').fill('red-lab');
  await create.getByRole('tab', { name: 'Avanzado' }).click();
  await create.getByLabel('Inicio del rango').fill('10.77.0.1');
  await create.getByLabel('Fin del rango').fill('10.77.0.254');
  await page.getByRole('dialog').getByRole('button', { name: 'Crear red' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'red-lab · Resumen' })).toBeVisible();
  const net = new URL(page.url()).searchParams.get('net')!;
  expect(net).toMatch(/^[0-9a-f-]{36}$/);

  // --- Certificado del emisor: en una red gestionada lo firma y renueva el servidor; no hay nada que subir
  await open(page, 'DNS y certificado');
  await expect(page.getByText(/^Este certificado lo firma y renueva el servidor solo/)).toBeVisible();
  await expect(page.getByRole('button', { name: 'Subir certificado' })).toHaveCount(0);
  await axeClean(page, 'certificado gestionado');

  // --- Incorporar dos dispositivos: token único, enrolamiento por CLI, aprobación comparando huellas
  const joins: Record<string, string> = {};
  const fingerprints: Record<string, string> = {};
  for (const n of ['a', 'b']) {
    fingerprints[n] = /fingerprint=(\S+)/.exec(lab('device-init', n))![1];
    await open(page, 'Incorporar');
    await page.getByRole('button', { name: 'Crear token' }).click();
    const join = await page.locator('pre').filter({ hasText: '"root_anchor"' }).innerText();
    joins[n] = JSON.stringify(JSON.parse(join));
    const { url, token } = JSON.parse(join) as { url: string; token: string };
    lab('enroll', n, url, token);
    await page.getByRole('button', { name: /Ya lo guardé/ }).click();
  }
  await open(page, 'Dispositivos');
  await axeClean(page, 'dispositivos');
  for (const n of ['a', 'b']) {
    const r = row(page, `host-${n}`);
    await expect(r).toContainText('Pendiente');
    await page.getByRole('listitem').filter({ has: page.getByRole('heading', { name: `host-${n}`, exact: true }) })
      .getByRole('button', { name: 'Aprobar', exact: true }).click();
    await expect(page.getByRole('dialog')).toContainText(fingerprints[n]);
    await page.getByRole('button', { name: 'Confirmar aprobación' }).click();
    await dismiss(page);
    await expect(row(page, `host-${n}`)).toContainText('Aprobado');
  }

  // --- Política: cualquier tráfico entre dispositivos de la red
  await open(page, 'Políticas');
  await page.getByRole('button', { name: 'Crear política' }).click();
  await page.getByRole('button', { name: 'Revisar política' }).click();
  await page.getByRole('button', { name: 'Confirmar creación' }).click();
  await expect(page.getByRole('dialog').getByRole('status')).toHaveText('Política creada.');
  await dismiss(page);
  await expect(page.getByText('Cualquiera → Cualquiera')).toBeVisible();
  await expect(page.getByText('Cualquiera · Todos los puertos', { exact: true })).toBeVisible();

  // --- Agentes: se configuran con el `join` del panel y informan su estado
  lab('start-agent', 'a', joins.a);
  lab('start-agent', 'b', joins.b);
  await open(page, 'Dispositivos');
  // Sin tráfico no hay handshake: se genera un ping por consulta, como haría un usuario.
  await expect(row(page, 'host-b')).toContainText(/10\.77\.0\.\d+/);
  const ipB = (await row(page, 'host-b').innerText()).match(/10\.77\.0\.\d+/)![0];
  for (const n of ['a', 'b']) {
    await row(page, `host-${n}`).getByRole('button', { name: `Ver detalle de host-${n}` }).click();
  }
  const pathOf = async (n: string) => {
    labOk('ping', 'a', ipB);
    return detail(page, `host-${n}`).innerText();
  };
  await expect.poll(async () => pathOf('a'), { timeout: 180_000, intervals: [3000] }).toMatch(/direct/);
  await expect.poll(async () => pathOf('b'), { timeout: 60_000, intervals: [3000] }).toMatch(/direct/);
  await expect.poll(() => labOk('ping', 'a', ipB), { timeout: 60_000 }).toBe(true);
  expect(lab('transfer', ipB)).toBe('ok');

  // --- Bloqueo del P2P: relay UDP; bloqueo de todo UDP: relay TLS/TCP 443
  lab('block', 'p2p');
  await expect.poll(async () => pathOf('a'), { timeout: 120_000, intervals: [3000] }).toMatch(/relay-udp/);
  expect(lab('transfer', ipB)).toBe('ok');
  lab('block', 'udp');
  await expect.poll(async () => pathOf('a'), { timeout: 120_000, intervals: [3000] }).toMatch(/relay-tls/);
  expect(lab('transfer', ipB)).toBe('ok');

  // --- Vistas derivadas con datos reales
  await open(page, 'Relays');
  await expect(page.getByRole('heading', { level: 3, name: 'lab', exact: true })).toBeVisible();
  await axeClean(page, 'relays');
  await open(page, 'Topología');
  await axeClean(page, 'topología');
  await open(page, 'Auditoría');
  for (const action of ['Dispositivo incorporado', 'Dispositivo aprobado', 'Política creada']) {
    await expect(page.getByText(action).first()).toBeVisible();
  }

  // --- Piel y móvil
  await axeClean(page, 'piel');
  const skin = await page.evaluate(() => ({
    body: getComputedStyle(document.body).fontFamily,
    heading: getComputedStyle(document.querySelector('h1')!).fontFamily,
    radius: getComputedStyle(document.querySelector('button')!).borderRadius,
  }));
  expect(skin.body).toContain('Geist Variable');
  expect(skin.heading).toContain('Geist Mono Variable');
  expect(skin.radius).toBe('0px');
  await page.setViewportSize({ width: 390, height: 800 });
  await open(page, 'Dispositivos');
  await axeClean(page, 'móvil');
  await page.screenshot({ path: '../test-results/movil-dispositivos.png', fullPage: true });
  await page.setViewportSize({ width: 1280, height: 800 });
  lab('block', 'none');

  // --- Revocación: B deja de comunicarse (lease ≤ 60 s + tolerancia 30 s)
  await open(page, 'Dispositivos');
  await row(page, 'host-b').getByRole('button', { name: 'Ver detalle de host-b' }).click();
  await expect(detail(page, 'host-b')).toContainText(fingerprints.b);
  await detail(page, 'host-b').getByRole('button', { name: 'Revocar', exact: true }).click();
  await expect(page.getByRole('dialog')).toHaveAccessibleName('Revocar host-b');
  await page.getByRole('button', { name: 'Confirmar revocación' }).click();
  await dismiss(page);
  await expect(row(page, 'host-b')).toContainText('Revocado');
  const t0 = Date.now();
  await expect.poll(() => labOk('ping', 'a', ipB), { timeout: 150_000, intervals: [2000] }).toBe(false);
  console.log(`revocación efectiva en ${Math.round((Date.now() - t0) / 1000)} s`);
});
