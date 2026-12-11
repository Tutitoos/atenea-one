// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { useEffect, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { changeNetwork, readClient, readLegacy, readNetworks, stateText, stateTone, type Network } from '../lib/networks';
import { Join, Legacy } from '../join';
import { useToast } from '../toast';
import { button, danger, Dot, Empty, Loading, Skeleton } from '../ui';

function NetworkCard({ net, busy, pending, manage, onChange }: { net: Network; busy: boolean; pending: boolean; manage: boolean; onChange: (op: 'up' | 'down' | 'leave', id: string) => void }) {
  const [leaving, setLeaving] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  useEffect(() => { if (leaving) cancel.current?.focus(); }, [leaving]);
  const close = () => { setLeaving(false); opener.current?.focus(); };
  const stopped = net.state === 'detenida';
  return (
    <section aria-label={net.name} className="mb-4 bg-panel border border-rule px-3.5 py-3">
      <div className="flex flex-wrap items-start gap-2">
        <Dot tone={stateTone[net.state]} list />
        <div className="min-w-0 flex-1 basis-40">
          <h2 className="text-sm font-semibold">{net.name}</h2>
          <div className="text-xs text-gray-400">{stateText[net.state]} · {net.server}</div>
          {net.detail && <div className="mt-1 text-xs text-no">{net.detail}</div>}
        </div>
        {manage && <div className="flex gap-2 max-md:basis-full">
          <button type="button" className={button} disabled={busy} onClick={() => onChange(stopped ? 'up' : 'down', net.network_id)}>
            {stopped ? 'Conectar' : 'Desconectar'}
          </button>
          <button ref={opener} type="button" className={button} disabled={busy} onClick={() => setLeaving(true)}>Salir de la red…</button>
        </div>}
      </div>
      {pending && <p role="status" className="mt-2 text-xs text-gray-400">Esperando la autorización del sistema…</p>}
      {leaving && (
        <div role="alertdialog" aria-label={`Salir de ${net.name}`} className="mt-3 border border-rule p-3 text-sm">
          <p><strong>No se puede deshacer.</strong> Se revocará el dispositivo en el servidor y se borrarán las claves de este equipo para «{net.name}». Si el servidor no responde, no se borrará nada.</p>
          <div className="mt-2 flex gap-2">
            <button type="button" className={danger} disabled={busy} onClick={() => { setLeaving(false); onChange('leave', net.network_id); }}>Salir de la red</button>
            <button ref={cancel} type="button" className={button} onClick={close}>Cancelar</button>
          </div>
        </div>
      )}
    </section>
  );
}

export default function Networks() {
  const client = useQueryClient();
  const list = useQuery({ queryKey: ['networks'], queryFn: readNetworks, refetchInterval: 5000 });
  const toast = useToast();
  const refresh = () => { void client.invalidateQueries({ queryKey: ['networks'] }); void client.invalidateQueries({ queryKey: ['agent'] }); void client.invalidateQueries({ queryKey: ['legacy'] }); };
  const change = useMutation({
    mutationFn: ({ op, id }: { op: 'up' | 'down' | 'leave'; id: string }) => changeNetwork(op, id),
    onSuccess: (_, { op, id }) => {
      refresh();
      const name = `«${list.data?.find((n) => n.network_id === id)?.name ?? 'la red'}»`;
      toast?.({ up: `Conectaste ${name}`, down: `Desconectaste ${name}`, leave: `Saliste de ${name}` }[op]);
    },
  });
  // Un fallo al consultar la instalación heredada no impide usar las redes: simplemente no hay banner.
  const legacy = useQuery({ queryKey: ['legacy'], queryFn: readLegacy });
  // Hasta saber el sistema se ofrece lo de siempre; sin `can_join` (Windows) solo se ve el estado.
  const canJoin = useQuery({ queryKey: ['client'], queryFn: readClient }).data?.can_join !== false;

  return (
    <main className="min-w-0 flex-1 overflow-y-auto px-4 py-5 md:px-6">
      <h1 className="mb-3 text-xl font-semibold">Redes</h1>
      {legacy.data && <Legacy onDone={refresh} />}
      {change.error && <p role="alert" className="mb-3 text-sm text-no">{change.error.message}</p>}
      {list.isPending && <Loading className="mb-4 space-y-3">{[0, 1].map((i) => <Skeleton key={i} className="h-16 w-full" />)}</Loading>}
      {list.error && <><Empty tone="error">{list.error.message}</Empty><button type="button" className={`${button} mb-3`} onClick={() => { void list.refetch(); }}>Reintentar</button></>}
      {list.data?.length === 0 && <Empty>{canJoin ? 'No hay redes unidas. Para conectar este equipo, pega un código de red en «Unirse a una red», más abajo.' : 'No hay ninguna red instalada en este equipo.'}</Empty>}
      {list.data?.map((n) => <NetworkCard key={n.network_id} net={n} busy={change.isPending} pending={change.isPending && change.variables?.id === n.network_id} manage={canJoin} onChange={(op, id) => change.mutate({ op, id })} />)}
      {canJoin && <><h2 className="mb-2 mt-6 text-[0.9375rem] font-semibold">Unirse a una red</h2>
      <Join onDone={refresh} /></>}
      {!canJoin && <p className="mt-6 text-sm text-gray-400">En Windows todavía no se puede unir ni gestionar redes desde la aplicación; puedes ver el estado de la red ya instalada.</p>}
    </main>
  );
}
