// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

/**
 * ADR-042: las claves de `localStorage` llevan el nombre `atenea-one`. La primera vez se adopta el valor de la clave
 * anterior (si la nueva aún no tiene uno) y se borra la anterior. Devuelve la clave nueva.
 * shortcut: la clave anterior se deja de leer en la versión de retirada (renombrar-a-atenea-one, fase 11).
 */
export function storageKey(next: string, old: string): string {
  try {
    const value = localStorage.getItem(old);
    if (value !== null && localStorage.getItem(next) === null) localStorage.setItem(next, value);
    localStorage.removeItem(old);
  } catch { /* almacenamiento no disponible: no hay nada que trasladar */ }
  return next;
}
