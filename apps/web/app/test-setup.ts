// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import '@testing-library/jest-dom/vitest';
import { afterEach, vi } from 'vitest';
import { createElement, forwardRef } from 'react';
import { cleanup, screen } from '@testing-library/react';
import type * as Motion from 'motion/react';
import type { UserEvent } from '@testing-library/user-event';
afterEach(() => cleanup());
// jsdom no implementa lo que Radix Select usa al abrir la lista.
Element.prototype.hasPointerCapture = () => false;
Element.prototype.setPointerCapture = () => {};
Element.prototype.releasePointerCapture = () => {};
Element.prototype.scrollIntoView = () => {};
globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} };
// Los diálogos entran con un fundido (`initial={{ opacity: 0 }}`): un `toBeVisible()` justo tras abrirlos o tras un
// fallo puede caer dentro del fundido (el estilo sigue en `opacity: 0` hasta el siguiente fotograma) y fallar de
// forma intermitente. En las pruebas `motion.*` pinta el elemento plano, ya en su estado final.
const MOTION_PROPS = ['initial', 'animate', 'exit', 'transition', 'layout', 'whileHover', 'whileTap'];
vi.mock('motion/react', async importOriginal => {
  const original = await importOriginal<typeof Motion>();
  const cache = new Map<string, unknown>();
  const plain = new Proxy({}, { get: (_target, tag: string) => {
    if (!cache.has(tag)) cache.set(tag, forwardRef<HTMLElement, Record<string, unknown>>((props, ref) =>
      createElement(tag, { ...Object.fromEntries(Object.entries(props).filter(([key]) => !MOTION_PROPS.includes(key))), ref })));
    return cache.get(tag);
  } });
  return { ...original, motion: plain };
});
/** Elige por valor en el `Select` del panel, como `user.selectOptions` en un select nativo. */
export async function choose(user: UserEvent, trigger: HTMLElement, value: string) {
  await user.click(trigger);
  await user.click(screen.getAllByRole('option').find(option => option.dataset.value === value)!);
}
