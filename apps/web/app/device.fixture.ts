// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import type { Model } from '@atenea-one/api-client';

export const device: Model<'Device'> = {
  id: '11111111-1111-4111-8111-111111111111',
  device_id: '11111111-1111-4111-8111-111111111111',
  name: 'Equipo sintético',
  name_source: 'admin',
  hostname: null,
  services: [],
  services_at: null,
  versions: [],
  versions_at: null,
  status: 'pending',
  role: 'device',
  join_origin: 'token',
  enrolled_by_device: null,
  endpoints: [],
  fingerprint: 'huella-sintetica-verificable',
  ipv4: null,
  ipv6: null,
  enrolled_at: '2026-01-01T00:00:00Z',
  approved_at: null,
  revoked_at: null,
  last_config_at: null,
  connection: 'unknown',
  report: null,
};
