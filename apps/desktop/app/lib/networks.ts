// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { invoke } from './bridge';
import { z } from 'zod';
import type { Tone } from './format';

export const netState = z.enum(['detenida', 'iniciada_sin_configuracion', 'conectada', 'conflicto', 'desconocida']);
export type NetState = z.infer<typeof netState>;

/** Lo que imprime `atenea-one network list --json` (solo los campos que usa la pantalla). */
export const network = z.object({
  network_id: z.string(),
  name: z.string(),
  server: z.string(),
  url: z.string(),
  interface: z.string(),
  listen_port: z.number(),
  join_status: z.string(),
  state: netState,
  detail: z.string().optional(),
});
export type Network = z.infer<typeof network>;

/** Lo que imprime `atenea-one network inspect --json`: nunca incluye el token del código. */
export const codeInfo = z.object({
  name: z.string(),
  server: z.string(),
  network_id: z.string(),
  root_fingerprint: z.string(),
  has_token: z.boolean(),
  /** ADR-018: lo que anuncia el código. Ausente con un CLI anterior a la 0.1.9. */
  connectivity: z.object({ stun_host: z.string(), relay_ca_sha256: z.string().nullable() }).nullish(),
});
export type CodeInfo = z.infer<typeof codeInfo>;

export const stateText: Record<NetState, string> = {
  detenida: 'Desconectada',
  iniciada_sin_configuracion: 'Sin configuración (pendiente de aprobación)',
  conectada: 'Conectada',
  conflicto: 'Conflicto',
  desconocida: 'Sin acceso al estado',
};
export const stateTone: Record<NetState, Tone> = { detenida: 'off', iniciada_sin_configuracion: 'warn', conectada: 'ok', conflicto: 'bad', desconocida: 'off' };

/** El puente rechaza con el texto devuelto por la operación, no con un Error. */
async function call<T = string>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw new Error(typeof e === 'string' ? e : 'La operación falló.', { cause: e });
  }
}

export async function readNetworks(): Promise<Network[]> {
  const parsed = z.array(network).safeParse(JSON.parse(await call('network_list')));
  if (!parsed.success) throw new Error('El CLI respondió con un formato inesperado.');
  return parsed.data;
}

export async function inspectCode(code: string): Promise<CodeInfo> {
  const parsed = codeInfo.safeParse(JSON.parse(await call('network_inspect', { code })));
  if (!parsed.success) throw new Error('El CLI respondió con un formato inesperado.');
  return parsed.data;
}

/** Cada operación pide la autorización de administrador del sistema; la app no guarda credenciales. */
export const joinNetwork = (code: string) => call('network_apply', { op: 'join', code });
export const changeNetwork = (op: 'up' | 'down' | 'leave', network: string) => call('network_apply', { op, network });

/** ¿Queda una instalación heredada (un `agent.toml` único) pendiente de importar? Sin privilegios. */
export async function readLegacy(): Promise<boolean> {
  const parsed = z.object({ present: z.boolean() }).safeParse(JSON.parse(await call('network_legacy')));
  if (!parsed.success) throw new Error('El CLI respondió con un formato inesperado.');
  return parsed.data.present;
}

/** Importa la instalación heredada como una red más. Rust valida el nombre (hasta 64 de `[A-Za-z0-9._ -]`). */
export const migrateLegacy = (name: string) => call('network_apply', name.trim() ? { op: 'migrate', name: name.trim() } : { op: 'migrate' });

/** Datos que `join` imprime y que el administrador compara al aprobar el equipo. */
export const deviceFingerprint = (output: string) => /^huella_dispositivo=(\S+)/m.exec(output)?.[1];

export const pingResult = z.object({
  sent: z.number().int().nonnegative(), received: z.number().int().nonnegative(), loss_pct: z.number(),
  min_ms: z.number().nullish(), avg_ms: z.number().nullish(), max_ms: z.number().nullish(),
});
export type PingResult = z.infer<typeof pingResult>;

export async function pingDevice(network: string, address: string): Promise<PingResult> {
  const parsed = pingResult.safeParse(JSON.parse(await call('device_ping', { network, address })));
  if (!parsed.success) throw new Error('La prueba respondió con un formato inesperado.');
  return parsed.data;
}

export const openPanel = (network: string, deviceId?: string | null) => call<void>('open_panel', { network, deviceId: deviceId ?? null });

/** ADR-024: la interfaz nunca envía una URL. Go la construye con la dirección del par y un puerto de SU lista publicada. */
export const openService = (network: string, deviceId: string, port: number) => call<void>('open_service', { network, deviceId, port });
/** Pide la autorización de administrador del sistema (la única orden elevada nueva); cancelar el diálogo rechaza y no cambia nada. */
export const setServicesPublish = (network: string, on: boolean) => call<void>('services_publish_set', { network, on });


/** ADR-026: escrituras de administración delegada (lista cerrada). Cada una pide la autorización de administrador del
 * sistema; cancelar el diálogo rechaza y no cambia nada. La lectura sale del estado del agente, no de aquí. */
export type AdminOp = 'join-code' | 'approve' | 'revoke' | 'policy-add' | 'policy-remove' | 'grant' | 'ungrant';
export type AdminParams = Partial<{ ttl: number; fingerprint: string; device: string; policy: string; from: string; to: string; proto: string; ports: string; permissions: string[]; scope: 'enrolled' | 'devices' | 'network'; devices: string[] }>;
export const adminApply = (op: AdminOp, network: string, params: AdminParams = {}) => call<string>('admin_apply', { op, network, params });
/** Solo se muestra el código y su caducidad; Go descarta el resto de la respuesta. */
export const joinCodeReply = z.object({ code: z.string().min(1), expires_at: z.string() });
export async function readNotifications(): Promise<boolean> {
  return z.boolean().parse(await call<boolean>('notifications_get'));
}
export async function setNotifications(on: boolean): Promise<void> {
  await call<void>('notifications_set', { on });
}

/** `null`: sistema sin inicio de sesión automático (no ocurre en macOS, Linux ni Windows). */
export async function readAutostart(): Promise<boolean | null> {
  return z.boolean().nullable().parse(await call<boolean | null>('autostart_get'));
}
export async function setAutostart(on: boolean): Promise<void> {
  await call<void>('autostart_set', { on });
}

/** ADR-021: el sistema, si la aplicación puede ver redes en él (`supported`), si además puede unir y gestionarlas (`can_join`: no en Windows) y si el cliente está. Sin rutas ni versiones. */
export const clientInfo = z.object({ os: z.string(), supported: z.boolean(), can_join: z.boolean(), installed: z.boolean() });
export type ClientInfo = z.infer<typeof clientInfo>;
export async function readClient(): Promise<ClientInfo> {
  const parsed = clientInfo.safeParse(await call<unknown>('client_status'));
  if (!parsed.success) throw new Error('La aplicación respondió con un formato inesperado.');
  return parsed.data;
}
