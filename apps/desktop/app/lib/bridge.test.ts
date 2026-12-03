// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { beforeEach, describe, expect, it, vi } from 'vitest';

const byName = vi.fn();
vi.mock('@wailsio/runtime', () => ({ Call: { ByName: byName } }));

describe('bridge', () => {
  beforeEach(() => {
    byName.mockReset();
    vi.resetModules();
  });

  it('en escritorio llama al método de Go con los argumentos en su orden y los omitidos como vacíos', async () => {
    byName.mockResolvedValue('{}');
    const { invoke } = await import('./bridge');
    await invoke('network_apply', { op: 'join', code: 'abc' });
    expect(byName).toHaveBeenCalledWith('main.AteneaService.NetworkApply', 'join', '', 'abc', '');
    await invoke('services_publish_set', { network: 'n' });
    expect(byName).toHaveBeenLastCalledWith('main.AteneaService.ServicesPublishSet', 'n', false);
    await invoke('admin_apply', { op: 'x', network: 'n' });
    expect(byName).toHaveBeenLastCalledWith('main.AteneaService.AdminApply', 'x', 'n', {});
  });

  it('rechaza con el texto del error y con «Operación desconocida.» si la orden no existe', async () => {
    byName.mockRejectedValue(new Error('sin permiso'));
    const { invoke } = await import('./bridge');
    await expect(invoke('status', { network: 'n' })).rejects.toBe('sin permiso');
    await expect(invoke('no_existe')).rejects.toBe('Operación desconocida.');
  });

  it('una carcasa que instala su puente no llama a Wails', async () => {
    const { invoke, setBridge } = await import('./bridge');
    const custom = vi.fn().mockResolvedValue('ok');
    setBridge(custom);
    expect(await invoke('status', { network: 'n' })).toBe('ok');
    expect(custom).toHaveBeenCalledWith('status', { network: 'n' });
    expect(byName).not.toHaveBeenCalled();
  });

  it('en el móvil llama al plugin nativo y rechaza con el texto del error', async () => {
    const nativePromise = vi.fn().mockResolvedValue({ value: '[]' });
    vi.stubGlobal('Capacitor', { isNativePlatform: () => true, nativePromise });
    try {
      const { invoke } = await import('./bridge');
      expect(await invoke('network_list')).toBe('[]');
      expect(nativePromise).toHaveBeenCalledWith('Atenea', 'call', { cmd: 'network_list', args: {} });
      expect(byName).not.toHaveBeenCalled();
      nativePromise.mockRejectedValueOnce({ message: 'código no válido' });
      await expect(invoke('network_inspect', { code: 'x' })).rejects.toBe('código no válido');
      nativePromise.mockRejectedValueOnce(undefined);
      await expect(invoke('status', { network: 'n' })).rejects.toBe('La operación falló.');
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
