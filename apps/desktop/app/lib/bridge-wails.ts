// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { Call } from '@wailsio/runtime';
import type { Bridge } from './bridge';

/** Orden de la interfaz → método del servicio Go (`AteneaService`) y orden de sus argumentos. Es la única superficie que la página invoca. */
const methods = {
  client_status: ['ClientStatus', []],
  status: ['Status', ['network']],
  network_list: ['NetworkList', []],
  network_legacy: ['NetworkLegacy', []],
  network_inspect: ['NetworkInspect', ['code']],
  network_apply: ['NetworkApply', ['op', 'network', 'code', 'name']],
  device_ping: ['DevicePing', ['network', 'address']],
  open_panel: ['OpenPanel', ['network', 'deviceId']],
  open_service: ['OpenService', ['network', 'deviceId', 'port']],
  services_publish_set: ['ServicesPublishSet', ['network', 'on']],
  admin_apply: ['AdminApply', ['op', 'network', 'params']],
  notifications_get: ['NotificationsGet', []],
  notifications_set: ['NotificationsSet', ['on']],
  autostart_get: ['AutostartGet', []],
  autostart_set: ['AutostartSet', ['on']],
} as const satisfies Record<string, readonly [string, readonly string[]]>;

/** Escritorio: cada orden es una llamada al servicio Go de Wails. Rechaza con el texto del error (no con un objeto), como la versión de Tauri. */
export const wailsBridge: Bridge = async <T = string>(cmd: string, args: Record<string, unknown> = {}): Promise<T> => {
  const entry = (methods as Record<string, readonly [string, readonly string[]]>)[cmd];
  if (!entry) throw 'Operación desconocida.';
  const [method, names] = entry;
  try {
    // Un argumento omitido viaja con el valor vacío de su tipo en Go: `on` booleano, `params` objeto, `port` entero y el resto cadena.
    const empty = (n: string) => (n === 'on' ? false : n === 'params' ? {} : n === 'port' ? 0 : '');
    return (await Call.ByName(`main.AteneaService.${method}`, ...names.map((n) => args[n] ?? empty(n)))) as T;
  } catch (e) {
    throw e instanceof Error ? e.message : e;
  }
};
