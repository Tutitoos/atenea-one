// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
// Nota privada del administrador en el detalle del dispositivo.
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, expect, it, vi } from 'vitest';
import { api } from '@atenea-one/api-client';
import { Devices } from './devices';
import { device } from './device.fixture';

const base = { accessRole: 'admin' as const, net: 'red', elapsed: 0, refresh: async () => {} };
const path = '/api/v1/networks/{net}/devices/{dev}/note';
afterEach(() => vi.restoreAllMocks());

async function open(props: Partial<React.ComponentProps<typeof Devices>> = {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><Devices {...base} deviceNotes devices={[device]} {...props}/></QueryClientProvider>);
  await userEvent.setup().click(screen.getByRole('button', { name: `Ver detalle de ${device.name}` }));
  return client;
}
const reply = (note: string | null) => ({ data: { device_id: device.id, note, updated_at: note ? '2026-12-04T10:00:00Z' : null }, response: new Response() });

it('un administrador ve la nota, la guarda recortada y la borra con confirmación', async () => {
  let current: string | null = 'Router del almacén';
  const get = vi.spyOn(api, 'GET').mockImplementation((async () => reply(current)) as never);
  const put = vi.spyOn(api, 'PUT').mockImplementation((async (_p: string, init: { body: { note: string } }) => { current = init.body.note; return reply(current); }) as never);
  const del = vi.spyOn(api, 'DELETE').mockImplementation((async () => { current = null; return { response: new Response(null, { status: 204 }) }; }) as never);
  const user = userEvent.setup();
  await open();
  expect(await screen.findByText('Router del almacén')).toBeVisible();
  expect(get).toHaveBeenCalledWith(path, { params: { path: { net: 'red', dev: device.id } } });

  await user.click(screen.getByRole('button', { name: 'Editar nota' }));
  const field = screen.getByRole('textbox', { name: 'Nota' });
  await user.clear(field);
  await user.type(field, '  Ahora en la oficina  ');
  await user.click(screen.getByRole('button', { name: 'Guardar nota' }));
  await waitFor(() => expect(put).toHaveBeenCalledWith(path, { params: { path: { net: 'red', dev: device.id } }, body: { note: 'Ahora en la oficina' } }));
  expect(await screen.findByText('Ahora en la oficina')).toBeVisible();
  await user.keyboard('{Escape}');

  await user.click(screen.getByRole('button', { name: 'Borrar nota' }));
  expect(del).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Confirmar borrado de la nota' }));
  await waitFor(() => expect(del).toHaveBeenCalledOnce());
  expect(await screen.findByText('Sin nota.')).toBeVisible();
});

it('al guardar o borrar la nota se refresca la lista de notas (marca «Con nota» y búsqueda)', async () => {
  let current: string | null = 'Router del almacén';
  vi.spyOn(api, 'GET').mockImplementation((async () => reply(current)) as never);
  vi.spyOn(api, 'PUT').mockImplementation((async (_p: string, init: { body: { note: string } }) => { current = init.body.note; return reply(current); }) as never);
  vi.spyOn(api, 'DELETE').mockImplementation((async () => { current = null; return { response: new Response(null, { status: 204 }) }; }) as never);
  const user = userEvent.setup();
  const client = await open();
  const invalidate = vi.spyOn(client, 'invalidateQueries');
  await screen.findByText('Router del almacén');
  await user.click(screen.getByRole('button', { name: 'Editar nota' }));
  const field = screen.getByRole('textbox', { name: 'Nota' });
  await user.clear(field);
  await user.type(field, 'Otra');
  await user.click(screen.getByRole('button', { name: 'Guardar nota' }));
  await waitFor(() => expect(invalidate).toHaveBeenCalledWith({ queryKey: ['network', 'red', 'device-notes'] }));
  await user.keyboard('{Escape}');
  invalidate.mockClear();
  await user.click(screen.getByRole('button', { name: 'Borrar nota' }));
  await user.click(screen.getByRole('button', { name: 'Confirmar borrado de la nota' }));
  await waitFor(() => expect(invalidate).toHaveBeenCalledWith({ queryKey: ['network', 'red', 'device-notes'] }));
});

it('una nota de más de 500 caracteres no se envía', async () => {
  vi.spyOn(api, 'GET').mockImplementation((async () => reply(null)) as never);
  const put = vi.spyOn(api, 'PUT');
  const user = userEvent.setup();
  await open();
  await user.click(await screen.findByRole('button', { name: 'Añadir nota' }));
  await user.click(screen.getByRole('textbox', { name: 'Nota' }));
  await user.paste('a'.repeat(501));
  await user.click(screen.getByRole('button', { name: 'Guardar nota' }));
  expect(await screen.findByText(/Máximo 500 caracteres/)).toBeVisible();
  expect(put).not.toHaveBeenCalled();
});

it('sin permiso de edición no se consulta ni se muestra la nota', async () => {
  const get = vi.spyOn(api, 'GET');
  await open({ accessRole: 'member' });
  expect(screen.queryByText('Nota del administrador')).not.toBeInTheDocument();
  expect(get).not.toHaveBeenCalled();
});

it('marca los dispositivos con nota y la búsqueda encuentra su texto', async () => {
  const other = { ...device, id: 'otro', name: 'Otro equipo', fingerprint: 'ff', ipv4: '10.0.0.9', ipv6: null };
  const user = userEvent.setup();
  render(<Devices {...base} devices={[device, other]} notes={[{ device_id: device.id, note: 'Router del almacén', updated_at: '2026-12-04T10:00:00Z' }]}/>);
  expect(screen.getAllByText('Con nota')).toHaveLength(1);
  await user.type(screen.getByRole('searchbox'), 'almacén');
  expect(screen.getByRole('button', { name: `Ver detalle de ${device.name}` })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Ver detalle de Otro equipo' })).not.toBeInTheDocument();
});

it('sin notas (un miembro no las recibe) no hay marca ni búsqueda por ellas', async () => {
  const user = userEvent.setup();
  render(<Devices {...base} accessRole='member' devices={[device]}/>);
  expect(screen.queryByText('Con nota')).not.toBeInTheDocument();
  await user.type(screen.getByRole('searchbox'), 'almacén');
  expect(screen.queryByRole('button', { name: `Ver detalle de ${device.name}` })).not.toBeInTheDocument();
});
