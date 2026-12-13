# Integración continua: en pull requests, en push a main y a demanda

- **Estado:** la CI **corre en los pull requests contra `main`**, **en cada push a `main`** (solo los jobs de Linux, abajo) y a demanda. No corre semanalmente. Antes (decisión del responsable de 2026-10-28) no corría al hacer push porque la CI completa tardaba demasiado en cada cambio; desde 2026-12-08 el push a `main` corre una versión ligera (`check`, `panel` y `supply-chain`, ~5 min en runners Linux), a elección del responsable. Se reactivó en pull requests (2026-11-11) porque `main` exige el check `check` y, sin él, ningún PR podía integrarse.
- **Cómo lanzarla a mano:** *Actions → CI → Run workflow* en GitHub, o `gh workflow run CI` (con `--ref` para otra rama). Como el disparo manual no tiene base de comparación, corre **todos** los jobs; en un pull request, los de plataforma y el de infraestructura corren solo si el cambio los necesita (ver «Filtro por rutas»). En un push a `main` no corren nunca: el job `changes` se omite y con él macOS, Windows, escritorio e `infra`.

## Jobs

| Job | Obligatorio para `main` | Duración medida (2026-10-28, una ejecución) |
| --- | --- | --- |
| `changes` | no | segundos |
| `check` | **sí**; corre en cada pull request y en cada push a `main` | ~4,5 min |
| `panel` | no | ~1 min |
| `supply-chain` | no | ~1 min |
| `macos` | no | 3,9 min |
| `windows` | no | 4,2 min |
| `desktop-macos` | no | 3,4 min |
| `desktop-windows` | no | 4,7 min |
| `infra` | no | 20,7 min (2026-11-16: 4,7 min de imágenes, 14,9 min de ensayo) |
| `android` | no | sin medir (pruebas de ciclo de vida de JVM; compila el motor del anfitrión para los enlaces de Kotlin) |
| `ios` | no | sin medir (`swift test` de la lógica de la extensión de túnel) |

Los jobs de plataforma corren en paralelo: la ejecución completa tarda lo del más lento (~21 min con `infra`, ~8 min sin él).

## Qué cubre y qué no el push a `main`

- **Un push a `main` ejecuta `check`, `panel` y `supply-chain`.** Detecta un `main` roto por una fusión o por un push directo (también cuando el PR pasó antes y `main` cambió debajo), y las advisories nuevas de `cargo deny` y `pnpm audit` en cuanto llega un cambio. No ejecuta macOS, Windows, escritorio ni `infra`: un cambio nativo, de escritorio o de infraestructura solo se prueba en su pull request (con el filtro por rutas) o a mano. **Antes de publicar un release, lanza la CI completa** (`gh workflow run CI --ref main`) y siempre que se toque código nativo fuera de un PR.
- **Advisories nuevas sin cambios.** La ejecución semanal que las detectaba sin que cambiara el repositorio no existe: `cargo deny`, `pnpm audit` y `govulncheck` (el job `desktop` de Linux, para el módulo Go) corren en PRs, en pushes a `main` (los dos primeros) y a demanda. Si pasa mucho tiempo sin cambios, lanzar la CI de vez en cuando por este motivo.
- **Protección de `main`.** El check requerido `check` lo publica el pull request. Con `strict` activado, un PR atrasado respecto a `main` debe actualizarse (y la CI vuelve a correr) antes de integrarse.
- **`release.yml` no cambia:** se dispara por tag `v*` y construye por su cuenta; no depende de esta CI, así que un release no prueba lo que la CI no hubiese comprobado antes.
- Comprobación local equivalente a `check`: `scripts/check.sh` (sin la integración con PostgreSQL, que CI ejecuta como otro paso del mismo job). `scripts/check.sh --completo` añade esa integración, `cargo deny` y `pnpm audit` (job `supply-chain`) y `govulncheck` (job `desktop` de Linux): necesita Docker (o `ATENEA_ONE_TEST_DATABASE_URL`), red y `cargo-deny` y Go instalados, y falla si falta algo. Lo de macOS, Windows, el resto de escritorio e `infra` solo corre en CI.

## Filtro por rutas

`scripts/ci-changes.sh` decide qué jobs de plataforma, de móvil y de infraestructura necesita un cambio, y `tests/ci/changes.sh` (parte de `check.sh`) prueba sus reglas. En un pull request compara con la base del PR; con `workflow_dispatch` devuelve siempre «todo». Reglas: *nativo* = `apps/agent/`, `apps/cli/`, `crates/`, `packaging/`, `tests/macos/`, `tests/windows/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, este workflow y el propio script; *escritorio* = `apps/desktop/`, `crates/windows/`, `rust-toolchain.toml`, este workflow y el script; *móvil* = `apps/android/`, `apps/ios/`, `apps/mobile/`, `crates/mobile/`, `scripts/mobile/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, este workflow y el script; *infraestructura* = `infra/`, `deploy/`, `tests/infra/`, `apps/control-plane/migrations/`, este workflow y el script. Ante la duda (sin base, evento desconocido) ejecuta todo.

## Job `infra`

Ejecuta `tests/infra/run.sh`, el ensayo de Ansible, Compose y OpenTofu en un nodo Debian con systemd, privilegiado, sin red y con su propio Docker (el stack completo, las migraciones, HTTPS tras HAProxy y Caddy, actualización con rollback, relay con STUN, secretos y OpenTofu). `tests/infra/preparar-imagenes.sh` prepara antes lo que ese ensayo exige ya existente: la imagen del nodo, las tres imágenes propias y la de herramientas construidas desde el árbol del PR, y las imágenes de terceros por los digests de `deploy/compose/prod/compose.yaml`. El job libera disco del runner y la caché de construcción antes del ensayo y no bloquea `main`. Antes de esta fecha el ensayo solo se ejecutaba a mano en un equipo local.

## Límites

- `macos`, `windows`, los de escritorio, `android`, `ios` e `infra` no bloquean `main` aunque se lancen.
- Lo nativo de Android e iOS solo se prueba en su lógica de ciclo de vida (`TunnelLifecycle` en Kotlin, `StopSignal` e `Ipv4Plan` en Swift): el servicio, la extensión y el puente con el motor se siguen probando a mano en el dispositivo.
- Sin caché de compilación (no se ha medido su efecto).
- La aceptación privilegiada de macOS y Windows se ejecuta solo en runners desechables, nunca en un equipo real.
