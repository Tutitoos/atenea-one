// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
// Vista «Inactivos»: aprobados sin informe o con informe de más de 300 s (openspec: dispositivos-inactivos).
import { render, screen, within } from '@testing-library/react';
import type { UseQueryResult } from '@tanstack/react-query';
import { afterEach, expect, it, vi } from 'vitest';
import { api, type Model } from '@atenea-one/api-client';
import { device } from './device.fixture';
import { INACTIVE_AFTER_SECS, inactive } from './domain';
import { Inactive } from './observability';
import { sections } from './sections';

type Report = NonNullable<Model<'Device'>['report']>;
const report = (age_secs: number): Report => ({ reported_at: '2026-01-01T00:00:00Z', age_secs, nat_mapping: null, paths: [], forwarding_ok: null, dns: null, routes: null });
const make = (name: string, status: Model<'Device'>['status'], age: number | null): Model<'Device'> =>
  ({ ...device, id: name, device_id: name, name, status, report: age === null ? null : report(age) });
const names = (rows: { device: Model<'Device'>; age: number | null }[]) => rows.map(row => [row.device.name, row.age]);
afterEach(() => vi.restoreAllMocks());

it('el umbral es exacto: 300 s no es inactivo y 301 sí', () => {
  expect(INACTIVE_AFTER_SECS).toBe(300);
  expect(names(inactive([make('en-umbral', 'approved', 300), make('pasado', 'approved', 301)]))).toEqual([['pasado', 301]]);
});

it('la antigüedad suma el reloj del panel, así que un informe de 290 s pasa a inactivo sin recargar', () => {
  const devices = [make('envejeciendo', 'approved', 290)];
  expect(inactive(devices, 0)).toEqual([]);
  expect(names(inactive(devices, 20))).toEqual([['envejeciendo', 310]]);
});

it('excluye pendientes y revocados, tengan o no informe', () => {
  const devices = [make('pendiente', 'pending', null), make('revocado', 'revoked', null), make('revocado-viejo', 'revoked', 900)];
  expect(inactive(devices)).toEqual([]);
});

it('ordena primero los sin informe y después de mayor a menor antigüedad', () => {
  const devices = [make('a-400', 'approved', 400), make('b-900', 'approved', 900), make('c-sin', 'approved', null), make('d-sin', 'approved', null)];
  expect(names(inactive(devices))).toEqual([['c-sin', null], ['d-sin', null], ['b-900', 900], ['a-400', 400]]);
});

it('la vista pinta «Sin informe» y los segundos, y avisa de que es lo que declara el agente', () => {
  render(<Inactive elapsed={1} devices={[make('sin-informe', 'approved', null), make('viejo', 'approved', 400)]}/>);
  const items = within(screen.getByRole('list')).getAllByRole('listitem').map(item => item.textContent);
  expect(items).toEqual(['sin-informeSin informe', 'viejoÚltimo informe hace 401 s']);
  expect(screen.getByText(/no una comprobación de que el equipo esté caído/)).toBeVisible();
});

it('sin inactivos dice que todos han informado', () => {
  render(<Inactive elapsed={0} devices={[make('al-dia', 'approved', 10)]}/>);
  expect(screen.getByText('Todos los dispositivos aprobados han informado.')).toBeVisible();
  expect(screen.queryByRole('list')).not.toBeInTheDocument();
});

it('sin dispositivos aprobados no dice que todos han informado', () => {
  render(<Inactive elapsed={0} devices={[make('pendiente', 'pending', null)]}/>);
  expect(screen.getByText('No hay dispositivos aprobados.')).toBeVisible();
});

it('está registrada en Observabilidad, detrás de Relays, y no lanza peticiones propias', () => {
  const ids = sections.filter(section => section.group === 'Observabilidad').map(section => section.id);
  expect(ids).toContain('Inactivos');
  expect(ids.indexOf('Inactivos')).toBe(ids.indexOf('Relays') + 1);
  const get = vi.spyOn(api, 'GET');
  const Section = sections.find(section => section.id === 'Inactivos')!.Component;
  const devices = { data: [make('sin-informe', 'approved', null)], isPending: false, isError: false, error: null, dataUpdatedAt: 1, isFetching: false } as unknown as UseQueryResult<Model<'Device'>[]>;
  const props = { net: 'red', devices, network: {} as never, routes: {} as never, role: 'admin' as const, canEdit: true, elapsed: 0, refresh: async () => {} };
  render(<Section {...props}/>);
  expect(screen.getByText('sin-informe')).toBeVisible();
  expect(get).not.toHaveBeenCalled();
});
