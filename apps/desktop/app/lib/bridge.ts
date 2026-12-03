// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

/** Una orden de la interfaz (`status`, `network_list`, …) con sus argumentos por nombre. Rechaza con el texto del error. */
export type Bridge = <T = string>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

let current: Bridge | undefined;

/** La carcasa móvil instala su implementación antes de arrancar la SPA; el escritorio no llama aquí y usa la de Wails (ADR-036). */
export function setBridge(bridge: Bridge): void {
  current = bridge;
}

/** Es la única superficie que la página invoca. La implementación de la plataforma se carga bajo demanda: Wails en
 * escritorio, el plugin nativo de Capacitor en las apps móviles; una carcasa que instala la suya no carga ninguna. */
export async function invoke<T = string>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  // Imports dinámicos a propósito (módulos específicos de plataforma): solo se carga la de esta plataforma.
  const native: { isNativePlatform?: () => boolean } | undefined = Reflect.get(globalThis, 'Capacitor'); // solo existe dentro de la carcasa móvil
  const mobile = native?.isNativePlatform?.();
  current ??= mobile ? (await import('./bridge-capacitor')).capacitorBridge : (await import('./bridge-wails')).wailsBridge;
  return current<T>(cmd, args);
}
