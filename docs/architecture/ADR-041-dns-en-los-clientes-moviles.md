<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-041: DNS en los clientes móviles: los servidores de la red resuelven todo mientras el túnel está activo

- **Estado:** **Aceptado** el 2026-12-11: el responsable decide mantener el comportamiento actual de los clientes móviles y dejarlo documentado. Es una divergencia deliberada de ADR-007 §5 y ADR-008 §2 (que valen para Linux, macOS y Windows). **Sin medir en dispositivo** (ver «Sin comprobar»).
- **Relacionados:** [ADR-007](ADR-007-subredes-dns-privilegios.md) §5 (DNS dividido), [ADR-008](ADR-008-clientes-windows-macos.md) §2, [ADR-035](ADR-035-cliente-movil.md) §4.

## Contexto

La red define servidores DNS (direcciones alcanzables por el túnel) y **dominios** (`dns.servers`, `dns.domains` en la configuración firmada). En el escritorio el agente los aplica como **DNS dividido** y nunca captura el DNS general: Linux con `systemd-resolved` por enlace y sin `~.` (ADR-007 §5), macOS con ficheros `/etc/resolver/<dominio>` y Windows con reglas NRPT (`Add-DnsClientNrptRule`). Solo los nombres de los dominios de la red van a los servidores de la red.

En móvil no hay órdenes del sistema: la capa nativa lee `network_state()` y declara direcciones, rutas, DNS y MTU al crear el túnel (ADR-035 §4). Hoy lo hace así:

| Plataforma | Qué declara | Dónde |
|---|---|---|
| iOS | `NEDNSSettings(servers: dnsServers)` y `searchDomains = dnsDomains`; **no** fija `matchDomains` | `apps/ios/Tunnel/PacketTunnelProvider.swift` (`tunnelSettings`) |
| Android | `addDnsServer` por servidor y `addSearchDomain` por dominio | `apps/android/.../AteneaVpnService.kt` (al montar el `VpnService.Builder`) |

`searchDomains` solo completa nombres cortos (`host` → `host.lab.internal`); no limita qué consultas van a esos servidores. Con `matchDomains` sin fijar, iOS aplica los servidores del túnel a todas las consultas mientras el túnel está activo (comportamiento descrito por la documentación de `NEDNSSettings`; no medido aquí). La API de Android (`VpnService.Builder`) no tiene un equivalente a los dominios de enrutamiento: solo `addSearchDomain`, así que no podría hacer DNS dividido aunque se quisiera.

Con DNS vacío en la red, ninguna de las dos plataformas toca el DNS del teléfono.

## Decisión

Se mantiene: **en móvil, si la red define servidores DNS, estos pasan a ser el resolvedor del teléfono mientras el túnel esté activo**, y los dominios de la red se declaran como dominios de búsqueda. No se fija `matchDomains` en iOS ni se intenta emular el DNS dividido en Android.

La razón es la paridad: la plataforma que no tiene dominios de enrutamiento (Android) fija el comportamiento mínimo común, y dos clientes móviles con semánticas distintas en una función de red complican el soporte sin una necesidad probada. Cambiarlo no exige formato firmado nuevo ni migración.

## Consecuencias

- **Privacidad.** Con el túnel activo, las consultas DNS de todo el teléfono viajan por el túnel hasta los servidores de la red, que ven los nombres consultados. En el escritorio solo los ven para los dominios de la red. El operador de esos servidores debe ser de confianza para esa visibilidad.
- **Requisito operativo.** El servidor DNS de una red usada desde móvil debe resolver también nombres públicos (recursivo o con reenvío). Si solo es autoritativo para `lab.internal`, la navegación del teléfono falla mientras el túnel esté activo. En Linux, macOS y Windows ese mismo servidor basta, porque solo reciben los dominios de la red.
- **Disponibilidad.** Si el servidor DNS no es alcanzable por el túnel (par caído, ruta no aprobada), el teléfono pierde la resolución general, no solo la de la red.
- **Documentación de operación.** «DNS dividido» describe el escritorio. Las guías no deben prometerlo para móvil (`docs/operations/e2e-movil.md` registra el contenido de `network_state`, no el efecto en el resolvedor del sistema).
- **Código.** Un comentario junto a cada declaración remite a este ADR, para que nadie «corrija» una plataforma sin tocar la otra.

## Sin comprobar

- Que iOS enrute todas las consultas con `matchDomains` sin fijar, y cómo reacciona al cambiar el servidor con el túnel activo (la extensión reaplica la red si el motor la cambia): sin ejecutar en dispositivo.
- El efecto exacto de `addDnsServer` en cada versión de Android (qué aplicaciones lo usan según la red por defecto y `addDisallowedApplication`): sin medir.
- Si hay servidores DNS en la red piloto que resuelvan nombres públicos.

## Alternativas descartadas

| Opción | Motivo |
|---|---|
| `matchDomains = dnsDomains` en iOS (DNS dividido) | Daría la misma semántica que el escritorio, pero Android no puede imitarla: dos comportamientos distintos entre los clientes móviles. Queda como la salida natural si se pide DNS dividido en iOS. |
| Resolvedor local propio en el túnel (reenviar solo los dominios de la red) | Un componente nuevo en una extensión con poca memoria (ADR-035, resultado del spike: ~6,6 MB medidos), sin una necesidad medida. Fuera de alcance, como la resolución de nombres de dispositivo (ADR-007 §5). |
| Ignorar el DNS de la red en móvil | Los nombres internos (`lab.internal`) dejarían de resolverse desde el teléfono, que es lo que la red declara querer. |

## Cuándo revisarlo

Si un servidor DNS de una red no resuelve nombres públicos y hay que usar la red desde móvil, si se pide DNS dividido en iOS, o si Android ofrece dominios de enrutamiento en `VpnService.Builder`.
