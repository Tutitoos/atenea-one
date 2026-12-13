// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider, useQuery } from '@tanstack/react-query';
import { afterEach, expect, it, vi } from 'vitest';
import { axe } from 'vitest-axe';
import { api, ApiError, type Model } from '@atenea-one/api-client';
import { NetworkSettings } from './network-settings';
import { Dns } from './dns';

const network: Model<'Network'> = {
  id: '00000000-0000-4000-8000-000000000002', org_id: '00000000-0000-4000-8000-000000000001',
  name: 'Red sintética', ipv4_cidr: '10.42.0.0/24', ipv6_cidr: 'fd42::/64',
  ipv4_pool: null, root_anchor: 'ab'.repeat(32), root_mode: 'own', has_issuer_cert: false, join_policy: 'cerrada', auto_connect: false,
  issuer_cert_not_after: null,
};
function Settings({ canEdit = true, installed = false, autoConnect = false, refresh = async () => {} }: {
  canEdit?: boolean; installed?: boolean; autoConnect?: boolean; refresh?: () => Promise<unknown>;
}) {
  const detail = useQuery({ queryKey: ['detail'], queryFn: async () => ({ ...network, has_issuer_cert: installed, auto_connect: autoConnect }),
    initialData: { ...network, has_issuer_cert: installed, auto_connect: autoConnect } });
  const devices = useQuery({ queryKey: ['devices'], queryFn: async (): Promise<Model<'Device'>[]> => [], initialData: [] });
  const routes = useQuery({ queryKey: ['routes'], queryFn: async (): Promise<Model<'Route'>[]> => [], initialData: [] });
  return <NetworkSettings net={network.id} network={detail} devices={devices} routes={routes}
    role={canEdit ? 'admin' : 'member'} canEdit={canEdit} elapsed={0} refresh={refresh}/>;
}
function wrap(node: React.ReactNode) {
  return render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    {node}
  </QueryClientProvider>);
}
afterEach(() => vi.restoreAllMocks());
const preview = { approved: 5, pairs_total: 9, pairs_new: 7, exceptions_kept: 1, manual_approved: 4, fits: { ok: true }, applied: false };
function mockGet(connect: object = preview) {
  vi.spyOn(api, 'GET').mockImplementation((async (path: string) => ({ data: path.endsWith('/dns') ?
    { servers: ['10.42.0.53'], domains: ['servicios.example.test'] } : path.endsWith('/connect-approved') ? connect :
    { code: 'ATENEA1-SINTETICO', root_anchor_fingerprint: 'aaaa-bbbb', join_policy: 'cerrada' }, response: new Response() })) as never);
}
it('confirma conectar a los aprobados con el número que vio y vuelve a pedir la vista previa', async () => {
  mockGet(); const post = vi.spyOn(api, 'POST').mockResolvedValue({ data: { ...preview, applied: true }, response: new Response() });
  const user = userEvent.setup(); wrap(<Settings/>);
  expect(await screen.findByText(/Conexiones nuevas: 7 de 9\. Exclusiones que se conservan: 1\./)).toBeVisible();
  expect(screen.getByText(/4 se aprobaron con el ajuste desactivado/)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Conectar todos los aprobados' }));
  expect(post).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Conectar' }));
  await waitFor(() => expect(post).toHaveBeenCalledWith('/api/v1/networks/{net}/connect-approved', {
    params: { path: { net: network.id } }, body: { approved: 5 },
  }));
});
it('tras un rechazo por vista previa obsoleta vuelve a pedir la vista previa', async () => {
  mockGet();
  vi.spyOn(api, 'POST').mockRejectedValue(new ApiError(409, { error: { code: 'stale_preview', message: 'La vista previa cambió.' } }));
  const user = userEvent.setup(); wrap(<Settings/>);
  await user.click(await screen.findByRole('button', { name: 'Conectar todos los aprobados' }));
  await user.click(screen.getByRole('button', { name: 'Conectar' }));
  const previews = () => (vi.mocked(api.GET).mock.calls as unknown as string[][]).filter(([path]) => path.endsWith('/connect-approved')).length;
  await waitFor(() => expect(previews()).toBe(2));
});
it('no ofrece conectar si la red no cabe y nombra el dispositivo', async () => {
  const device = '00000000-0000-4000-8000-0000000000aa';
  mockGet({ ...preview, fits: { ok: false, code: 'config_v3_required', device_id: device } });
  wrap(<Settings/>);
  expect(await screen.findByRole('alert')).toHaveTextContent(/no admiten tantas conexiones/);
  expect(screen.getByText(device)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Conectar todos los aprobados' })).not.toBeInTheDocument();
});
const autoConnectLabel = 'Conectar automáticamente los dispositivos aprobados';
it.each([false, true])('guarda el ajuste de conexiones automáticas solo al pulsar guardar (inicial: %s)', async initial => {
  mockGet();
  const patch = vi.spyOn(api, 'PATCH').mockResolvedValue({ data: { ...network, auto_connect: !initial }, response: new Response() });
  const user = userEvent.setup();
  wrap(<Settings autoConnect={initial}/>);
  const toggle = screen.getByRole('checkbox', { name: autoConnectLabel });
  expect((toggle as HTMLInputElement).checked).toBe(initial);
  expect(toggle).toHaveAccessibleDescription(/no cambia las conexiones existentes/);
  await user.click(toggle);
  expect(patch).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Guardar conexiones automáticas' }));
  await waitFor(() => expect(patch).toHaveBeenCalledWith('/api/v1/networks/{net}', {
    params: { path: { net: network.id } }, body: { auto_connect: !initial },
  }));
  expect(await screen.findByText('Acción completada.')).toBeVisible();
});
it('mantiene la casilla marcada mientras se refresca tras guardar', async () => {
  mockGet();
  vi.spyOn(api, 'PATCH').mockResolvedValue({ data: { ...network, auto_connect: true }, response: new Response() });
  let finish = () => {};
  const refresh = vi.fn(() => new Promise<void>(resolve => { finish = resolve; }));
  const user = userEvent.setup();
  wrap(<Settings refresh={refresh}/>);
  await user.click(screen.getByRole('checkbox', { name: autoConnectLabel }));
  await user.click(screen.getByRole('button', { name: 'Guardar conexiones automáticas' }));
  await waitFor(() => expect(refresh).toHaveBeenCalled());
  expect(screen.getByRole('checkbox', { name: autoConnectLabel })).toBeChecked();
  finish();
});
it('mantiene el cambio sin guardar y muestra el error si el servidor rechaza la actualización', async () => {
  mockGet();
  vi.spyOn(api, 'PATCH').mockRejectedValue(new Error('Servidor no disponible.'));
  const user = userEvent.setup();
  wrap(<Settings/>);
  await user.click(screen.getByRole('checkbox', { name: autoConnectLabel }));
  await user.click(screen.getByRole('button', { name: 'Guardar conexiones automáticas' }));
  expect(await screen.findByText('Servidor no disponible.')).toBeVisible();
  expect(screen.getByRole('checkbox', { name: autoConnectLabel })).toBeChecked();
});
it('valida cada valor antes de enviarlo y guarda al añadir', async () => {
  mockGet(); const put = vi.spyOn(api, 'PUT').mockResolvedValue({ response: new Response(null, { status: 204 }) });
  const user = userEvent.setup(); wrap(<Dns net="red" canEdit/>);
  const servers = await screen.findByLabelText('Añadir servidor DNS');
  const domains = screen.getByLabelText('Añadir dominio');
  await user.type(servers, 'no-es-ip'); await user.click(screen.getByRole('button', { name: 'Añadir servidor' }));
  expect(servers).toHaveAttribute('aria-invalid', 'true');
  expect(servers).toHaveAccessibleDescription(/dirección IP válida/);
  await user.type(domains, 'INVALIDO.'); await user.click(screen.getByRole('button', { name: 'Añadir dominio' }));
  expect(domains).toHaveAttribute('aria-invalid', 'true');
  expect(put).not.toHaveBeenCalled();
  await user.clear(domains); await user.type(domains, 'otro.example.test');
  await user.click(screen.getByRole('button', { name: 'Añadir dominio' }));
  expect(await screen.findByText('DNS actualizado.')).toBeVisible();
  expect(put).toHaveBeenCalledWith('/api/v1/networks/{net}/dns', {
    params: { path: { net: 'red' } }, body: { servers: ['10.42.0.53'], domains: ['servicios.example.test', 'otro.example.test'] },
  });
});
it('quitar un servidor envía la lista sin él', async () => {
  mockGet(); const put = vi.spyOn(api, 'PUT').mockResolvedValue({ response: new Response(null, { status: 204 }) });
  const user = userEvent.setup(); wrap(<Dns net="red" canEdit/>);
  await user.click(await screen.findByRole('button', { name: 'Quitar 10.42.0.53' }));
  await waitFor(() => expect(put).toHaveBeenCalledWith('/api/v1/networks/{net}/dns', {
    params: { path: { net: 'red' } }, body: { servers: [], domains: ['servicios.example.test'] },
  }));
});
it('muestra errores del servidor DNS sin anunciar éxito', async () => {
  mockGet(); vi.spyOn(api, 'PUT').mockRejectedValue(new Error('Servidor DNS fuera de alcance.'));
  const user = userEvent.setup(); wrap(<Dns net="red" canEdit/>);
  await user.type(await screen.findByLabelText('Añadir servidor DNS'), '10.42.0.54');
  await user.click(screen.getByRole('button', { name: 'Añadir servidor' }));
  expect(await screen.findByText('Servidor DNS fuera de alcance.')).toBeVisible();
  expect(screen.queryByText('DNS actualizado.')).not.toBeInTheDocument();
});
it('mientras se guarda un cambio de DNS no se puede enviar otro que parta de la lista vieja', async () => {
  mockGet(); let finish!: () => void; // el `lib` del panel no incluye Promise.withResolvers
  const put = vi.spyOn(api, 'PUT').mockImplementation(() => new Promise(resolve => { finish = () => resolve({ response: new Response(null, { status: 204 }) } as never); }));
  const user = userEvent.setup(); wrap(<Dns net="red" canEdit/>);
  await user.click(await screen.findByRole('button', { name: 'Quitar 10.42.0.53' }));
  await waitFor(() => expect(put).toHaveBeenCalledOnce());
  expect(screen.getByRole('button', { name: 'Quitar servicios.example.test' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Añadir dominio' })).toBeDisabled();
  await user.type(screen.getByLabelText('Añadir dominio'), 'otro.example.test');
  await user.click(screen.getByRole('button', { name: 'Añadir dominio' }));
  expect(put).toHaveBeenCalledOnce();
  finish();
  expect(await screen.findByText('DNS actualizado.')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Añadir dominio' })).toBeEnabled();
});
it('copiar avisa del fallo también cuando el navegador no ofrece portapapeles', async () => {
  mockGet(); const user = userEvent.setup(); wrap(<Settings/>);
  const original = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
  Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true });
  try {
    await user.click(await screen.findByRole('button', { name: 'Copiar ancla de la raíz' }));
    expect(await screen.findByText('No se pudo copiar.')).toBeVisible();
  } finally {
    if (original) Object.defineProperty(navigator, 'clipboard', original); else Reflect.deleteProperty(navigator, 'clipboard');
  }
});
it.each([false, true])('sube o reemplaza el certificado público (instalado: %s)', async installed => {
  mockGet(); const put = vi.spyOn(api, 'PUT').mockResolvedValue({ response: new Response(null, { status: 204 }) });
  const refresh = vi.fn(async () => {}); const user = userEvent.setup(); wrap(<Settings installed={installed} refresh={refresh}/>);
  await user.click(screen.getByRole('button', { name: installed ? 'Reemplazar certificado' : 'Subir certificado' }));
  await user.click(screen.getByRole('button', { name: 'Subir issuer.cert' }));
  const input = screen.getByLabelText('Certificado público');
  expect(input).toHaveAttribute('aria-invalid', 'true'); expect(put).not.toHaveBeenCalled();
  const file = new File([new Uint8Array(178)], 'issuer.cert', { type: 'application/octet-stream' });
  await user.upload(input, file);
  await user.click(screen.getByRole('button', { name: 'Subir issuer.cert' }));
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce());
  expect(await screen.findByText('Certificado instalado.')).toBeVisible();
  expect(put).toHaveBeenCalledWith('/api/v1/networks/{net}/issuer-cert', expect.objectContaining({
    headers: { 'Content-Type': 'application/octet-stream' }, bodySerializer: expect.any(Function),
  }));
});
it.each([
  [false, /--serial 1 --valid-days 30/],
  [true, /--serial <serial vigente \+ 1> --valid-days 90/],
])('el ejemplo de emisión no sugiere un serial fijo al renovar (instalado: %s)', async (installed, expected) => {
  mockGet(); const user = userEvent.setup(); wrap(<Settings installed={installed}/>);
  await user.click(screen.getByRole('button', { name: installed ? 'Reemplazar certificado' : 'Subir certificado' }));
  expect(screen.getByText(expected, { selector: 'pre' })).toBeInTheDocument();
  const rule = screen.queryByText(/El serial debe ser mayor que el del certificado instalado/);
  if (installed) expect(rule).toBeInTheDocument(); else expect(rule).not.toBeInTheDocument();
});
it('explica el rechazo de un serial menor sin anunciar éxito', async () => {
  mockGet();
  vi.spyOn(api, 'PUT').mockRejectedValue(new ApiError(409, { error: { code: 'serial_rollback', message: 'serial_rollback' } }));
  const refresh = vi.fn(async () => {}); const user = userEvent.setup(); wrap(<Settings installed refresh={refresh}/>);
  await user.click(screen.getByRole('button', { name: 'Reemplazar certificado' }));
  await user.upload(screen.getByLabelText('Certificado público'), new File([new Uint8Array(178)], 'issuer.cert'));
  await user.click(screen.getByRole('button', { name: 'Subir issuer.cert' }));
  expect(await screen.findByText(/serial menor que el del certificado instalado/)).toBeVisible();
  expect(screen.queryByText('Certificado instalado.')).not.toBeInTheDocument();
  expect(screen.queryByText('serial_rollback')).not.toBeInTheDocument();
  expect(refresh).not.toHaveBeenCalled();
});
it('exige escribir el nombre para borrar y conserva errores del servidor', async () => {
  mockGet(); const remove = vi.spyOn(api, 'DELETE').mockRejectedValue(new Error('No se pudo eliminar.'));
  const user = userEvent.setup(); wrap(<Settings/>);
  await user.click(screen.getByRole('button', { name: 'Eliminar red' }));
  await user.click(screen.getByRole('button', { name: 'Eliminar definitivamente' }));
  expect(remove).not.toHaveBeenCalled();
  await user.type(screen.getByLabelText(`Escribe «${network.name}» para confirmar`), network.name);
  await user.click(screen.getByRole('button', { name: 'Eliminar definitivamente' }));
  expect(await screen.findByText('No se pudo eliminar.')).toBeVisible();
  expect(remove).toHaveBeenCalledWith('/api/v1/networks/{net}', { params: { path: { net: network.id } } });
});
it('member tiene solo lectura, sin acciones administrativas, y la página es accesible', async () => {
  mockGet(); const { container } = wrap(<Settings canEdit={false}/>);
  expect(await screen.findByText('servicios.example.test')).toBeVisible();
  expect(screen.getByText(network.root_anchor)).toBeVisible();
  expect(screen.getByText(/Pide la huella de la raíz/)).toBeVisible();
  expect(screen.getByText('Desactivadas')).toBeVisible();
  expect(screen.queryByRole('checkbox', { name: 'Conectar automáticamente los dispositivos aprobados' })).not.toBeInTheDocument();
  expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /Añadir|Quitar|Subir certificado|Reemplazar certificado|Eliminar red/ })).not.toBeInTheDocument();
  expect(api.GET).toHaveBeenCalledTimes(1);
  expect((await axe(container, { rules: { region: { enabled: false }, 'color-contrast': { enabled: false } } })).violations).toEqual([]);
});
