// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

/** Una orden de la interfaz (`status`, `network_list`, …) con sus argumentos por nombre. Rechaza con el texto del error. */
export type Bridge = <T = string>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

let current: Bridge | undefined;

/** La carcasa móvil instala su implementación antes de arrancar la SPA; el escritorio no llama aquí y usa la de Wails (ADR-036). */
export function setBridge(bridge: Bridge): void {
  current = bridge;
}

/** Es la única superficie que la página invoca. La implementación de Wails se carga bajo demanda: una carcasa que instala la suya no la carga. */
export async function invoke<T = string>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  // Import dinámico a propósito (módulo específico de plataforma): solo Wails carga @wailsio/runtime.
  current ??= (await import('./bridge-wails')).wailsBridge;
  return current<T>(cmd, args);
}
