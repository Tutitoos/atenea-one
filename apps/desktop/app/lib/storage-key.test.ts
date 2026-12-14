// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { beforeEach, expect, test } from 'vitest';
import { storageKey } from './storage-key';

beforeEach(() => localStorage.clear());

test('la clave anterior pasa a la nueva y se borra', () => {
  localStorage.setItem('atenea.section', '/networks');
  expect(storageKey('atenea-one.section', 'atenea.section')).toBe('atenea-one.section');
  expect(localStorage.getItem('atenea-one.section')).toBe('/networks');
  expect(localStorage.getItem('atenea.section')).toBeNull();
});

test('con las dos claves gana la nueva y la anterior se borra', () => {
  localStorage.setItem('atenea.section', '/networks');
  localStorage.setItem('atenea-one.section', '/servers');
  storageKey('atenea-one.section', 'atenea.section');
  expect(localStorage.getItem('atenea-one.section')).toBe('/servers');
  expect(localStorage.getItem('atenea.section')).toBeNull();
});

test('sin clave anterior no crea nada', () => {
  storageKey('atenea-one.section', 'atenea.section');
  expect(localStorage.length).toBe(0);
});
