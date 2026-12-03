// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import type { CapacitorConfig } from '@capacitor/cli';

// La SPA de escritorio tal cual (ADR-036); los proyectos nativos son apps/android y apps/ios.
const config: CapacitorConfig = {
  // Identificador provisional, el mismo del spike (ADR-035); el definitivo lo fija el responsable.
  appId: 'one.atenea.spike',
  appName: 'Atenea',
  webDir: '../desktop/build/client',
  android: { path: '../android' },
  ios: { path: '../ios' },
};

export default config;
