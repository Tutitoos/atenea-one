# Releases verificables — fase 9

Un release es el manifiesto Ed25519 de ADR-009 §6, no una etiqueta Docker.
La clave de releases **no es la raíz** de configuración de ADR-005. El
responsable debe decidir su identidad, custodia y canal de distribución de la
clave pública antes de publicar. No hay clave real ni clave privada de prueba en
el repositorio; las pruebas generan claves efímeras fuera del árbol.

## Cuándo se publica una versión

Una versión no sale con cada cambio ni con cada fase de un ADR. Los cambios se integran en `main` con su CI y quedan sin publicar hasta que se dé una de estas dos situaciones:

- **Un arreglo crítico:** una vulnerabilidad, una pérdida o corrupción de datos, una caída del servicio o una regresión grave en los equipos que ya usan el producto.
- **Muchos cambios acumulados** que los usuarios vean o necesiten (funciones nuevas, correcciones de comportamiento, cambios de compatibilidad), de modo que publicar compense el trabajo de verificar y desplegar.

No hay umbrales numéricos ni plazos mínimos: el responsable decide caso por caso. Los cambios que solo tocan pruebas, CI, documentación o herramientas internas no justifican por sí solos una versión, y tampoco un arreglo menor que afecte a pocos equipos. Publicar y desplegar requieren siempre una orden expresa del responsable, y cada versión sigue el procedimiento de las secciones siguientes (verificación firmada incluida).

## Ensayo local sin red

Requisitos ya instalados: Python 3.11+, OpenSSL 3 con Ed25519, Docker Linux con
cgroup v2, imágenes `atenea-one-lab`, `atenea-one-infra:local`,
`atenea-one/{control-plane,coordinator,relay}:local`, volúmenes `atenea-one-lab-target`
y `atenea-one-cargo-registry`. No se instala ninguna herramienta externa de SBOM o
firma. El ensayo no usa syft, cosign, minisign ni cargo-cyclonedx.

```sh
# dist/ debe estar vacío o no existir; archivar el ensayo anterior, no mezclarlo.
bash tests/release/run.sh
```

El runner compila los cinco binarios Linux con Rust 1.99.1 ya instalado,
`CARGO_BUILD_JOBS=2`, `--offline --locked` y Docker `--network none`. Los binarios
imprimen `nombre versión (commit)` con `--version`/`-V`; sin
`ATENEA_ONE_BUILD_COMMIT` una compilación de desarrollo informa `unknown`.
La versión del release se toma de `apps/cli/Cargo.toml`; la comprobación de los
cinco ejecutables impide mezclar versiones de los paquetes. El commit se toma
de HEAD. **El ensayo admite el árbol de trabajo sin commit**: demuestra el
mecanismo con las fuentes actuales, no certifica que un árbol modificado sea
idéntico a HEAD. Los runners construyen el checkout del commit del evento.

`build-local.sh` reutiliza las imágenes runtime locales, copia los ejecutables
recién compilados y añade `org.opencontainers.image.revision`. Conserva el panel
y las capas de las bases locales: **no demuestra una recompilación del panel**.
Las imágenes originales no se retaggean ni borran. Los tres Dockerfile de
`deploy/images/` también reciben `ARG ATENEA_ONE_BUILD_COMMIT`, lo propagan al
compilador y etiquetan la revisión para las compilaciones completas del runner.
En local se ensaya el corte offline mediante Dockerfiles efímeros; no se ejecutan
las etapas npm/pnpm de los Dockerfile completos, que podrían necesitar red.

Se construye un `.deb` real con compresión xz mediante
`packaging/deb/build.sh`. Su control contiene `Version` y `X-Atenea-Commit`.
`tests/packaging/run.sh --release DIST COMMIT` instala exactamente ese `.deb`
en Debian con systemd, comprueba el commit/versiones de los dos binarios
instalados y la unidad. No inicia el servicio: la configuración privada aún no
existe. La base de infraestructura no incluye systemd-resolved; no se descarga.
Este modo no sustituye el ensayo completo de DNS/TUN de `tests/packaging/run.sh`
sin argumentos, ni afirma haberlo repetido.

**No se fabrican `.pkg` ni el instalador de Windows en local.** Esos instaladores se
construyen en sus runners. El `.pkg` contiene
`/usr/local/share/atenea-one/BUILD-INFO.json`; el `.exe` de Windows lleva `BUILD-INFO.json` en `%ProgramFiles%\Atenea One`.
Los runners comprueban `--version` antes de empaquetar y adjuntan binarios,
metadatos y SBOM de cada plataforma. Es posible aportar esos ficheros a `dist/`
antes de generar el manifiesto. No copiar paquetes de otro commit ni añadir
ficheros después de firmar.

**Nombres de los artefactos publicados:** `atenea-one-<componente>-<versión>-<os>-<arq>.<ext>` con `os` en `linux`, `macos`
o `windows` y `arq` en `amd64` o `arm64` (`atenea-one-cli-<v>-linux-<arq>.deb`, `atenea-one-<v>-macos-<arq>.pkg`,
`atenea-one-<v>-windows-amd64.exe`: instalador único de Windows con cliente, agente, aplicación de escritorio y Wintun, ADR-023; el job `suite-windows` lo construye sin recompilar, lo instala, actualiza y desinstala en un runner desechable y lo atesta). `atenea-one.deb` es una copia del
`.deb` del CLI con nombre estable, para la instalación de una línea del sitio; entra en el manifiesto y en la atestación como cualquier otro fichero. El alias `atenea.deb` de versiones anteriores ya no se publica (ADR-042).

**Paquetes de escritorio** (`packaging/desktop/`, ver [instalacion-escritorio.md](instalacion-escritorio.md)): el job
`desktop` del workflow de release construye en cada sistema el binario de producción, lo prueba con la prueba de humo,
genera `atenea-one-desktop-<v>-linux-<arq>.deb`, `atenea-one-desktop-<v>-linux-<arq>.rpm` y `atenea-one-desktop-<v>-macos-<arq>.dmg`,
los instala (el DMG se monta), los arranca y los ateste. En Windows no hay paquete propio: el ejecutable probado se sube como
artefacto **interno** `desktop-bin-Windows` (junto al `native-bin-Windows` del cliente y el agente) y entra en el instalador
único; el job deja allí solo el inventario Go y la identidad. `manifest.py` ata cada
paquete al SBOM Go de su sistema (no al de Rust) y comprueba la identidad del `.deb` (acepta `control.tar.gz`, que es lo
que produce nfpm, además de `control.tar.xz`). `tests/release/test_desktop_manifest.py` (en `scripts/check.sh`) cubre
ese contrato con artefactos sintéticos. **Sin firma de desarrollador ni notarización.** El `.deb` y el `.rpm` salen
reproducibles byte a byte con `SOURCE_DATE_EPOCH` en una prueba local; el DMG y el instalador de Windows **no** se
afirman reproducibles. Sin AppImage (ver la guía). El job `assemble` descarga solo los artefactos de release (no la interfaz
intermedia `desktop-ui`, que una primera ejecución del workflow mezcló en `dist/` y habría roto la firma) y **ensaya el
manifiesto** con una clave efímera sobre una copia de `dist/` (crear y verificar), de modo que un `workflow_dispatch`
detecta antes de un tag lo que haría fallar a `publish`. Ese ensayo no firma nada real.

**Instalador único de macOS** ([ADR-022](../architecture/ADR-022-instalar-el-cliente-con-la-aplicacion.md)): el job
`suite-macos` reempaqueta, sin recompilar, el `.pkg` del cliente y la aplicación ya probados (`packaging/macos/build-suite-pkg.sh`) en
`atenea-one-<v>-macos-<arq>.pkg`, lo comprueba (`check-suite-pkg.sh`: `postinstall` idéntico al del repositorio, versiones,
firma ad hoc de la aplicación, todo propiedad de root) y lo ateste. `manifest.py` lo ata al SBOM Rust **y** al Go de macOS.
`tests/macos/test_suite_pkg.py` cubre el constructor. **Sin firma de desarrollador ni notarización.** **Ensayado** el 2026-11-04 con
`workflow_dispatch` sobre `main` (sin publicar): `suite-macos` y `assemble` (manifiesto de ensayo) pasaron y el `.pkg` descargado
pasa `check-suite-pkg.sh` fuera de CI. **Publicado** en la `v0.1.15` e instalado en un Mac real con las redes conectadas; con un perfil vacío la aplicación abre su ventana y crea `first-run.json` (ver [v0.1.15](v0.1.15.md) §5). **Sin comprobar:** el aspecto de esa ventana.

El runner deja `dist/` (ignorado por Git), elimina claves temporales, contenedores
y etiquetas propias. Conserva los volúmenes de compilación y la caché normal de
BuildKit; no ejecuta prune ni toca recursos de otros ensayos. Las claves efímeras
se eliminan tras verificar: ese manifiesto no es una atestación de producción
reutilizable ni debe distribuirse como tal.

## SBOM e identidad de las imágenes

`scripts/release/sbom.py` produce CycloneDX **1.5 JSON** y comprueba sus campos
obligatorios, identidades únicas, hashes y referencias de dependencias:

- Rust: `cargo metadata --offline --locked --format-version 1 --filter-platform <triple>`,
  junto con `Cargo.lock`, aporta nombres, versiones, checksums SHA-256 del registro,
  expresiones de licencia declaradas y grafo de dependencias. **Un SBOM por
  objetivo** (`atenea:target`) y **solo producción**: se parte de los paquetes
  que se distribuyen (`--root`) y no se siguen aristas exclusivas de desarrollo
  (`dev-dependencies`). Los crates locales no tienen checksum de registro. Es el
  grafo resuelto para ese triple, no una afirmación de que todas las features se
  enlacen en cada ejecutable. El SBOM de Windows añade **Wintun** (`--wintun`;
  versión y SHA-256 salen de `packaging/windows/get-wintun.ps1`, que es quien lo
  verifica al instalar) y el de Linux las **dependencias de ejecución del `.deb`**
  (`--deb-depends`, de `packaging/deb/build.sh`; sin versión resuelta: son
  restricciones). La cadena de herramientas queda en `BUILD-INFO.json`.
- Go (aplicación de escritorio): `go list -deps -tags production` del módulo `apps/desktop`, ejecutado **en cada runner**,
  da los módulos que se enlazan en ese binario para ese sistema operativo (por eso hay **un SBOM por sistema**,
  `go-desktop-<Linux|macOS|Windows>.cdx.json`, con `atenea:target` = `GOOS/GOARCH`). Cada componente lleva su
  `purl` y el hash de `go.sum` (`go:sum`, que es el `h1:` de Go, no un SHA-256 hexadecimal) y se rechaza un módulo que no
  esté en `go.sum`. No incluye la biblioteca estándar ni las bibliotecas nativas (GTK, WebKit, WebView2, Cocoa), que no
  son módulos Go; el compilador queda fuera del SBOM. No inventa licencias.
- Panel: parser propio del lock pnpm v9, sin ejecutar pnpm; incluye versiones,
  integridades SHA-512/SHA-256 y dependencias/optionalDependencies de snapshots.
  No inventa licencias ausentes del lock; se consulta el inventario de licencias
  del proyecto por separado. Otro formato de lock requiere adaptar el parser.
- Imágenes: `docker create --network none` + `docker export`, leyendo
  `/var/lib/dpkg/status`, `status.d` de distroless o `/lib/apk/db/installed`.
  Añade hashes de ejecutables regulares en los directorios binarios; los
  ejecutables sin metadata declaran `unversioned`, no una versión inventada.
  Los componentes Rust/panel de una imagen se vinculan también por sus SBOM
  de fuentes en el manifiesto. No descarga ni arranca la imagen para inventariar.

`scripts/release/images.py` requiere exportación Docker con layout OCI
(`index.json` y `blobs/`). Conserva el archivo Docker y extrae **los bytes del
manifiesto OCI real** de la plataforma y las capas observadas en Docker. Distingue:

- `id`: ID observado por Docker (según el motor puede identificar el índice
  containerd, no necesariamente la configuración);
- `config_digest`: digest de la configuración referida por el manifiesto;
- `manifest_digest`: digest del manifiesto de la plataforma exportado, verificado
  contra el blob del archivo OCI; no es un hash inventado a partir de una etiqueta;
- `registry_digest`: `null` en el `images.json` de `dist/` (el del artefacto
  `release-unsigned`, que **nunca se reescribe**). El job protegido calcula
  `repositorio@sha256:…` tras el push, lo guarda fuera de `dist/` y
  `manifest.py create --registry-digests` lo incorpora solo al manifiesto firmado.
  Puede ser un índice de registro, distinto del manifiesto de plataforma local.
  Para desplegar use esta referencia completa por digest, nunca el ID como si
  fuera digest de registro. `verify.sh` exige que `images.json` sea idéntico al
  de `release-manifest.json` salvo ese campo (que firma el manifiesto).

Hasta la 0.1.20 `publish` reescribía `images.json` con los digests, así que el
del artefacto no coincidía con el firmado (su SHA-256 y su contenido diferían
solo en `registry_digest`) y había que reconstruirlo a mano. Desde esta
corrección, para verificar con `verify.sh` el `dist/` completo basta descargar `release-unsigned`
y añadir `release-manifest.json`, su `.sig`, `SHA256SUMS` y su `.sig` del release, sin
reconstruir nada. Ese artefacto del workflow caduca (90 días por defecto); lo que se descarga del propio release se verifica
con `--published` (ver «Verificar un release publicado»).

## Firmar y verificar con clave aportada

Conservar la clave privada fuera del repo y pasarla por fichero con permisos
restrictivos. `SOURCE_DATE_EPOCH` es obligatorio al crear el manifiesto: su fecha
UTC depende solo de ese valor. La serialización JSON y el orden de hashes son
estables para los mismos ficheros de entrada; **no se afirma reproducibilidad
bit a bit de compiladores, instaladores o archivos Docker**.

```sh
export ATENEA_ONE_BUILD_COMMIT=$(git rev-parse HEAD)
export SOURCE_DATE_EPOCH=$(git show -s --format=%ct HEAD)
# Con dist/ ensamblado y, si procede, los paquetes de los runners ya presentes:
python3 scripts/release/manifest.py create dist /ruta/privada/release.key "$ATENEA_ONE_BUILD_COMMIT" 0.1.0
bash scripts/release/verify.sh dist /ruta/confiable/release.pub "$ATENEA_ONE_BUILD_COMMIT" 0.1.0
```

La firma binaria es `release-manifest.json.sig`, Ed25519 con
`openssl pkeyutl -rawin`. El verificador exige una clave Ed25519 externa, la
versión y el commit **esperados por el consumidor**, verifica primero la firma y
luego todos los tamaños/SHA-256 de artefactos y SBOM, identidades de SBOM y
BUILD-INFO, identidad del control Debian y del ZIP, digests de imágenes y
`SHA256SUMS`. Rechaza ficheros extra, rutas fuera de dist y enlaces simbólicos.
No ejecute Python con `-O`/`PYTHONOPTIMIZE`: el comprobador lo rechaza.

`SHA256SUMS` se deriva de los hashes firmados; no incluye el propio manifiesto ni
su firma (evita una referencia circular). Cambiarlo también hace fallar la
verificación. Desde la versión posterior a la 0.1.29 lleva además su propia firma,
`SHA256SUMS.sig` (Ed25519, la misma clave y la misma operación `openssl pkeyutl -rawin`
que el manifiesto), para quien compruebe sumas sin ejecutar `verify.sh`:

```sh
openssl pkeyutl -verify -pubin -rawin -inkey /ruta/confiable/release.pub -in SHA256SUMS -sigfile SHA256SUMS.sig
sha256sum -c SHA256SUMS --ignore-missing
```

La clave es la misma para los dos ficheros: el contenido de un fichero de sumas no puede ser un manifiesto JSON válido
ni al revés, así que una firma no sirve para el otro. `verify.sh` sin `--published` exige ambas firmas. La clave
pública recibida junto al artefacto **no es confianza**: obtenga su huella por un canal independiente controlado por el
responsable.

Un token hardware compatible con Ed25519 **no está adoptado**: el responsable aceptó
la custodia de laboratorio (ADR-005, 2026-12-15) y el firmante externo de ADR-043 permite
adoptarlo después. El fichero actual no se sustituye por
una clave de raíz, ni se inventa un provider PKCS#11: tras elegir token/provider
se deberá adaptar exclusivamente la operación de firma y ensayar su semántica
raw Ed25519. La verificación por clave pública seguirá siendo independiente.

## Verificar un release publicado

El release de GitHub solo lleva los instaladores (`.pkg`, `.dmg`, `.deb`, `.rpm`, `.exe`), `SHA256SUMS` y su firma
(desde la versión posterior a la 0.1.29), `release-manifest.json` y su firma. En las versiones anteriores `SHA256SUMS`
**no iba firmado**: quien sustituya un instalador en el release sustituye también ese fichero, así que
`sha256sum -c SHA256SUMS` no prueba procedencia sin la firma de arriba. Lo firmado desde siempre es `release-manifest.json`,
que lista el tamaño y el SHA-256 de cada
fichero del release; `--published` lo usa sin necesitar los ficheros que no se publican (SBOM, imágenes, `BUILD-INFO.json`):

```sh
# DESCARGAS: un directorio que contenga solo lo descargado (los instaladores elegidos, release-manifest.json y su .sig).
bash scripts/release/verify.sh --published DESCARGAS /ruta/confiable/release.pub COMMIT_DEL_TAG VERSION
```

Con `--published`, `verify.sh` verifica la firma Ed25519 del manifiesto y su identidad (commit y versión esperados) igual que
sin ella; después comprueba el tamaño y el SHA-256 de cada fichero del manifiesto que esté en el directorio e ignora los que
faltan (no se descargaron). Falla si hay algún fichero que no figure en el manifiesto (salvo `SHA256SUMS`, su firma, el propio
manifiesto y su firma), si `SHA256SUMS` difiere del derivado del manifiesto, si `SHA256SUMS.sig` está y no es válida (las
versiones anteriores no la tienen y se aceptan sin ella) o si no se verificó ningún artefacto. Imprime los ficheros
verificados.

Los datos de confianza deben obtenerse fuera del release: la clave pública del responsable, por un canal independiente (la que
viaja junto al instalador no es confianza), el commit del tag (`git rev-parse vVERSION^{commit}` en una copia del repositorio) y
la versión. El script sale del mismo tag (`scripts/release/`, con `sbom.py`) si ese tag ya incluye `--published`; en un release
anterior a este modo sirve el de `main`, porque el manifiesto no cambia de formato. Hacen falta Python 3.11 o posterior y
OpenSSL 3 con Ed25519. Lo que `--published` no comprueba (SBOM, identidad de `BUILD-INFO.json`, imágenes y sus digests) sigue
exigiendo el `dist/` completo, que solo existe en el artefacto `release-unsigned` del workflow.
`tests/release/test_desktop_manifest.py` cubre el modo con un release sintético; no se ha probado con un release publicado real.

## Workflow, aprobación y publicación

`.github/workflows/release.yml` se dispara por tags `v*` o manualmente. El disparo
manual **solo construye** (sirve de ensayo): `publish` exige un push de tag `v*`.
Los jobs Linux/macOS/Windows construyen y suben artefactos internos sin publicar,
con el toolchain de `rust-toolchain.toml`, y cada uno **atesta la procedencia** de
sus ficheros (`actions/attest-build-provenance`, permisos `id-token` y
`attestations` solo en esos jobs). El runner Linux sí puede descargar
dependencias para el build completo; esto no es parte del ensayo offline del Mac.
Las imágenes se construyen con `--provenance=false --sbom=false`: con el almacén containerd, BuildKit adjunta por defecto un manifiesto de atestación que convierte la imagen en un índice, y GHCR rechazó (403) el `docker push` de ese índice en el primer intento de publicación. La procedencia ya se atesta por fichero con `actions/attest-build-provenance` y el SBOM se genera con `scripts/release/sbom.py`, así que la atestación de BuildKit era redundante.

Todas las acciones, también `actions/upload-artifact` y `download-artifact`, se
fijan por SHA completo (comentario con la etiqueta); Dependabot propone las
actualizaciones. Cada job declara sus `permissions` mínimos; el valor por defecto
del workflow es ninguno.

### Requisitos del environment `release` (verificables)

El repositorio no puede aplicarlos; `publish` los **comprueba** antes de tocar el
secreto (`scripts/release/check-environment.py`, con `actions: read`) y falla si
no se cumplen. Settings > Environments > release:

- [ ] Revisores obligatorios (al menos uno). «Prevent self-review» **no** se exige: con un único mantenedor, una segunda cuenta propia no aporta separación real (decisión del responsable, 2026-10-27). Riesgo residual: quien controla la cuenta del mantenedor puede lanzar y aprobar un release; lo limitan la política de solo tags `v*`, el ruleset que impide mover o borrar esos tags y la atestación de procedencia por fichero y commit, no una segunda persona.
- [ ] Deployment branches and tags: política personalizada **solo con tags `v*`**
      (y reglas de protección/ruleset de tags `v*` en el repositorio).
- [ ] El secreto `ATENEA_RELEASE_ED25519_PEM` es un secreto **del environment**, no
      del repositorio ni de la organización.

La comprobación es un detector, no la barrera: la barrera es la configuración del
environment. Un workflow modificado en una rama no puede usar el secreto si la
política de despliegue solo admite tags `v*` protegidos.

### Procedencia del commit

Antes de usar el secreto, `publish` ejecuta `gh attestation verify` sobre **cada**
fichero de `dist/` exigiendo este repositorio, este workflow como firmante, el
commit (`--source-digest $GITHUB_SHA`) y la ref del tag, sin runners propios. Un
fichero cambiado entre el job de construcción y la firma, o construido desde otro
commit, no tiene atestación válida y el release se aborta. Además `manifest.py`
comprueba que commit y versión de `BUILD-INFO`, ZIP, `.deb` y SBOM coinciden. La
firma Ed25519 del manifiesto cubre commit y SHA-256 de cada artefacto, por lo
que atestigua artefactos cuya procedencia se verificó en ese commit.

**Solo `publish`** tiene `packages: write`, `contents: write`, login GHCR,
`docker push`, firma y `gh release create`. Primero publica imágenes, captura sus
digests reales, ensambla y firma el manifiesto final incluyendo esos digests,
verifica y adjunta todos los ficheros a GitHub Releases. No muta un manifiesto ya
firmado. Requiere un tag `vVERSION` existente (`--verify-tag`), también al
invocarlo manualmente; el tag debe apuntar al mismo commit y versión del release,
comprobados antes de hacer push de las imágenes.
Una interrupción entre push y creación del release puede dejar imágenes por
commit en GHCR sin release: no desplegarlas hasta tener el manifiesto firmado.

## Evidencia y límites

El ensayo cubre compilación Linux offline, `.deb` instalado en Debian/systemd,
cuatro imágenes locales (`control-plane`, `coordinator`, `relay`, `postgres-backup`), SBOM validados, firma/verificación positiva y cinco
rechazos: byte de artefacto cambiado, SBOM alterado, otra clave, commit distinto y
manifiesto truncado. La salida real completa se entrega con la ejecución final.

Ejecución final local: salida 0, **37,12 s**, versión `0.1.0`, commit de ensayo
`9195241c4310bc97a14736af2488ce5bfa7bc9f4`. Firma Ed25519 y reproducción exacta
de manifiesto/firma correctas; cada imagen inventarió **14 paquetes Debian** más
sus ejecutables. Los cinco casos negativos fueron rechazados y se instaló el
`.deb` recién construido. No se detectaron descargas; el inventario Docker al
terminar no mostró contenedores ni etiquetas `atenea-one-release-*`.
En macOS: `cargo fmt --all`, clippy de los cinco paquetes con
`--offline --locked --all-targets -- -D warnings` y **155 pruebas correctas**,
con `CARGO_BUILD_JOBS=2`. No se repitió clippy/test Linux del workspace.

### Publicación real de `v0.1.0` (2026-10-27)

El tag firmado `v0.1.0` se publicó con autorización expresa del responsable tras **cuatro intentos**: el primero falló en el job `linux` porque `dpkg-deb --compression=xz` no existe en el `dpkg-deb` 1.21 del runner (ahora `-Zxz`); el segundo y el tercero, en `publish`, porque GHCR rechazó con 403 el manifiesto de la imagen (la etiqueta apuntaba a un manifiesto de atestación de BuildKit; el tercero ya llevaba la etiqueta OCI de origen); el cuarto construyó con `--provenance=false --sbom=false` y publicó. Los intentos fallidos no dejaron release; sus paquetes huérfanos de GHCR se borraron. El tag `v0.1.0` se recreó tres veces sobre commits distintos mientras no existía release; hoy apunta a `107fd0d` y el ruleset impide moverlo o borrarlo.

Resultado: GitHub Release con **33 ficheros** (binarios Linux/macOS/Windows, `.deb`, `.pkg` y ZIP sin firma nativa, SBOM, manifiesto y firma) y tres imágenes públicas en GHCR por digest (`control-plane`, `coordinator`, `relay`). `scripts/release/verify.sh` pasó con la clave pública del responsable obtenida fuera del release (firma Ed25519, identidad, artefactos, SBOM y `SHA256SUMS`); el manifiesto de cada imagen se lee sin credenciales. Los digests de registro están en `images.json` del release. El job `publish` ejecutó el comprobador del environment y `gh attestation verify` por fichero.

**SIN COMPROBAR:** que el 403 de GHCR se debiera a la atestación de BuildKit (se deduce del contenido del registro, no se reprodujo en local); firmas de plataforma/notarización macOS y Authenticode Windows (los instaladores van sin firmar); token hardware para la clave de firma; la instalación de los artefactos publicados en un host real. La clave de firma del release está en un fichero local del responsable, sin passphrase ni copia de seguridad verificada. Un solo mantenedor aprueba y publica (ADR-009). `0.1.0` es una versión de piloto: no es apta para datos sensibles hasta la auditoría independiente.

### Publicación real de `v0.1.1` (2026-10-27)

El tag firmado `v0.1.1` (commit `5e3a268`) se publicó con autorización expresa del responsable, **al primer intento**: los cuatro jobs de construcción y el de ensamblado pasaron y `publish` esperó la aprobación del entorno `release`, que dio el propio responsable (un solo mantenedor; ADR-009). La ejecución de la API de aprobación falló dos veces por mi formato de petición (la API exige enteros, no texto) antes de aceptarla; no afectó al contenido publicado.

Contenido: las cinco crates de binario (`atenea`, `atenea-agent`, `atenea-control-plane`, `atenea-coordinator`, `atenea-relay`) suben a `0.1.1` (la versión sale de `apps/cli/Cargo.toml` y cada binario debe imprimir la misma); el resto de crates siguen en `0.1.0`. Respecto a `v0.1.0` incluye los nombres de dispositivo (ADR-012: migración `0006` del control plane, endpoint `GET /api/v1/device/peers`, nombre del sistema en el agente y `enroll --name` opcional) y las direcciones del túnel en el estado del agente. **No incluye** la aplicación de escritorio (ADR-011, tiene su propio workspace de Cargo y no entra en este flujo) ni la imagen de copias `postgres-backup`, que sigue construyéndose en el host.

Resultado: GitHub Release con **33 ficheros** (binarios Linux/macOS/Windows, `.deb`, `.pkg` y ZIP sin firma nativa, SBOM, manifiesto y firma) y tres imágenes públicas en GHCR por digest, todas con la versión `0.1.1` y el commit del tag. Se comprobó fuera de CI: `scripts/release/verify.sh` pasó con la clave pública del responsable obtenida por otro canal (firma Ed25519, identidad, artefactos, SBOM y `SHA256SUMS`) y el manifiesto de cada imagen se lee sin credenciales (HTTP 200). Los digests de registro están en `images.json` del release.

**Sin comprobar:** el despliegue de estos artefactos en un host real y la migración `0006` sobre una base con datos; firmas de plataforma (los instaladores de macOS y Windows siguen sin firmar ni notarizar); que el binario del agente de macOS arranque con la configuración del piloto. `0.1.1` sigue siendo una versión de piloto: no es apta para datos sensibles hasta la auditoría independiente.

### Publicación real de `v0.1.2` (2026-10-28)

El tag firmado `v0.1.2` (commit `9e80d7b`) se publicó con autorización expresa del responsable, al primer intento y con la aprobación del entorno `release` correcta a la primera (cuerpo JSON con `environment_ids` numérico). Solo cambia la versión de las cinco crates de binario y dos piezas de empaquetado que salieron del despliegue real de `v0.1.1`:

1. **`.deb`:** `prerm upgrade` recuerda si el agente estaba activo y `postinst` lo vuelve a arrancar solo en ese caso (antes `dpkg -i` sobre un agente en marcha lo dejaba **parado**; ocurrió en el nodo del piloto). Una instalación nueva sigue sin arrancar nada.
2. **`.pkg` de macOS:** el lanzador crea `/var/run/atenea` como 0750 root:`status_gid` cuando la configuración define `status_gid`, de modo que el estado se lea sin `sudo`.

Resultado: 33 ficheros y tres imágenes públicas en GHCR por digest. Verificado fuera de CI: `scripts/release/verify.sh` pasó con la clave pública del responsable obtenida por otro canal; los tres manifiestos de GHCR se leen sin credenciales (HTTP 200) y llevan la versión `0.1.2`; y los scripts `prerm` y `postinst` extraídos del `.deb` publicado y `atenea-launchd.sh` extraído del `.pkg` publicado son **idénticos byte a byte** a los del tag.

**Sin comprobar:** el comportamiento de ambos arreglos con los paquetes publicados instalados en un host real. El del `.deb` se probó antes con un `systemctl` simulado y **después, con este mismo paquete publicado, con `dpkg` y systemd reales** (ver el apartado de la actualización a `v0.1.2` en la guía de infraestructura); el del lanzador se observó en un Mac real bajo `launchd` pero con los binarios de `v0.1.1` y el lanzador instalado con `install-launchd.sh`, no desde este `.pkg`. `0.1.2` sigue siendo una versión de piloto: no es apta para datos sensibles hasta la auditoría independiente.

### Publicación real de `v0.1.3` y `v0.1.4` (2026-10-28)

**`v0.1.3`** (commit `d0a7ce2`) incluye ADR-013 fases 1–4 (migración `0007`, código de red, `atenea network …`, servicios por red y sección Redes de la aplicación; la aplicación sigue fuera del release). Se publicó al primer intento y `verify.sh` pasó. Se desplegó en el VPS con copia completa verificada (`ok=27 failed=0`, migraciones 1–7). **Contiene dos defectos de macOS** que solo apareció al unir una red real desde la aplicación: `network join` asignaba la interfaz `atenea0` (el agente de macOS solo acepta `utun`/`utunN`) y `postinstall` dejaba `/Library/Application Support/Atenea` en `0700` (`network list` sin root fallaba). La CI no los vio.

**`v0.1.4`** (commit `e82f570`) es `v0.1.3` más esos dos arreglos (solo cambian el CLI y el `postinstall`). Publicada con aprobación del responsable, `verify.sh` pasó. Se instaló en los tres agentes (Mac con `update.sh` y vuelta atrás preparada, `.deb` en el VPS y en el CT, comprobado su hash contra el manifiesto firmado) y se desplegaron las tres imágenes en el VPS (copia verificada antes, `ok=27 failed=0`).

**Sin comprobar con los binarios publicados:** unirse a una red desde la aplicación (la prueba real usó el CLI compilado del commit `cc5c860` con el agente firmado 0.1.3); el `.pkg` de macOS (el Mac se actualizó con `update.sh`, no con el `.pkg`, por lo que `postinstall` 0711 solo se aplicó a mano en ese equipo). `0.1.4` sigue siendo una versión de piloto: no es apta para datos sensibles hasta la auditoría independiente.

### Publicación real de `v0.1.6` (2026-11-01)

Publicada con autorización expresa del responsable (tag firmado sobre `042fb0a`, 33 ficheros, tres imágenes `amd64` por digest) y desplegada en el piloto. Verificada fuera de CI con `scripts/release/verify.sh`. El despliegue tuvo un primer intento fallido por no haber precargado las imágenes en el servidor; el rescue lo devolvió a 0.1.5 sin tocar datos. Detalle, resultados y lecciones: [v0.1.6 — notas de versión y procedimiento de despliegue](v0.1.6.md#10-resultado-real-del-despliegue-2026-11-0102).

### Publicación real de `v0.1.7` (2026-11-02)

Publicada con autorización expresa del responsable: ensayo manual previo del workflow en verde (solo construye), tag firmado sobre `f75373c`, **36 ficheros** y **cuatro** imágenes `amd64` por digest, a la primera. `verify.sh` terminó con 0 con la clave pública de confianza. Desplegada en el piloto con `upgrade.yml` (`ok=28 failed=0 rescued=0`) y el rol `base` para el UDP 3479. Cambios: rechazo `409 serial_rollback`, diálogo del panel, UDP 3479 y la cuarta imagen del release. Resultado, límites y comprobaciones: [v0.1.7](v0.1.7.md#6-resultado-real-2026-11-02).

A partir de esta versión el release incluye una **cuarta imagen, `postgres-backup`** (`deploy/backup/Dockerfile`), con el mismo tratamiento que las demás: construcción en CI con `--provenance=false --sbom=false`, `images.json`, tar y manifiesto OCI, SBOM propio (sin SBOM Rust ni panel: no contiene binarios de Atenea), digest de registro en GHCR y verificación en `verify.sh`. No admite `--version` (su entrypoint exige un secreto montado), así que el workflow comprueba `pgbackrest version` con otro entrypoint. No cambian las versiones de PostgreSQL ni pgBackRest. Su construcción y publicación reales se ejecutaron en la 0.1.7 (CI en verde y `verify.sh` correcto); **no se ha activado todavía** en el piloto, que sigue con la imagen construida a mano.

### Publicación real de `v0.1.8` (2026-11-03)

Publicada con autorización expresa del responsable: ensayo manual previo del workflow en verde (solo construye), tag firmado sobre `f834595`, **36 ficheros** y cuatro imágenes `amd64` por digest, a la primera, con la aprobación del entorno `release` en la primera petición. `verify.sh` terminó con 0 con la clave pública de confianza y los cuatro manifiestos de GHCR se leen sin credenciales con el digest de `images.json`. Único cambio funcional: `network join --stun-host/--relay-ca` escribe `[coordinator]`. Se actualizaron los cuatro agentes del piloto y se desplegó el servidor con `upgrade.yml` (`ok=27 failed=0 rescued=0`, copia completa nueva verificada antes, imágenes precargadas por digest). Resultado, límites y comprobaciones: [v0.1.8](v0.1.8.md#5-resultado-real-de-la-publicación-y-la-actualización-2026-11-03).

### Publicación real de `v0.1.9` (2026-11-03)

Publicada con autorización expresa del responsable: CI manual y ensayo manual del workflow (solo construye) en verde sobre `93bdb45`, tag firmado `v0.1.9` sobre ese commit, **36 ficheros** y cuatro imágenes `amd64` por digest, a la primera. `verify.sh` terminó con 0 con la clave pública de confianza y los cuatro manifiestos de GHCR se leen sin credenciales con el digest de `images.json`. Contenido: unirse con solo el código ([ADR-018](../architecture/ADR-018-union-solo-con-el-codigo.md)); detalle, compatibilidad y comprobaciones en [v0.1.9](v0.1.9.md). Desplegada en el piloto el mismo día con los overlays opcionales apagados y, después, `union-codigo.yaml` activado (servidor con `upgrade.yml` `ok=28 failed=0 rescued=0`, copia completa verificada antes, y cuatro agentes actualizados); resultado y límites en [v0.1.9](v0.1.9.md#6-resultado-real-del-despliegue-y-la-prueba-2026-11-03).

### Publicación real de `v0.1.10` (2026-11-03)

Publicada con autorización expresa del responsable: CI manual y ensayo manual del workflow (solo construye) en verde sobre `f12e91e`, tag firmado `v0.1.10` sobre ese commit, **36 ficheros** y cuatro imágenes `amd64` por digest, a la primera. `verify.sh` terminó con 0 con la clave pública de confianza y los cuatro manifiestos de GHCR se leen sin credenciales con el digest de `images.json`. Único cambio funcional: la casilla del código sin conectividad en el panel ([v0.1.10](v0.1.10.md)). Desplegada después en el piloto solo con la imagen `control-plane` (ver [v0.1.10](v0.1.10.md) §6).

### Publicación real de `v0.1.11` (2026-11-03)

Publicada con autorización expresa del responsable: CI manual y ensayo manual del workflow (solo construye) en verde sobre `cfefd3a`, tag firmado `v0.1.11` sobre ese commit, **36 ficheros** y cuatro imágenes `amd64` por digest, a la primera. `verify.sh` terminó con 0 con la clave pública de confianza y los cuatro manifiestos de GHCR se leen sin credenciales con el digest de `images.json`. Único cambio funcional: el comando para un CLI anterior del formulario del token usa el STUN real del servidor ([v0.1.11](v0.1.11.md)). Desplegada después en el piloto solo con la imagen `control-plane` (ver [v0.1.11](v0.1.11.md) §6).

### Publicación real de `v0.1.12` (2026-11-03)

Publicada con autorización expresa del responsable: ensayo de retroceso a `0.1.11` sobre la migración `0009` en laboratorio (68/68, [v0.1.12](v0.1.12.md)), CI manual y ensayo manual del workflow (solo construye) en verde sobre `8279628`, tag firmado `v0.1.12` sobre `510fd1f`, **36 ficheros** y cuatro imágenes `amd64` por digest, a la primera, con la aprobación del entorno `release`. `verify.sh` terminó con 0 con la clave pública de confianza y los cuatro manifiestos de GHCR se leen sin credenciales con el digest de `images.json`. Contenido: tokens de servicio de solo lectura ([ADR-020](../architecture/ADR-020-token-de-servicio-de-solo-lectura.md)), primera migración desde la `0008`. Desplegada después en el piloto solo con la imagen `control-plane` (`upgrade.yml` `ok=27 failed=0 rescued=0`, migraciones `1..9`; ver [v0.1.12](v0.1.12.md) §6).
