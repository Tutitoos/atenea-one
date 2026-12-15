// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import SwiftUI

/// La app es la SPA de escritorio dentro de un WKWebView de Capacitor (ADR-036). El túnel lo lleva la extensión.
@main
struct AteneaOneApp: App {
    var body: some Scene {
        WindowGroup { CapacitorView() }
    }
}

/// Aloja el controlador de Capacitor, que carga la SPA y el puente con los plugins nativos.
struct CapacitorView: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> AteneaOneViewController { AteneaOneViewController() }

    func updateUIViewController(_ controller: AteneaOneViewController, context: Context) {}
}
