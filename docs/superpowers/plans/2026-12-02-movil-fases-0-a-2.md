# Cliente móvil, fases 0 a 2: ADR, núcleo como librería y spikes de túnel

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Llegar a la puerta de decisión de la fase 2: el motor del agente corre como librería, y hay una medición real de un túnel en un Android y en un iPhone, con el ADR-035 actualizado con esos datos.

**Architecture:** Los módulos del agente se mueven a un crate de librería `atenea-core` (sin refactorizar el motor) y `atenea-agent` queda como un binario fino. El `TunDevice` admite dos orígenes nuevos (descriptor de fichero y canales) y un backend `HostNetwork` móvil acumula rutas y DNS en vez de ejecutar órdenes. Un crate `atenea-mobile` con UniFFI expone `start/stop/status` a Kotlin y Swift. iOS se compila en el Mac por SSH.

**Tech Stack:** Rust 1.99 (workspace), UniFFI, cargo-ndk, Kotlin + Gradle + `VpnService` (Android), Swift + Xcode 27.2 + `NEPacketTunnelProvider` (iOS), bash.

**Spec:** `docs/superpowers/specs/2026-12-02-movil-design.md`

Este plan cubre las fases 0, 1 y 2 del diseño. **Las fases 3 a 6 llevan plan propio**, que se escribe después de la puerta de la fase 2 porque su forma depende de lo que midan los spikes. Un cambio de orden respecto al diseño: el **puente SSH mínimo** (Task 8) se construye antes del spike de iOS, porque sin él no se puede compilar en el Mac; la parte de firma, subida y matriz completa sigue en la fase 3.

## Global Constraints

- Repo público (AGENTS.md): sin secretos, claves, `.env`, inventarios, IPs ni alias reales. El alias y la dirección del Mac van por variables de entorno (`ATENEA_MAC_SSH`).
- Decisiones de protocolo o seguridad: ADR antes del código (Task 1 aceptado antes de la Task 4).
- Publicar código, publicar artefactos, desplegar e instalar son entregas separadas. Este plan **no** sube nada a TestFlight ni a Play, no toca producción y no publica la 0.1.43.
- Rust `1.99`, edición 2024, `unsafe_code = "forbid"` y clippy `all = deny` en el workspace. Las dos excepciones previstas, `crates/tunnel` y el nuevo `crates/mobile`, no heredan `[workspace.lints]`, como hace hoy `tunnel`.
- Solo cliente: el móvil rechaza `advertise_routes` (ADR-008 §2).
- Cada tarea: un worktree propio y un PR (convención del repo: `git worktree add ../atenea-one-X -b rama origin/main`), `scripts/check.sh` en verde. Un cambio que toque código de escritorio no cambia aserciones de tests existentes.
- Instalar herramientas en el Mac del responsable (Rust, targets) **requiere su autorización** antes de hacerlo.
- Pendiente del responsable (diseño, «Pendiente»): Team ID, editor, prefijo de identificadores, iPhone y Android reales, sesión de Xcode. Las Tasks 9 y 10 no empiezan sin ellos.

## Review Focus

Cada línea tiene su test en la tarea que se indica.

1. Una configuración móvil con `advertise_routes` se rechaza con error claro, no se ignora (Task 5).
2. El sistema cierra el TUN (VPN revocada, usuario la apaga): el motor para limpio, no gira en bucle (Task 4).
3. Arrancar dos veces seguidas o parar sin haber arrancado no deja un estado inconsistente ni cuelga (Task 6).
4. `packetFlow` más lento que la red: los canales son acotados y descartan paquetes en vez de crecer sin límite (Task 4).
5. La ruta del directorio de estado en el sandbox supera el límite de un socket Unix (104 bytes en Apple, 108 en Linux/Android): error claro, no un `bind` que falla sin explicación (Task 6).

## Estructura de ficheros

| Ruta | Responsabilidad |
|---|---|
| `docs/architecture/ADR-035-cliente-movil.md` (nuevo) | Decisiones de plataforma, claves, mediciones del spike |
| `crates/core/` (nuevo, `atenea-core`) | Los módulos del agente movidos tal cual: `engine`, `relay`, `sync`, `coord`, `config`, `platform`, `run`, `ipc`, `admin`, `server`, etc. |
| `apps/agent/src/main.rs` | Binario fino: llama a `atenea_core::run::main()` |
| `crates/core/src/platform/tun.rs` | `TunDevice` con tres orígenes: nativo (hoy), `from_fd`, `from_channels` |
| `crates/core/src/platform/mobile.rs` (nuevo) | Backend `HostNetwork` que acumula direcciones, rutas y DNS |
| `crates/tunnel/src/fd.rs` (nuevo) | `Tun::from_raw_fd`, el único `unsafe` de la entrada Android |
| `crates/mobile/` (nuevo, `atenea-mobile`) | API UniFFI: `start`, `stop`, `status`, `network_state` |
| `apps/android/` (nuevo) | App de spike: Activity y `AteneaVpnService` |
| `apps/ios/` (nuevo) | App de spike: SwiftUI y `PacketTunnelProvider` |
| `scripts/mobile/` (nuevo) | `android-build.sh`, `ios-build.sh`, `lib-mobile.sh` (preflight común) |
| `tests/mobile/` (nuevo) | Test del puente con un `ssh` de mentira |
| `docs/operations/movil-spike-resultados.md` (nuevo) | Mediciones y qué no se probó |

---

### Task 1: ADR-035 y entrada en el índice

**Files:**
- Create: `docs/architecture/ADR-035-cliente-movil.md`
- Modify: `docs/architecture/README.md` (fila 035 en la tabla)

**Interfaces:**
- Produces: las decisiones que el resto cita: «claves de iOS en la extensión», «túnel activado por el usuario», «TUN por fd (Android) y por canales (iOS)», «solo cliente», «mediciones: pendientes (§Spike)».

- [ ] **Step 1: Redactar el ADR** con estado «Propuesto el 2026-12-02», siguiendo el formato de ADR-008 y ADR-031 (Contexto, Decisiones, Consecuencias). Decisiones copiadas del diseño: A nativo Swift/Kotlin sobre `atenea-core`; solo cliente; custodia de claves (Keychain / Keystore, extensión dueña en iOS); el túnel lo activa el usuario; puente SSH; testers: ~5, todos con iPhone y algunos con Android. Secciones **vacías a propósito** y marcadas «pendiente del spike»: umbral de memoria de la extensión, lectura de paquetes en iOS, `protect()` frente a `addDisallowedApplication`, versiones mínimas de iOS y Android. Añadir la excepción de `unsafe_code` para `crates/mobile`.
- [ ] **Step 2: Añadir la fila 035** al índice con estado «Propuesto el 2026-12-02, pendiente de aceptación (sin implementar)».
- [ ] **Step 3: Verificar** `scripts/check.sh` en verde (formato de `.md` incluido).
- [ ] **Step 4: Commit y PR** `docs(adr): ADR-035 propuesto, cliente móvil`. **Parar aquí hasta que el responsable acepte el ADR.**

---

### Task 2: Línea base de compilación para móvil

**Files:**
- Create: `docs/operations/movil-spike-resultados.md` (secciones «Línea base» y «No probado»)
- Create: `scripts/mobile/lib-mobile.sh` (solo `require_tool NAME` y `log` por ahora)

**Interfaces:**
- Produces: la lista exacta de errores de `cargo check` de `atenea-agent` para cada target móvil. La Task 3 los usa para saber qué hay que arreglar.

- [ ] **Step 1: Instalar targets y NDK en este PC.** `rustup target add aarch64-linux-android x86_64-linux-android`; localizar el NDK dentro del SDK existente (`~/Android/Sdk/ndk`) o instalarlo con `sdkmanager`; `cargo install cargo-ndk`. Anotar versiones.
- [ ] **Step 2: Comprobar Android.** Run: `cargo ndk -t arm64-v8a check -p atenea-agent`. Expected: puede fallar; **guardar la salida íntegra** en el documento de resultados, agrupada por módulo.
- [ ] **Step 3: Comprobar iOS en el Mac** (con autorización del responsable para instalar Rust allí): `ssh "$ATENEA_MAC_SSH" 'cargo check -p atenea-agent --target aarch64-apple-ios'` tras copiar el árbol. Anotar la salida igual.
- [ ] **Step 4: Commit** `docs(movil): línea base de compilación del agente para Android e iOS`. Esta tarea no cambia código.

---

### Task 3: Extraer `atenea-core` (el agente como librería)

**Files:**
- Create: `crates/core/Cargo.toml`, `crates/core/src/lib.rs`
- Move (`git mv`): todos los ficheros de `apps/agent/src/` salvo `main.rs`, y `apps/agent/src/platform/` → `crates/core/src/`
- Modify: `Cargo.toml` raíz (miembro y `[workspace.dependencies] atenea-core`), `apps/agent/Cargo.toml`, `apps/agent/src/main.rs`
- Test: los tests existentes, movidos con sus módulos

**Interfaces:**
- Produces: `atenea_core::run::main() -> std::process::ExitCode` y `atenea_core::build_info::print_version(&str) -> bool`, usados por `apps/agent/src/main.rs`.
- Consumes: lo que arrojó la Task 2, para anticipar fallos `cfg`.

- [ ] **Step 1: Registrar los tests actuales.** Run: `cargo test -p atenea-agent 2>&1 | rtk tail -5`. Anotar el número de tests que pasan. Es la referencia.
- [ ] **Step 2: Mover** con `git mv` (conserva historial). `crates/core/src/lib.rs` declara los mismos `mod` que hoy tiene `main.rs`, con `pub mod run; pub mod build_info;` y el resto `pub(crate)`. Copiar `[dependencies]` y `[target.'cfg(unix)'.dev-dependencies]` del agente a `crates/core/Cargo.toml` y mantener `[lints] workspace = true`. Mantener `#![cfg_attr(not(target_os = "linux"), allow(dead_code))]` en `lib.rs`.
- [ ] **Step 3: Reducir `apps/agent`** a `main.rs` de cuatro líneas (versión y `atenea_core::run::main()`), con `atenea-core` como única dependencia.
- [ ] **Step 4: Verificar que nada cambió.** Run: `cargo test -p atenea-core -p atenea-agent`. Expected: el mismo número de tests del Step 1, 0 fallos, sin tocar ninguna aserción. Run: `cargo clippy --workspace --all-targets -- -D warnings`. Expected: limpio.
- [ ] **Step 5: Comprobar que el binario no cambió de comportamiento:** `atenea-agent --version` imprime lo mismo que antes del cambio.
- [ ] **Step 6: Commit y PR** `refactor(core): el agente pasa a librería atenea-core`. El CI de `macos` y `windows` debe pasar: es el criterio de salida de la fase 1.

---

### Task 4: `TunDevice` desde descriptor y desde canales

**Files:**
- Modify: `crates/core/src/platform/tun.rs`
- Create: `crates/tunnel/src/fd.rs`; modify `crates/tunnel/src/lib.rs`
- Test: en `crates/core/src/platform/tun.rs` (`#[cfg(test)]`)

**Interfaces:**
- Produces:
  - `TunDevice::from_channels(name: &str, rx: tokio::sync::mpsc::Receiver<Vec<u8>>, tx: tokio::sync::mpsc::Sender<Vec<u8>>) -> TunDevice`, disponible en **todas** las plataformas (así se prueba en Linux).
  - `TunDevice::from_fd(name: &str, fd: std::os::fd::OwnedFd) -> io::Result<TunDevice>` en `cfg(unix)`, que delega en `atenea_tunnel::Tun::from_raw_fd`.
  - `TunDevice::recv`/`send`/`name` siguen igual. `recv` devuelve `Err(ErrorKind::BrokenPipe)` cuando el origen se cierra.
- Los canales se crean acotados (capacidad constante `CHANNEL_DEPTH: usize = 256`) por quien llama; `send` usa `try_send` y **descarta** el paquete si está lleno.

- [ ] **Step 1: Tests que fallan** (Review Focus 2 y 4):
  - `channel_tun_roundtrips_packets`: un paquete por `rx` sale por `recv` con los mismos bytes; `send` lo deja en `tx`.
  - `channel_tun_recv_reports_closed_when_sender_dropped`: al soltar el `Sender` de entrada, `recv` devuelve `ErrorKind::BrokenPipe`.
  - `channel_tun_drops_instead_of_growing_when_full`: con `tx` de capacidad 1 y sin consumidor, dos `send` seguidos devuelven `Ok` y el segundo no aumenta la cola (`tx.capacity() == 0` y no hay panic ni espera).
- [ ] **Step 2: Run** `cargo test -p atenea-core channel_tun` → FAIL, símbolos no definidos.
- [ ] **Step 3: Implementar** las tres variantes de `TunDevice` (`Native`, `Fd`, `Channels`) manteniendo el `cfg` actual; `from_fd` usa `atenea_tunnel::Tun::from_raw_fd` (única línea `unsafe`, en `crates/tunnel`, que ya permite `unsafe`) y registra el fd en el runtime de Tokio.
- [ ] **Step 4: Test de fd** `fd_tun_roundtrips_over_a_socketpair` (`cfg(unix)`): un `socketpair(AF_UNIX, SOCK_DGRAM)`; un extremo como `TunDevice::from_fd`, el otro escribe un paquete y `recv` lo lee. **Descartar si el fd de un socketpair no se comporta como un TUN** y decir por qué en el PR; el test de canales es el obligatorio.
- [ ] **Step 5: Run** `cargo test -p atenea-core -p atenea-tunnel` → PASS; `cargo clippy --workspace --all-targets -- -D warnings` limpio.
- [ ] **Step 6: Commit y PR** `feat(core): TunDevice acepta descriptor y canales`.

---

### Task 5: Backend `HostNetwork` móvil

**Files:**
- Create: `crates/core/src/platform/mobile.rs`
- Modify: `crates/core/src/platform/mod.rs` (declaración y reexportación para `target_os = "android" | "ios"` y `all(test, unix)`)
- Test: en `crates/core/src/platform/mobile.rs`

**Interfaces:**
- Produces:
  - `pub struct Network` que implementa `HostNetwork` y un `pub struct NetworkState { addrs: Vec<(IpAddr, u8)>, routes: Vec<String>, dns: Option<DnsConfig>, mtu: usize }`.
  - `Network::snapshot(&self) -> NetworkState`, clonado sin bloquear.
  - `supports_subnet_routing()` → `false`; `set_snat(...)` → `Err("subnet routing unsupported on mobile")`.
- Consumes: el trait `HostNetwork` (`crates/core/src/platform/mod.rs`) tal como está.

- [ ] **Step 1: Tests que fallan** (Review Focus 1):
  - `mobile_collects_link_routes_and_dns`: tras `configure_link(1280, &[(ip, 32)])`, `add_route("10.1.0.0/24")` y `set_dns(&dns)`, `snapshot()` devuelve esos valores.
  - `mobile_remove_route_and_clear_dns_reset_state`.
  - `mobile_rejects_subnet_routing`: `supports_subnet_routing()` es `false` y `set_snat` devuelve `Err`.
  - `mobile_never_runs_host_commands`: `cleanup()` devuelve `Ok(())` y no ejecuta procesos (el módulo no importa `std::process`).
- [ ] **Step 2: Run** `cargo test -p atenea-core mobile_` → FAIL.
- [ ] **Step 3: Implementar** `Network` guardando el estado tras un `Mutex`; `existing_routes` y `tunnel_routes` devuelven vacío. El error de `advertise_routes` lo da `run()` por `supports_subnet_routing()`, como en macOS: añadir en `run.rs` la comprobación para que `advertise_routes` con `Network` móvil falle al arrancar con un mensaje que nombre «móvil».
- [ ] **Step 4: Test de arranque:** `run_rejects_advertise_routes_on_mobile_backend` comprueba el mensaje.
- [ ] **Step 5: Run** `cargo test -p atenea-core` → PASS, igual cantidad de tests previos más los nuevos.
- [ ] **Step 6: Commit y PR** `feat(core): backend de red para móvil`.

---

### Task 6: Crate `atenea-mobile` con UniFFI

**Files:**
- Create: `crates/mobile/Cargo.toml`, `crates/mobile/src/lib.rs`, `crates/mobile/src/atenea_mobile.udl` (o macros de UniFFI, a elegir)
- Modify: `Cargo.toml` raíz (miembro); `crates/core/src/run.rs` para exponer un punto de entrada con TUN inyectado
- Test: `crates/mobile/tests/lifecycle.rs`

**Interfaces:**
- Produces, en `atenea-core`: `pub async fn run_with(path: PathBuf, tun: TunDevice) -> Result<(), String>`; `run(path)` pasa a llamarlo con `TunDevice::open(...)`.
- Produces, en `atenea-mobile` (nombres que usan las apps):
  - `pub struct MobileConfig { state_dir: String, config_toml: String }`
  - `pub fn start(config: MobileConfig, tun: Arc<TunChannels>) -> Result<Arc<Session>, MobileError>`
  - `Session::stop(&self)`, `Session::status(&self) -> StatusSnapshot` (`Stopped | Starting | Running | Failed(String)`), `Session::network_state(&self) -> NetworkSnapshot` (addrs, rutas, DNS, MTU de la Task 5).
  - `TunChannels::new() -> Arc<TunChannels>` con `push_packet(&self, Vec<u8>)` y `next_outbound(&self) -> Option<Vec<u8>>`, que el lado nativo usa para el `packetFlow` o el fd.
- `MobileError`: `AlreadyRunning`, `NotRunning`, `StateDirTooLong`, `InvalidConfig(String)`.

- [ ] **Step 1: Tests que fallan** (Review Focus 3 y 5), en `crates/mobile/tests/lifecycle.rs`:
  - `stop_without_start_is_a_noop_error`: `NotRunning`, sin colgarse.
  - `second_start_is_rejected`: `AlreadyRunning`; tras `stop`, un nuevo `start` funciona.
  - `state_dir_too_long_for_unix_socket_is_reported`: una ruta de 120 bytes da `StateDirTooLong`, no un fallo de `bind`.
  - `status_goes_failed_when_tun_closes`: al cerrar los canales, `status()` pasa a `Failed` o `Stopped` en menos de 5 s, sin quedarse en `Running`.
- [ ] **Step 2: Run** `cargo test -p atenea-mobile` → FAIL.
- [ ] **Step 3: Implementar.** El socket de IPC de `run` queda dentro de `state_dir` con un nombre corto (`a.sock`); `start` valida la longitud (límite 104 bytes). `Session` guarda el runtime de Tokio y un `watch` de estado; `stop` envía el equivalente a `Action::Stop` y espera con plazo.
- [ ] **Step 4: Opt-out de lints.** `crates/mobile/Cargo.toml` no hereda `[workspace.lints]` (UniFFI genera `unsafe`); comentar el motivo y enlazar ADR-035.
- [ ] **Step 5: Run** `cargo test -p atenea-mobile -p atenea-core`; `cargo clippy --workspace --all-targets -- -D warnings`. Expected: limpio y en verde.
- [ ] **Step 6: Generar y compilar los bindings** de ejemplo: `cargo run -p atenea-mobile --bin uniffi-bindgen generate --language kotlin` y `--language swift`. Expected: producen ficheros sin error; no se versionan.
- [ ] **Step 7: Commit y PR** `feat(mobile): crate atenea-mobile con API UniFFI`.

---

### Task 7: Spike Android (`VpnService`)

**Files:**
- Create: `apps/android/` (proyecto Gradle con Compose; `AteneaVpnService.kt`, `MainActivity.kt`), `scripts/mobile/android-build.sh`
- Modify: `docs/operations/movil-spike-resultados.md`

**Interfaces:**
- Consumes: `atenea_mobile` (Task 6) como `libatenea_mobile.so` (arm64-v8a y x86_64) con los bindings de Kotlin.
- Produces: una app de depuración instalable por `adb`, y los resultados del spike.

- [ ] **Step 1: Script de build** `scripts/mobile/android-build.sh`: `cargo ndk -t arm64-v8a -t x86_64 build -p atenea-mobile --release`, copia las `.so` a `apps/android/app/src/main/jniLibs/`, genera los bindings y ejecuta `./gradlew assembleDebug`. Sale con error si falta el NDK o el SDK, con un mensaje que dice cuál.
- [ ] **Step 2: Servicio.** `AteneaVpnService : VpnService` con servicio en primer plano; `Builder` con la IP, la ruta y el DNS leídos de `network_state()`; pasa el fd a `TunChannels` y arranca `start(...)`. La app muestra `status()`.
- [ ] **Step 3: Prueba en el emulador x86_64 y en un Android real** (el real, cuando el responsable lo conecte): instalar con `adb install -r`, activar la VPN y hacer **ping dentro del túnel contra `atenea-testpeer`** en este PC. El laboratorio de `tests/network-lab` o los helpers de `atenea-identity` generan la configuración firmada; elegir lo que funcione y anotarlo.
- [ ] **Step 4: Decidir `protect()` o `addDisallowedApplication`.** Probar primero excluir la propia app; si el túnel se cae a sí mismo o el coordinador no responde, añadir un `SocketHook` mínimo en `relay.rs` y `netwatch.rs`. Anotar cuál y por qué.
- [ ] **Step 5: Medir y anotar** (cada medida con fecha, dispositivo y versión de Android): ping dentro del túnel, tiempo de reconexión al pasar de Wi-Fi a datos, 30 minutos con pantalla bloqueada y con ahorro de batería, y consumo. **Anotar también lo que no se pudo medir.**
- [ ] **Step 6: Commit y PR** `feat(android): spike de VpnService con atenea-mobile`, con los resultados.

---

### Task 8: Puente SSH mínimo para iOS

**Files:**
- Create: `scripts/mobile/ios-build.sh`; ampliar `scripts/mobile/lib-mobile.sh` (`require_mac`, `with_lock`, `sync_tree`)
- Test: `tests/mobile/ios-build-check.sh`, con un `ssh` y un `rsync` de mentira en `tests/mobile/fakebin/`

**Interfaces:**
- Produces: `scripts/mobile/ios-build.sh [--check] [--scheme S] [--configuration Debug]`. Lee `ATENEA_MAC_SSH` (obligatoria, sin valor por defecto). Con `--check` solo hace el preflight. Imprime la ruta del artefacto y su SHA-256 en la última línea.

- [ ] **Step 1: Test que falla** `ios-build-check.sh` con herramientas simuladas:
  - sin `ATENEA_MAC_SSH` → sale con código distinto de 0 y el mensaje nombra la variable;
  - `ssh` simulado que falla → error «Mac no responde» sin lanzar `rsync`;
  - sin `xcodebuild` en el Mac simulado → error que lo nombra;
  - con todo correcto, `--check` sale con 0 y no ejecuta `xcodebuild`;
  - dos ejecuciones simultáneas: la segunda falla por el bloqueo.
- [ ] **Step 2: Run** `bash tests/mobile/ios-build-check.sh` → FAIL.
- [ ] **Step 3: Implementar.** Preflight: `ssh` responde, `xcodebuild -version`, `rustc` instalado en el Mac, espacio libre. Bloqueo con `mkdir` atómico en el Mac. `rsync` del árbol limpio (`git ls-files`) a un directorio temporal del Mac. Compilar `atenea-mobile` para `aarch64-apple-ios` y empaquetarlo como XCFramework; `xcodebuild` con firma automática. **Solo compilaciones de desarrollo**: el script no sube nada.
- [ ] **Step 4: Run** `bash tests/mobile/ios-build-check.sh` → PASS; `shellcheck scripts/mobile/*.sh` limpio.
- [ ] **Step 5: Comprobar en el Mac real** `ATENEA_MAC_SSH=… scripts/mobile/ios-build.sh --check`. Expected: sale con 0 si el Mac cumple el preflight. Anotar el resultado, incluidos los fallos (sesión de Xcode, Rust ausente).
- [ ] **Step 6: Commit y PR** `feat(movil): puente SSH para compilar iOS en el Mac`.

---

### Task 9: Spike iOS (extensión de túnel)

**Files:**
- Create: `apps/ios/` (proyecto Xcode: app SwiftUI y extensión `PacketTunnelProvider`), App Group y entitlements
- Modify: `docs/operations/movil-spike-resultados.md`, `docs/architecture/ADR-035-cliente-movil.md`

**Interfaces:**
- Consumes: el XCFramework de `atenea-mobile` (Task 8) y sus bindings de Swift; los identificadores y el Team ID del responsable.
- Produces: la medición de memoria y vida del túnel, y la decisión de cómo leer paquetes.

**Requiere antes:** cuenta de Apple Developer, Team ID, App IDs con *Network Extension* y *App Groups*, iPhone real y sesión de Xcode (responsable).

- [ ] **Step 1: Proyecto.** App con un interruptor y `PacketTunnelProvider : NEPacketTunnelProvider`. `startTunnel` crea `TunChannels`, llama a `start(...)` y aplica `network_state()` con `setTunnelNetworkSettings`. El bucle de `packetFlow` empuja paquetes con `push_packet` y escribe los de `next_outbound`.
- [ ] **Step 2: Instalar en el iPhone real** compilando con el puente (Task 8).
- [ ] **Step 3: Medir la memoria de la extensión con el motor real**, con Instruments y `os_proc_available_memory()` registrando el pico en arranque, con tráfico y tras una hora. Registrar el valor y el modelo de iPhone.
- [ ] **Step 4: Decidir la lectura de paquetes:** callbacks de `packetFlow` o descriptor interno del socket. Anotar cuál se usó, el rendimiento medido y si hay motivo para no subirlo a TestFlight.
- [ ] **Step 5: Probar ping dentro del túnel**, cambio de Wi-Fi a datos, bloqueo de pantalla durante 30 minutos y reanudación. Anotar lo que no se pudo medir.
- [ ] **Step 6: Commit y PR** `feat(ios): spike de extensión de túnel con atenea-mobile`, con los resultados.

---

### Task 10: Puerta de la fase 2

**Files:**
- Modify: `docs/architecture/ADR-035-cliente-movil.md`, `docs/superpowers/specs/2026-12-02-movil-design.md`
- Create: `docs/superpowers/plans/` (esbozo de los planes de las fases 3 a 6, no el plan completo)

- [ ] **Step 1: Rellenar las secciones «pendiente del spike»** del ADR con las mediciones de las Tasks 7 y 9: umbral de memoria, lectura de paquetes, `protect()` o exclusión, versiones mínimas de iOS y Android.
- [ ] **Step 2: Escribir el veredicto** conforme al orden del diseño: (1) el motor cabe en la extensión; (2) cabe recortándolo; (3) modo reducido en iOS; (4) iOS fuera de la beta. Cada opción con los números que la justifican.
- [ ] **Step 3: Actualizar el diseño** con lo medido y con los testers (~5, todos con iPhone y algunos con Android): canal de TestFlight a decidir en el plan de la fase 6.
- [ ] **Step 4: Listar lo que no se probó** y lo que el responsable debe decidir antes de la fase 3.
- [ ] **Step 5: Commit y PR** `docs(movil): resultados de la fase 2 y puerta de decisión`. **Parar: el siguiente plan se escribe con el veredicto aprobado.**

---

## Self-review (hecho al escribir)

- **Cobertura del diseño:** fase 0 → Task 1; fase 1 → Tasks 3, 4, 5, 6 (librería, TUN inyectable, backend móvil, FFI) y Task 2 (línea base); fase 2 → Tasks 7, 8 y 9, con la puerta en la Task 10. Las fases 3 a 6 quedan fuera a propósito y se dicen arriba.
- **Hueco asumido:** el alta con código de unión vive hoy en `apps/cli`, no en `atenea-core`. Moverla a una librería compartida es trabajo de la fase 4 y su plan lo cubre; los spikes usan una configuración generada por el laboratorio.
- **Tipos coherentes:** `TunChannels` (Task 6) es el contenedor nativo; `TunDevice::from_channels` (Task 4) es el origen del motor; `NetworkState` (Task 5) sale como `NetworkSnapshot` en la FFI (Task 6). `ATENEA_MAC_SSH` es la única variable del puente.
- **Proporción:** el plan es más largo que el diseño pero cada tarea lleva firmas, tests y comandos, no cuerpos de funciones.
