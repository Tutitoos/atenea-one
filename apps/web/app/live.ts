// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { useEffect, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { Model } from '@atenea-one/api-client';
export function reconnectDelay(attempt: number, random = Math.random()) { return Math.min(30_000, 1000 * 2 ** Math.min(attempt, 5)) * (0.75 + random * 0.5); }
// Cada informe de un agente emite `devices` y cada minuto el muestreo emite `metrics`: se agrupan para no recargar la red
// entera cada pocos segundos. Los cambios de quien edita (políticas, rutas, DNS, red, auditoría) se aplican casi al instante.
const QUIET_SCOPES: Record<string, true> = { devices: true, metrics: true };
const QUIET_DELAY_MS = 10_000, EDIT_DELAY_MS = 500;
// Ámbito del evento → consultas afectadas (`['network', net, <parte>]`); sin ámbito conocido se recarga toda la red.
const SCOPE_PARTS: Record<string, string[]> = { devices: ['devices'], metrics: ['metrics'], policies: ['policies'], audit: ['audit'],
  routes: ['routes'], dns: ['dns'], network: ['detail', 'devices'] };
export function useNetworkEvents(net: string) {
  const client = useQueryClient();
  const [connected, setConnected] = useState(false);
  useEffect(() => {
    if (!net || typeof WebSocket === 'undefined') return;
    let stopped = false, attempt = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let socket: WebSocket;
    let flush: ReturnType<typeof setTimeout> | undefined;
    let flushDelay = 0;
    const pending = new Set<string>();
    const run = () => {
      flush = undefined; flushDelay = 0;
      const scopes = [...pending]; pending.clear();
      // Cambiar la red (nombre, política) también cambia la lista de redes de su organización.
      if (scopes.includes('network')) void client.invalidateQueries({ queryKey: ['org'], predicate: query => query.queryKey[2] === 'networks' });
      if (scopes.includes('*')) { void client.invalidateQueries({ queryKey: ['network', net] }); return; }
      for (const part of new Set(scopes.flatMap(scope => SCOPE_PARTS[scope] ?? []))) void client.invalidateQueries({ queryKey: ['network', net, part] });
    };
    const invalidate = (scope = '*') => {
      pending.add(SCOPE_PARTS[scope] ? scope : '*');
      const delay = QUIET_SCOPES[scope] ? QUIET_DELAY_MS : EDIT_DELAY_MS;
      if (flush && flushDelay <= delay) return;
      clearTimeout(flush); flushDelay = delay; flush = setTimeout(run, delay);
    };
    function connect() {
      if (stopped) return;
      try { socket = new WebSocket(`${window.location.protocol === 'https:' ? 'wss:' : 'ws:'}//${window.location.host}/api/v1/networks/${encodeURIComponent(net)}/events`); }
      catch { timer = setTimeout(connect, reconnectDelay(attempt++)); return; }
      socket.onopen = () => { attempt = 0; setConnected(true); invalidate(); };
      socket.onmessage = event => {
        // `changed` trae su ámbito; `hello` (y cualquier ámbito desconocido) recarga la red completa.
        try { const value = JSON.parse(String(event.data)) as Model<'NetworkEvent'>; if (value.type === 'changed') invalidate(value.scope); else if (value.type === 'hello') invalidate(); } catch { /* Una trama desconocida no modifica el estado REST. */ }
      };
      socket.onerror = () => socket.close();
      socket.onclose = () => { if (!stopped) { setConnected(false); timer = setTimeout(connect, reconnectDelay(attempt++)); } };
    }
    connect();
    return () => { stopped = true; clearTimeout(timer); clearTimeout(flush); socket?.close(); setConnected(false); };
  }, [net, client]);
  return connected;
}
export function useClock(periodMs = 1000) { const [now, setNow] = useState(Date.now); useEffect(() => { const timer = setInterval(() => setNow(Date.now()), periodMs); return () => clearInterval(timer); }, [periodMs]); return now; }
