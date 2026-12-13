<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-036: La UI del móvil es la de escritorio en un WebView (Capacitor)

- **Estado:** **Aceptado** el 2026-12-03 por el responsable («usa una UI multiplataforma»); **implementado en parte** al cerrar la fase 4 (ver «Comprobado y pendiente»). La herramienta (Capacitor 9.0.0) la comprobó la tarea 1 de la fase 4.
- **Sustituye:** la parte de ADR-035 §1 que fijaba dos interfaces nativas (SwiftUI y Compose). El túnel y el núcleo no cambian: siguen siendo nativos (extensión `NEPacketTunnelProvider` y `VpnService`) sobre `atenea-one-core` con UniFFI.
- **Relacionados:** [ADR-035](ADR-035-cliente-movil.md), spec `docs/superpowers/specs/2026-12-02-movil-design.md` (objetivo 6, paridad con el escritorio).

## Contexto

El responsable pidió que la app móvil tenga todo lo que tiene la de escritorio. Eso deja de ser «unas cinco pantallas»: son Resumen, Dispositivos (con cuatro pestañas), Servidores, Redes, Diagnóstico, administración, servicios y preferencias.

Hechos leídos en el repositorio:

- La app de escritorio es una SPA de React 19 (`apps/desktop/app`: React Router, TanStack Query, Zod, Tailwind y `@atenea-one/ui-tokens`) dentro de una carcasa Wails v3 en Go.
- La SPA llega al agente por una sola función, `invoke` de `app/lib/bridge.ts`, con 15 operaciones nombradas (`client_status`, `status`, `network_list`, `network_inspect`, `network_apply`, `device_ping`, `open_panel`, `open_service`, `services_publish_set`, `admin_apply`, `notifications_*`, `autostart_*`). El resto de la interfaz no toca Wails.
- El backend Go (`apps/desktop/internal/backend`) no tiene lógica propia de red: ejecuta la CLI `atenea` con `--json` (`network list`, `network inspect`, `network apply`, estado del agente, administración) y reenvía el texto. La lógica vive en `apps/cli` (unas 8.000 líneas de Rust) y en el agente.

## Decisión

1. **Una sola UI.** La SPA de React se reutiliza en móvil dentro de un WebView. No se reescribe en Swift ni en Kotlin; la paridad es la misma pantalla, no una copia.
2. **Capacitor** como carcasa (MIT). Alternativas consideradas: React Native y Flutter obligan a reescribir las pantallas; Tauri 2 móvil aprovecharía la SPA pero cambia la carcasa y añade otro entorno de ejecución de Rust en la app sin que el túnel lo necesite, porque la extensión de iOS y el `VpnService` son procesos o servicios nativos aparte. Capacitor mantiene los proyectos nativos que ya funcionan (spikes de Android e iOS) y solo añade el WebView y un puente de plugins.
3. **El puente es el mismo contrato.** `bridge.ts` pasa a ser una interfaz con dos implementaciones: Wails (escritorio, sin cambios de comportamiento) y Capacitor (móvil). Las operaciones y sus respuestas JSON son las mismas, con el mismo `zod`.
4. **El móvil no ejecuta una CLI.** Las operaciones del backend Go se implementan en Rust, en una librería compartida: la lógica de `apps/cli` que hoy solo usa el binario (alta con código, `network list/inspect/apply`, administración, ping) se mueve a un crate que la CLI y `atenea-mobile` consumen. Sin cambio de comportamiento en la CLI: sus tests no cambian.
5. **Dónde viven las claves.** Sin cambios respecto a ADR-035 §5: Keychain y Keystore, y en iOS la extensión es la dueña de la clave. El WebView nunca recibe una clave privada.
6. **Lo que no tiene sentido en móvil** (autoarranque, bandeja, atajos de teclado, copiar el comando `ssh`) se adapta o se desactiva con una nota, no se omite en silencio.

## Consecuencias

- Hay una sola base de interfaz, la de `apps/desktop`. Cualquier pantalla nueva sale en las dos plataformas, y las pruebas de Vitest de la SPA cubren las dos.
- Se añade una dependencia de ejecución nueva en cada plataforma (WebView y Capacitor) y una cadena de compilación nueva: `pnpm` más Gradle y Xcode. Capacitor y sus plugins se incorporan a `docs/architecture/dependencies.md` con su licencia antes del primer commit que los use.
- La SPA tendrá que funcionar con pantalla táctil y ancho de teléfono: la maqueta actual es de dos paneles. Es trabajo de la fase 4b, no un riesgo para el túnel.
- Mover la lógica de la CLI a una librería toca el binario de escritorio y es el riesgo de regresión principal; el criterio de salida es que los tests de la CLI pasen sin cambiar ninguna aserción.
- Un WebView consume memoria en la app, pero no en la extensión de iOS, que es la que tiene el límite de ≈ 50 MiB (6,6 MB medidos).

## Comprobado y pendiente

- **Comprobado el 2026-12-03** (fase 4, tarea 1; `docs/operations/movil-spike-resultados.md` §6): la SPA tal cual, con un puente de mentira, carga y navega en un WebView de Android 14 (emulador) y en uno de iOS 27.0 (simulador) con Capacitor 9.0.0. No se probó con el puente real ni en un dispositivo físico.
- **Maqueta móvil (2026-12-03):** por debajo de 768 px la barra lateral pasa a pestañas inferiores, la lista de redes a un selector, y Dispositivos a lista o detalle (con «← Dispositivos»). Vista en el navegador con ancho de 390 px y datos de laboratorio: Dispositivos, Servidores, Redes, Diagnóstico y Resumen. **Pendiente:** verla en el iPhone y en Android físicos, las zonas seguras de iOS (no se tocaron: el WebView ya respetaba las inferiores y superiores en la captura del iPhone), el menú contextual de los dispositivos (solo con clic derecho, sin equivalente táctil) y objetivos táctiles de 44 px fuera de Dispositivos.
- **Implementado y comprobado al cerrar la fase 4** (2026-12-03): `bridge.ts` es una interfaz con implementaciones de Wails y de Capacitor (los tests de escritorio no cambiaron); el alta salió de la CLI a `atenea-one-enroll` (sus tests no cambiaron); `atenea-mobile` expone las operaciones de la SPA por UniFFI; Android e iOS son apps Capacitor con el plugin `Atenea`. En laboratorio Linux (`docs/operations/e2e-movil.md`) el núcleo móvil se une con un token, se aprueba, levanta el túnel por canales y hace ping a un agente real, y su salida pasa los esquemas zod de la SPA. En el emulador de Android las órdenes del puente responden con esa misma forma.
- **Comprobado en un iPhone físico el 2026-12-03:** la app de desarrollo se compiló, firmó e instaló, y con un código de unión real (`https`) emitido por el responsable para la red del piloto el dispositivo se dio de alta: el inventario lo muestra `approved`, con origen `token`. Detalle y límites en `docs/operations/movil-spike-resultados.md` §7.
- **Órdenes de la fase 4b (2026-12-03):** el núcleo móvil ya resuelve `open_panel`, `open_service`, `services_publish_set`, `device_ping`, `admin_apply` y `notifications_get/set`; el de las tres últimas sobre `atenea_one_enroll::admin` y `Session`. El ping inyecta cinco ecos ICMP en los canales del motor y retira las respuestas de la cola de salida (un móvil no abre sockets ICMP); en iOS lo hace la extensión por mensaje de proveedor. Los avisos (`atenea-mobile::notify`, misma decisión que `internal/notify`) nacen **apagados** y activarlos pide el permiso al sistema; los entrega el servicio VPN de Android y la extensión de iOS. `autostart_get` devuelve `null` (la SPA oculta el interruptor: el móvil no tiene «abrir al iniciar sesión»). Comprobado: tests de cada pieza en Rust, y compilan el APK de Android y los fuentes Swift (la firma de iOS no se repitió). **Sin probar en dispositivo:** ping, avisos, publicación de servicios y administración delegada contra un control plane real.
- **Sigue pendiente:** el túnel (`up`) desde la SPA en un dispositivo, sin probar; ningún Android físico; el socket del motor entre app y extensión de iOS sin probar. Las claves ya no van en claro: ver [ADR-037](ADR-037-clave-de-almacenamiento-movil.md) (iOS sin ejecutar). El error de hidratación #418 se resolvió (la SPA no hidrata `<Scripts />` en cliente). **Licencias:** BlueOak-1.0.0 aceptada por el responsable para dependencias de desarrollo (2026-12-03); Gradle y SwiftPM revisadas en `docs/operations/movil-licencias.md` (avisos de atribución pendientes hasta distribuir).
