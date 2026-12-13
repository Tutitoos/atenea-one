// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { useEffect, useMemo, useState } from 'react';
import { NavLink, Outlet, useLocation, useMatch, useNavigate } from 'react-router';
import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query';
import { readAgent } from '../lib/agent';
import { ago, levelTone } from '../lib/format';
import { readNetworks, stateText, stateTone } from '../lib/networks';
import { saveSection } from '../lib/section';
import { storageKey } from '../lib/storage-key';
import { groupServers } from '../lib/servers';
import { useShortcuts } from '../lib/shortcuts';
import { ShortcutsHelp } from '../shortcuts-help';
import { useToast } from '../toast';
import type { Agent } from '../lib/live';
import { Dot, Pill } from '../ui';

const NETWORK_KEY = storageKey('atenea-one.network', 'atenea.network');
const link = ({ isActive }: { isActive: boolean }) => `cursor-default whitespace-nowrap px-1.5 py-2.5 text-center font-mono text-[0.6875rem] max-md:flex-1 md:px-2.5 md:py-1.5 md:text-left md:text-sm ${isActive ? 'bg-raise text-accent-200' : ''}`;

export default function Shell() {
  const { pathname } = useLocation();
  useEffect(() => saveSection(pathname), [pathname]);
  // Red cuyo estado se enseña: la guardada si sigue unida, si no la primera. Sin redes unidas no hay estado.
  const [chosen, choose] = useState(() => localStorage.getItem(NETWORK_KEY) ?? '');
  const navigate = useNavigate();
  const device = useMatch('/devices/:id');
  const selectNetwork = (id: string) => {
    localStorage.setItem(NETWORK_KEY, id);
    choose(id);
    // Un dispositivo concreto es de una red: en otra daría un falso «ya no está en la configuración».
    if (device && device.params.id !== 'self') void navigate('/devices/self');
  };
  const networks = useQuery({ queryKey: ['networks'], queryFn: readNetworks, refetchInterval: 5000 });
  const network = networks.data?.find((n) => n.network_id === chosen)?.network_id ?? networks.data?.[0]?.network_id ?? '';
  const empty = networks.data?.length === 0;
  // Las redes cuelgan de Dispositivos: se ven mientras esa sección (o un dispositivo suyo) está abierta.
  const inDevices = useMatch({ path: '/devices', end: false }) !== null;
  // Al cambiar de red se conserva la lectura anterior, pero marcada como obsoleta (`stale`): no es de la red nueva.
  const read = useQuery({ queryKey: ['agent', network], queryFn: () => readAgent(network), enabled: network !== '', refetchInterval: 2000, placeholderData: keepPreviousData });
  const stale = read.isPlaceholderData;
  // Un fallo puntual se tolera si hay datos previos; con dos seguidos (o sin datos) ya no son de fiar y no se enseñan.
  const readError = read.error && (read.failureCount >= 2 || !read.data) ? read.error : null;
  const error = networks.error ?? readError;
  const agent: Agent = useMemo(
    () => ({ sample: readError ? undefined : read.data, stale, network, error, empty: !!empty, selectNetwork }),
    // `selectNetwork` solo depende de `device`, que cambia con la ruta.
    [readError, read.data, stale, network, error, empty, device?.params.id],
  );
  const health = stale ? undefined : agent.sample?.reply.health;
  const lease = agent.sample?.reply.status.config.valid_until_unix;
  const left = lease ? Math.round(lease - Date.now() / 1000) : null;
  const subtitle = error ? error.message : empty ? 'Sin redes' : health ? (health.reasons[0] ?? (left == null ? '' : left > 0 ? `Lease: quedan ${ago(left)}` : 'Lease caducado')) : 'Comprobando…';

  const queryClient = useQueryClient();
  const toast = useToast();
  const [help, setHelp] = useState(false);
  useShortcuts({
    search: () => {
      if (inDevices) return window.dispatchEvent(new CustomEvent('atenea-one:buscar'));
      void navigate('/devices');
      // La lista aún no está montada: se espera a que lo esté para que reciba el evento.
      setTimeout(() => window.dispatchEvent(new CustomEvent('atenea-one:buscar')), 50);
    },
    network: (n) => {
      const target = networks.data ? groupServers(networks.data).flatMap((s) => s.networks)[n - 1] : undefined;
      if (!target) return;
      selectNetwork(target.network_id);
      void navigate('/devices');
    },
    refresh: () => {
      void queryClient.invalidateQueries({ queryKey: ['agent'] });
      void queryClient.invalidateQueries({ queryKey: ['networks'] });
      toast?.('Actualizado');
    },
    help: () => setHelp(true),
  });
  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center gap-3 border-b border-rule px-4 py-2.5">
        <img src="/icon.png" alt="" width={34} height={34} />
        <div>
          <div className="font-mono text-sm font-semibold text-gray-100">Atenea One</div>
          <div className="font-mono text-xs text-gray-400">{subtitle}</div>
        </div>
        <div className="ml-auto flex items-center gap-2">
        <Pill tone={empty ? 'off' : health ? levelTone(health.level) : 'off'}>{empty ? 'Sin redes' : health ? health.text : 'Sin datos'}</Pill>
        </div>
      </header>
      {health && health.reasons.length > 0 && (
        // Rojo solo si no hay conexión; un aviso (degradado) no es un error.
        <ul aria-label="Avisos" className={`border-b border-rule px-4 py-2 ${health.level === 'down' ? 'bg-no/10 text-no' : 'bg-accent-200/10 text-gray-100'}`}>
          {health.reasons.map((r, i) => <li key={`${i}-${r}`}>{r}</li>)}
        </ul>
      )}
      {networks.data && networks.data.length > 1 && (
        // Con ancho de teléfono la lista de redes de la barra lateral no cabe: se elige aquí.
        <select aria-label="Red" value={network} onChange={(e) => selectNetwork(e.target.value)} className="border-b border-rule bg-panel px-4 py-2 text-gray-100 md:hidden">
          {networks.data.map((n) => <option key={n.network_id} value={n.network_id}>{`${n.name} · ${stateText[n.state]}`}</option>)}
        </select>
      )}
      <div className="flex min-h-0 flex-1 flex-col-reverse md:flex-row">
        <nav aria-label="Secciones" className="flex shrink-0 gap-0.5 overflow-x-auto border-t border-rule bg-panel p-1 md:w-48 md:flex-col md:overflow-x-visible md:border-r md:border-t-0 md:p-2">
          <NavLink to="/overview" className={link}>Resumen</NavLink>
          <NavLink to="/devices" className={link}>Dispositivos</NavLink>
          {inDevices && networks.data && networks.data.length > 0 && (
            <div role="group" aria-label="Elegir red" className="mb-1 ml-4 flex flex-col border-l border-rule-strong pl-1.5 max-md:hidden">
              {groupServers(networks.data).map((server) => (
                <div key={server.host} role="group" aria-label={server.host} className="flex flex-col gap-0.5 pb-1">
                  <div aria-hidden="true" title={server.host} className="truncate px-2 pb-0.5 pt-1.5 text-[0.6875rem] font-medium text-gray-400">{server.host}</div>
                  {server.networks.map((n) => <button key={n.network_id} type="button" title={`${n.name} · ${stateText[n.state]}`} aria-pressed={n.network_id === network} onClick={() => selectNetwork(n.network_id)} className={`flex cursor-default items-center gap-2 px-2 py-1 text-left text-sm focus-visible:outline-2 focus-visible:outline-accent-200 ${n.network_id === network ? 'bg-accent-200 font-medium text-shell' : 'text-gray-300 hover:bg-raise'}`}><Dot tone={stateTone[n.state]} /><span className="truncate">{n.name}</span></button>)}
                </div>
              ))}
            </div>
          )}
          <NavLink to="/servers" className={link}>Servidores</NavLink>
          <NavLink to="/networks" className={link}>Redes</NavLink>
          <NavLink to="/diagnostics" className={link}>Diagnóstico</NavLink>
        </nav>
        <div className={`flex min-h-0 min-w-0 flex-1 stale-fade${stale ? ' stale' : ''}`} aria-busy={stale}><Outlet context={agent} /></div>
        {help && <ShortcutsHelp onClose={() => setHelp(false)} />}
      </div>
    </div>
  );
}
