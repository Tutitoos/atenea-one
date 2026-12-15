// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import type { Bridge } from './bridge';

/** Lo que Capacitor inyecta en el WebView de las apps móviles (ADR-036); la SPA no depende de `@capacitor/core`. */
export type Native = { isNativePlatform?: () => boolean; nativePromise: (plugin: string, method: string, options: object) => Promise<{ value: unknown }> };

/** El texto del rechazo de Capacitor (`{ message }`), o un texto genérico. */
function reason(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e && typeof e === 'object' && 'message' in e && typeof e.message === 'string') return e.message;
  return 'La operación falló.';
}

/** Móvil: cada orden es una llamada al plugin nativo `Atenea`, que la resuelve con el núcleo Rust (`atenea-one-mobile`).
 * Rechaza con el texto del error (no con un objeto), como la de escritorio. */
export const capacitorBridge: Bridge = async <T = string>(cmd: string, args: Record<string, unknown> = {}): Promise<T> => {
  const native: Native = Reflect.get(globalThis, 'Capacitor'); // inyectado por la carcasa; sin él esta implementación no se elige
  try {
    return (await native.nativePromise('AteneaOne', 'call', { cmd, args })).value as T;
  } catch (e) {
    throw reason(e);
  }
};
