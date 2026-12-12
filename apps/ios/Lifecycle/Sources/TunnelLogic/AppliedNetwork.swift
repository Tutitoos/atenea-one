// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

/// La red que el sistema tiene montada. Solo avanza cuando el sistema confirma la aplicación: si falla, el siguiente
/// ciclo vuelve a intentar la misma red, o la más reciente si el motor ya pidió otra.
struct AppliedNetwork<Value: Equatable> {
    private(set) var value: Value

    init(_ value: Value) {
        self.value = value
    }

    /// Llama a `apply` si `wanted` es montable y distinta de la montada; devuelve `true` si ahora está montada.
    mutating func sync(_ wanted: Value, mountable: Bool, apply: (Value) -> Bool) -> Bool {
        guard mountable, wanted != value, apply(wanted) else { return false }
        value = wanted
        return true
    }
}
