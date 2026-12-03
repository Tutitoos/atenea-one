// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { Navigate } from 'react-router';

export default function DevicesIndex() {
  // Con ancho de teléfono /devices es la lista; redirigir al propio dispositivo la haría inalcanzable (el «volver» del detalle vuelve aquí).
  if (typeof matchMedia === 'function' && matchMedia('(max-width: 767px)').matches) return null;
  return <Navigate to="self" replace />;
}
