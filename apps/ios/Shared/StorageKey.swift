// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Foundation
import os
import Security

/// Clave de almacenamiento del núcleo (ADR-037), común a la app y a la extensión de túnel. El núcleo cifra
/// con ella las claves privadas y el estado de cada red; aquí se custodia en el Keychain, en el grupo de
/// acceso compartido (el primero de `keychain-access-groups` en las dos entitlements, que es el que usa
/// el Keychain cuando no se nombra otro). `ThisDeviceOnly` y sin sincronizar: no viaja a iCloud ni se
/// restaura en otro iPhone, de modo que una copia de seguridad no trae ficheros que no se puedan abrir.
/// `AfterFirstUnlock` porque la extensión puede arrancar con el teléfono bloqueado tras un reinicio.
enum StorageKey {
    private static let service = "one.atenea.storage-key"
    private static let account = "storage"
    // El cerrojo guarda el estado que protege: Swift 6 no puede comprobar un `static var` guardado por un `NSLock` aparte.
    private static let installed = OSAllocatedUnfairLock(initialState: false)

    /// Entrega la clave al núcleo una vez por proceso. Si el Keychain tiene un elemento que no se puede
    /// leer falla: generar otra clave dejaría huérfanas las claves ya cifradas.
    static func ensure(root: String) throws {
        try installed.withLock { done in
            if done { return }
            var key = try load() ?? create()
            defer { key.resetBytes(in: 0..<key.count) }
            try installStorageKey(root: root, key: key)
            // Mejor esfuerzo: los ficheros ya van cifrados con una clave que no sale de este iPhone.
            var url = URL(fileURLWithPath: root)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try? url.setResourceValues(values)
            done = true
        }
    }

    private static func query() -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
    }

    private static func load() throws -> Data? {
        var q = query()
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = item as? Data, data.count == 32 else {
            throw StorageKeyError.unreadable(status)
        }
        return data
    }

    private static func create() throws -> Data {
        var key = Data(count: 32)
        let random = key.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, 32, $0.baseAddress!) }
        guard random == errSecSuccess else { throw StorageKeyError.random(random) }
        var q = query()
        q[kSecValueData as String] = key
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        q[kSecAttrSynchronizable as String] = false
        let status = SecItemAdd(q as CFDictionary, nil)
        if status == errSecDuplicateItem {
            // La app y la extensión pueden crearla a la vez: gana la primera y la otra usa la suya.
            key.resetBytes(in: 0..<key.count)
            guard let existing = try load() else { throw StorageKeyError.unreadable(status) }
            return existing
        }
        guard status == errSecSuccess else { throw StorageKeyError.store(status) }
        return key
    }
}

enum StorageKeyError: LocalizedError {
    case unreadable(OSStatus)
    case random(OSStatus)
    case store(OSStatus)

    var errorDescription: String? {
        switch self {
        // Antes del primer desbloqueo tras encender, el Keychain no entrega la clave: es temporal y no hay que borrar nada.
        case .unreadable(errSecInteractionNotAllowed):
            return "Desbloquea el iPhone y vuelve a intentarlo: la clave de almacenamiento no está disponible hasta el primer desbloqueo."
        case .unreadable(let s):
            return "La clave de almacenamiento no se puede leer del Keychain (código \(s)). Borra la app y vuelve a unirte a la red."
        case .random(let s): return "No se pudo generar la clave de almacenamiento (código \(s))."
        case .store(let s): return "No se pudo guardar la clave de almacenamiento en el Keychain (código \(s))."
        }
    }
}
