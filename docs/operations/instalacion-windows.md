# Instalación del cliente Windows

## Alcance y requisitos

Windows x64, **Windows PowerShell 5.1** con sus módulos nativos y una sesión de Administrador (el instalador pide elevación). No se necesita instalar PowerShell 7 (`pwsh`). Solo **cliente**: consume rutas privadas y DNS dividido firmados; no anuncia ni sirve subredes, no instala NAT/RRAS, no cambia el forwarding, las rutas por defecto ni el DNS global. El router de subred sigue siendo Linux (ADR-007).

El responsable aceptó **Wintun como única excepción de controlador el 2026-10-25**. No se usa el protocolo WireGuard ni otro componente suyo. Atenea carga la API de Wintun sin modificar la DLL. Los binarios de Atenea y sus scripts se entregan **sin firma**: no confundirlo con el controlador Wintun, cuya distribución oficial sí está firmada. Faltan el certificado de firma de código de Atenea y la validación en máquinas reales del responsable; no se declara una entrega firmada ni toda la matriz de interoperabilidad verificada.

## Instalar

El instalador único es `atenea-one-<versión>-windows-amd64.exe` (ADR-023), por equipo. Se ejecuta con doble clic o, en silencio, desde una consola elevada:

```powershell
.\atenea-one-<versión>-windows-amd64.exe /S
```

Para construirlo desde el repositorio (requiere NSIS y red para Wintun):

```powershell
cargo build --release -p atenea-one-agent -p atenea-one-cli --bins
packaging/desktop/build-binary.sh "$PWD/target/atenea-one-desktop.exe"   # la interfaz (apps/desktop/build/client) debe estar compilada
packaging/windows/build-installer.ps1 -BinDir "$PWD/target/release" -AppBinary "$PWD/target/atenea-one-desktop.exe" -Version <versión> -OutDir dist
```

El instalador no solicita desactivar UAC, Secure Boot ni las comprobaciones de firma de controladores, no hace peticiones de red, no registra ningún servicio y no arranca nada. Va **sin firma de código**: SmartScreen puede avisar. En modo silencioso termina con código 0 si instala y 2 si rechaza o falla.

**Actualizar** es ejecutar el instalador de una versión posterior: para los servicios de Atenea que estén en marcha (los de las redes y, si existe, el heredado), sustituye binarios y DLL, conserva `%ProgramData%\Atenea One` íntegro y vuelve a arrancar **solo** los que estaban en marcha (un servicio parado o deshabilitado se queda como estaba). **Rechaza** instalar una versión anterior a la instalada. **No adopta** una instalación hecha con el antiguo `install.ps1` (sin entrada en «Aplicaciones»): se detiene y pide ejecutar su `uninstall.ps1`.

Se instalan `atenea-one.exe`, `atenea-one-agent.exe`, la aplicación de escritorio `atenea-one-desktop.exe`, la DLL oficial, su licencia, `BUILD-INFO.json` y `uninstall.exe` en `%ProgramFiles%\Atenea One`, y un acceso directo «Atenea One» en el menú Inicio de todos los usuarios; `%ProgramData%\Atenea One` contiene configuración, claves y estado. El directorio de datos solo permite SYSTEM y Administradores. Los usuarios pueden leer/ejecutar binarios, nunca sustituirlos. No se añade PATH global ni una regla de firewall general. La aplicación se abre sin elevar; la elevación (UAC) la pide ella en cada operación sobre una red (ver [instalacion-escritorio.md](instalacion-escritorio.md)). Si el runtime WebView2 de Microsoft falta, el instalador avisa y continúa: el cliente funciona y solo la ventana no abre hasta instalarlo. Al actualizar o desinstalar se cierra la aplicación si está en marcha (un ejecutable en uso no se puede sustituir) y no se vuelve a abrir. Una copia por usuario de versiones anteriores de la aplicación (`%LOCALAPPDATA%\Programs\Atenea One`) no se retira sola: se desinstala desde «Aplicaciones».

Los servicios son de las redes y los crea `atenea-one network up`: **LocalSystem**, inicio **manual con un disparador del SCM «llega la primera dirección IP»** ([ADR-033](../architecture/ADR-033-arranque-de-los-servicios-de-red-por-llegada-de-ip.md); la red vuelve poco después de que el equipo tenga red, sin esperar al retraso de los servicios automáticos; `down` los deshabilita y un servicio deshabilitado no arranca ni por disparador). Un servicio creado por una versión anterior (automático retrasado) se migra en el siguiente `up`. Con:

```text
"C:\Program Files\Atenea One\atenea-one-agent.exe" run --service --config "C:\ProgramData\Atenea One\networks\<UUID>\device\agent.toml"
```

La ruta real se deriva de las variables del sistema: no se presupone la unidad C. El instalador no registra ni arranca ninguno.

El instalador (con `installer-ops.ps1`, que se ejecuta desde el directorio protegido de instalación y no desde `%TEMP%`) reutiliza un `%ProgramData%\Atenea One` preexistente solo si él y todo su contenido pertenecen a SYSTEM o Administradores y no hay enlaces; si no, aborta sin tocarlo (cualquier usuario puede crear esa carpeta antes de la instalación). Reaplica la DACL privada al directorio. El servicio también exige que `agent.toml`, que contiene el ancla de confianza, tenga propietario SYSTEM/Administradores y DACL protegida con solo esas entidades (el agente rechaza el arranque si no).

Recuperación SCM: `atenea-one network up` configura el servicio con reinicios a los 5, 15 y 60 s (contador reiniciado a las 24 h) y la opción de reiniciar también ante salidas con código de error, no solo ante una caída abrupta (el servicio heredado, con `sc failure` y `failureflag 1`). Una parada ordenada (`Stop-Service`, `atenea-one network down`) no reinicia. Al arrancar, el agente limpia NRPT y rutas propios. **Residual:** entre una caída y el reinicio (≥ 5 s) o si se agotan los reintentos, las reglas NRPT del dominio permanecen y pueden enviar consultas a IPs del túnel por otro adaptador; en ese caso ejecutar `cleanup` con el servicio parado. `down` y el desinstalador desactivan la recuperación antes de parar el servicio.

El servicio escribe desde el arranque en `agent.log`, junto a su `agent.toml`: `%ProgramData%\Atenea One\agent.log` el heredado y `%ProgramData%\Atenea One\networks\<UUID>\device\agent.log` cada red (un fichero compartido lo abriría el primer servicio con acceso exclusivo de escritura y el segundo no arrancaría). El fichero está en modo anexado y sin secuencias ANSI, con propietario Administradores y DACL protegida que solo admite SYSTEM/Administradores; se puede leer mientras el servicio está activo. Si no puede abrirlo de forma privada, el arranque falla: no se cambia a una salida insegura. Conservar este registro antes de una retirada con `/PURGE`, que también lo elimina.

### Procedencia y hash de Wintun

El instalador **lleva incrustada** la DLL de Wintun, sin modificar. La construcción (`get-wintun.ps1`) descarga exclusivamente [Wintun 0.14.1 oficial](https://www.wintun.net/builds/wintun-0.14.1.zip), comprueba SHA256 **antes de extraer** y comprueba Authenticode en la DLL antes de empaquetarla:

```text
07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51
```

Hash publicado en [wintun.net](https://www.wintun.net/) y obtenido independientemente descargando el ZIP oficial (2026-10-25). No hay URL alternativa ni aceptación de un hash distinto. El instalador conserva `WINTUN-LICENSE.txt` junto a la DLL. La licencia de binarios precompilados no es GPL: permite su uso mediante la API y redistribución junto al software que la usa, prohíbe modificar la DLL y retirar avisos. Véase el inventario de dependencias. La construcción falla si no puede validarse; no se versiona la DLL ni se incorpora un controlador de reemplazo.

**Cambio de nombre desde 0.1.45 (ADR-042).** Instalar esta versión sobre la `0.1.45` o anterior (también sobre una desinstalada sin `/PURGE`) lo traslada todo: comprueba primero que no haya datos a la vez en `%ProgramData%\Atenea` y en `%ProgramData%\Atenea One` (si los hay, se detiene sin cambiar nada); para los servicios en marcha; mueve los datos a `%ProgramData%\Atenea One`; reescribe en cada `agent.toml` las rutas de datos y las tuberías (`\\.\pipe\atenea-<id8>-*` pasan a `\\.\pipe\atenea-one-<id8>-*`); sustituye cada `AteneaNetwork-<id8>` por `AteneaOneNetwork-<id8>` con el mismo inicio (manual con disparador o deshabilitado); apunta `AteneaAgent`, si existe, a las rutas nuevas, y vuelve a arrancar solo lo que estaba en marcha. Los binarios pasan a `%ProgramFiles%\Atenea One`. `%ProgramFiles%\Atenea` y `%ProgramData%\Atenea` quedan como uniones a las carpetas nuevas mientras dure la transición; desinstalar las quita. No hay vuelta a la `0.1.45`: el instalador rechaza una versión anterior. Lo prueba la CI (`tests/windows/installer-checks.ps1`, desde el instalador 0.1.45 publicado); **sin comprobar en un Windows real**.

## Unirse a una red (`atenea-one network`)

El administrador de la red entrega un código de unión (`ATENEA1-…`). En una consola de Administrador elevada:

```powershell
atenea-one network inspect ATENEA1-…      # examina el código sin disco ni red
atenea-one network join ATENEA1-… --yes   # claves nuevas por red y registro del dispositivo en el servidor
atenea-one network up <red>               # crea el servicio AteneaOneNetwork-<id8> y lo inicia
atenea-one network list                   # sin privilegios: estado de cada red
atenea-one network down <red>             # para el servicio y lo deshabilita
atenea-one network leave <red>            # revoca el dispositivo y borra servicio, claves y metadatos
```

Cada red tiene su servicio (`AteneaOneNetwork-<id8>`, con los **últimos** 8 dígitos hex de su UUID; el nombre de la red, que viene del servidor, nunca entra en él), su adaptador Wintun `atn_<id8>` (cuyo GUID es el UUID de la red), su puerto UDP desde 51820, sus tuberías `\\.\pipe\atenea-one-<id8>-control` y `-status` y sus claves en `%ProgramData%\Atenea One\networks\<UUID>\device`. Los metadatos no secretos (nombre, servidor, huellas, interfaz, puerto) están en `%ProgramData%\Atenea One\public\<UUID>.json`, legibles por cualquier usuario: `list` y `inspect` no necesitan privilegios. `join`, `up`, `down` y `leave` exigen una consola elevada; `up` además exige que `%ProgramFiles%\Atenea One\atenea-one-agent.exe` no pueda ser sustituido por usuarios sin privilegios (ADR-017 §7) y no toca un servicio con ese nombre que ejecute otra cosa. Windows no migra una instalación heredada (ADR-017 §10): `atenea-one network legacy` la detecta; hay que desinstalarla y unirse de nuevo.

## Instancia heredada (manual, solo laboratorio)

El instalador ya no registra `AteneaAgent`. Para este flujo se registra a mano, en una consola elevada, con `config` apuntando a `%ProgramData%\Atenea One\agent.toml`:

```powershell
$Bin = Join-Path $env:ProgramFiles 'Atenea One'
New-Service -Name AteneaAgent -DisplayName 'Atenea Client' -StartupType Manual `
  -BinaryPathName ('"{0}" run --service --config "{1}"' -f (Join-Path $Bin 'atenea-one-agent.exe'), (Join-Path $env:ProgramData 'Atenea One\agent.toml'))
sc.exe failure AteneaAgent reset= 86400 actions= restart/5000/restart/15000/restart/60000
sc.exe failureflag AteneaAgent 1
```

El administrador de la red entrega un `join.json` auténtico (URL, ID de red y ancla pública), un token de enrolamiento y, si el servidor lo tiene configurado, la **conectividad** del código de red (ADR-018): el host STUN/relay (`stun_host`) y, si el relay usa una CA propia, el SHA-256 de esa CA (`relay_ca_sha256`); `GET …/join-code` y `POST …/enrollment-tokens` los devuelven en `connectivity`. No generar ni copiar la clave raíz o del emisor al cliente. En una sesión elevada, con `$Join` apuntando al fichero recibido, `$Url` a su URL, `$Token` al token efímero, `$Stun` al host STUN (sin puerto) y `$CaSha` al hash de la CA:

```powershell
$Cli = Join-Path $env:ProgramFiles 'Atenea One/atenea-one.exe'
$Data = Join-Path $env:ProgramData 'Atenea'
& $Cli device-init --dir "$Data/device"
# Sin --name, el dispositivo se llama como el equipo ($env:COMPUTERNAME) y sigue el nombre si se cambia (ADR-012).
& $Cli enroll --url $Url --token $Token --dir "$Data/device"
& $Cli agent-config --join $Join --dir "$Data/device" --out "$Data/agent.toml" `
  --interface atenea-one0 --state-dir "$Data/state" --config-file "$Data/config.bin" `
  --ipc-socket '\\.\pipe\atenea-one-control' --status-socket '\\.\pipe\atenea-one-status' --status-gid 545 `
  --stun-host $Stun --relay-ca-sha256 $CaSha
Remove-Variable Token
Start-Service AteneaAgent
& $Cli status --socket '\\.\pipe\atenea-one-status'
```

`--stun-host` y `--relay-ca-sha256` hacen que `agent-config` escriba la sección `[coordinator]` del `agent.toml`: `url` es la del `join.json` (la misma que `[sync]`), `stun` son `<host>:3478` y `<host>:3479` (el agente exige los dos puertos del mismo servidor) y `relay_ca_file` apunta a `%ProgramData%\Atenea One\device\relay-ca.pem`. Esa CA se descarga de `GET /api/v1/relay-ca` y **solo se acepta si su SHA-256 (del DER) coincide con `--relay-ca-sha256`**: lo que sirva el servidor sin ese hash no se usa; con otro hash la orden falla sin crear ningún fichero. El fichero se crea con la misma DACL privada que el resto de `%ProgramData%\Atenea One`. Omitir `--relay-ca-sha256` solo si el código no lleva hash (relay con CA pública); `--relay-ca-sha256` exige `--stun-host`. **Sin `--stun-host` el `agent.toml` no tiene `[coordinator]`**: el agente no hace rendezvous, STUN ni relay y el equipo queda sin candidatos hacia los demás. Los valores se validan antes de escribir nada (host sin puerto, hash de 64 dígitos hex); `agent-config` no sobrescribe un `agent.toml` existente.

Comprobar el código de salida de cada orden antes de continuar. El token se pasa a una herramienta de línea de órdenes: no pegarlo en registros, transcripciones compartidas ni repositorios. La primera configuración firmada se obtiene por sincronización; la autorización y el antirrollback son los mismos que en Linux. No usar `--advertise-route` en Windows. No exponer secretos mediante permisos heredados: el backend crea los ficheros privados con DACL protegida y rechaza lecturas con permisos ajenos. `credential:` de systemd no es un mecanismo de Windows.

`status_gid = 545` autoriza a **BUILTIN\Users** a consultar el estado; no es un GID Unix ni el SID de un grupo local personalizado. `544` limita a BUILTIN\Administrators; sin el campo solo SYSTEM/Administradores. La canalización de control acepta únicamente SYSTEM/Administradores; la de estado rechaza `stop`, `reload` y `cleanup` aunque el cliente pueda conectarse. Se rechazan clientes remotos. Las rutas de ambas canalizaciones deben ser distintas.

Con `545`, la lectura positiva de un usuario estándar es obligatoria: no se acepta cambiar la sonda para exigir rechazo de ambos canales. El estado concede y la CLI solicita `FILE_GENERIC_READ | FILE_WRITE_DATA` (`0x12008b`): permite leer datos y metadatos, sincronizar y enviar la palabra `status`, no modificar el agente ni crear instancias de la canalización. Se excluyen expresamente `GENERIC_WRITE`, `FILE_CREATE_PIPE_INSTANCE`, `WRITE_DAC` y `WRITE_OWNER`; el control conserva la DACL SYSTEM/Administradores y su comprobación por impersonación. El diagnóstico imprime el descriptor real de ambos pipes, incluidos owner y máscaras ACE.

El pipe de estado con `545` lleva una etiqueta obligatoria Medium/No-Write-Up para admitir al lector estándar de integridad media; no permite escritura de procesos Low/Untrusted. El canal de control y el estado privado no reciben esta etiqueta rebajada.

Wintun se busca junto al ejecutable; para una ejecución administrativa controlada también se admite `ATENEA_ONE_WINTUN_DLL` con una ruta absoluta protegida. No cargar DLLs de un directorio descargable o modificable por usuarios sin privilegios.

## Operación, limpieza y retirada

```powershell
# Redes unidas (consola elevada para down y leave):
atenea-one network list
atenea-one network down <red>
# Tras una terminación forzada, con el servicio de la red parado:
& "$env:ProgramFiles/Atenea One/atenea-one-agent.exe" cleanup --config "$env:ProgramData/Atenea One/networks/<UUID>/device/agent.toml"
# Instancia heredada:
$Cli = Join-Path $env:ProgramFiles 'Atenea One/atenea-one.exe'
& $Cli reload --socket '\\.\pipe\atenea-one-control'
Stop-Service AteneaAgent
# Desinstalar (conserva los datos); también desde «Aplicaciones»:
& "$env:ProgramFiles/Atenea One/uninstall.exe"
# Retirada completa e irreversible, en silencio (en vez de la orden anterior); se rechaza si siguen unidas redes:
& "$env:ProgramFiles/Atenea One/uninstall.exe" /S /PURGE
# Con redes unidas: salir de cada una (revoca el dispositivo en el servidor) o confirmar el borrado sin revocar:
atenea-one network leave <red>
& "$env:ProgramFiles/Atenea One/uninstall.exe" /S /PURGE /FORCE
```

El desinstalador, antes de tocar nada con `/PURGE`, comprueba si quedan redes unidas (`%ProgramData%\Atenea One\networks\<UUID>`): si las hay, termina con código 2, las lista y recomienda `atenea-one network leave`; `/PURGE /FORCE` las borra sin revocarlas en el servidor (un administrador deberá revocar el dispositivo por huella). Sin `/PURGE`, para cada red para el servicio, ejecuta el `cleanup` del agente y deja el servicio **deshabilitado**, con las identidades intactas: tras reinstalar, `atenea-one network up` lo reactiva. Con `/PURGE /FORCE`, además, borra los servicios de las redes y todos los datos.

Las direcciones, MTU y rutas se aplican exclusivamente al adaptador Wintun mediante los cmdlets nativos NetTCPIP; el DNS dividido usa `Add-DnsClientNrptRule`, no claves de registro escritas a mano. Nunca se captura el dominio raíz. La parada SCM espera la limpieza normal; `cleanup` recupera rutas y NRPT propios y retira el dispositivo Wintun huérfano identificado de forma estricta, sin retirar reglas ajenas. Un fallo de limpieza aborta la retirada para permitir su reparación. Por defecto la desinstalación conserva `%ProgramData%\Atenea One` para no destruir la identidad ni el estado antirrollback accidentalmente; `-Purge` elimina también todos esos datos de forma **irreversible**. No borra otros adaptadores ni fuerza la retirada global del controlador compartido Wintun.

La parada SCM publica `StopPending` con checkpoint inicial 1 y una indicación de espera de 30 segundos; no es una terminación forzada ni progreso ficticio. Solo publica `Stopped` después de la limpieza y del cierre del runtime; un fallo devuelve código de servicio 1. El desinstalador solicita la parada y espera como máximo 30 segundos, limita `cleanup` a 30 segundos y `sc.exe` a 10 segundos. Si falla la parada, muestra la excepción y el estado/códigos de SCM y **no fuerza la muerte del servicio ni borra la instalación**. Revisar `agent.log` y los eventos de **Service Control Manager** en el registro System antes de reparar; «Cannot stop» por sí solo no identifica la causa. La descarga oficial de Wintun tiene un plazo de 60 segundos.

## Aceptación de CI y pendientes

El trabajo `windows` compila cliente y `atenea-one-testpeer`, ejecuta pruebas y clippy, construye el instalador (y otro de versión `0.0.1` para la prueba de retroceso) y ejecuta `tests/windows/run.ps1` en el runner elevado desechable de GitHub, en tres fases. **1. `installer-checks.ps1`:** rechazo de una carpeta previa no gestionada; instalación limpia en `%ProgramFiles%\Atenea One` (nativa) **sin ningún servicio registrado**; firma de la DLL; DACL de `%ProgramData%\Atenea One` y de los binarios; `atenea-one network list` y `legacy` con un índice sintético; rechazo del retroceso de versión; actualización en el sitio que conserva los datos y respeta un servicio heredado parado; y desinstalación que conserva los datos. **2. `network-checks.ps1`**, contra un control plane falso (`fake_control.py`) y con códigos de unión sintéticos: `up`/`down` de una red montada a mano, rechazo de un servicio ajeno con ese nombre, `join` y `leave` de **dos redes a la vez** (dos servicios, dos adaptadores con su GUID, dos tuberías; `down` o `leave` de una no tocan la otra), una actualización que vuelve a arrancar solo la red que estaba en marcha, el rechazo de `/PURGE` con redes unidas, la desinstalación sin `/PURGE` (servicios parados y deshabilitados, identidades intactas), `up` tras reinstalar y `/PURGE /FORCE`. **3. `smoke.py`:** registra el servicio heredado y comprueba arranque manual hasta configurar, configuraciones firmadas v1 y v2, direcciones IPv4/IPv6, MTU 1280, rutas del adaptador, NRPT por dominio, ausencia de cambios de rutas por defecto/DNS global, DACL de las canalizaciones reales, rechazo de control por la canalización de estado, parada SCM, caída forzada, limpieza offline, reinicio y desinstalación con `/PURGE`. Los ecos ICMP IPv4/IPv6 atraviesan Wintun y Noise hacia el par Rust de usuario; no son respuestas simuladas de un backend de red.

La comprobación NRPT construye objetos nuevos `[pscustomobject]` con `Name`/`Comment` de tipo cadena y `Namespace`/`NameServers` de tipo `[string[]]`; serializa explícitamente `-InputObject @($rules)`. No conserva PSObjects de `Select-Object` ni el árbol interno CIM. Los lectores normalizan escalar, lista y envoltorio `value`/`Count`, verifican tipos y, ante un error, incluyen hasta 1000 caracteres de la salida original. El snapshot de default/DNS, el servicio, las direcciones, los alias, índices, contadores y SDDL tienen asimismo lectores probados; las comparaciones de snapshots son estructurales, no cadenas JSON. Tras cada parada normal y tras `cleanup` de una terminación forzada se exige ausencia de NRPT, rutas de subred y adaptador, también oculto, manteniendo default/DNS global.

La aceptación intenta crear un usuario estándar temporal y prueba su acceso real: control denegado, estado legible y órdenes mutantes rechazadas. Solo si el runner impide crear o iniciar esa cuenta se registra el motivo y se conserva la comprobación de las DACL de los objetos reales; un fallo de una prueba ya iniciada no se oculta.

Las sondas conservan el handle nativo del proceso mediante `System.Diagnostics.Process.Start`: Windows PowerShell puede devolver `ExitCode = $null` con `Start-Process -PassThru` y redirección ([incidencia PowerShell #5421](https://github.com/PowerShell/PowerShell/issues/5421)). Se exige un código real y, en caso de fallo, se incluyen stdout/stderr y código de la CLI; no se convierte un código nulo en un falso «acceso denegado». La ausencia temporal del pipe durante el arranque y las instancias ocupadas se sondean dentro del plazo de readiness sin tracebacks; un acceso denegado real sigue siendo un error.

El runner lanza los scripts hijos mediante el ejecutable nativo de Windows PowerShell 5.1, con `PSModulePath` limitado a sus módulos de sistema y sin `PSHOME` heredado de PowerShell 7: evita que `Get-Acl` intente cargar `Microsoft.PowerShell.Security` de otra edición. Cada orden del smoke tiene plazo (30 segundos por defecto) y cada petición de canalización se aísla en un proceso con límite de 5 segundos. Un watchdog exterior de 360 segundos cubre también bloqueos en llamadas nativas/ctypes; instalación y desinstalación tienen límites exteriores de 90 y 60 segundos, y las comprobaciones de `atenea-one network` de 240. El presupuesto del runner, incluidos diagnósticos y retirada, permanece por debajo del paso de CI de 15 minutos.

Los bloques `finally` conservan el error original y muestran siempre la ruta de `agent.log`, el registro del par, estado/códigos SCM, adaptadores, direcciones, rutas, NRPT y eventos de servicio. Cada consulta nativa de diagnóstico tiene límite de 2 segundos y registra su timeout sin saltarse las restantes; cada lote tiene un límite exterior de 25 segundos. Los errores de limpieza se informan y convierten una aceptación aparentemente correcta en fallo. Antes de retirar el directorio temporal se termina y espera al par, se cierra su fichero de registro y se intenta parar el agente; solo en esta VM desechable se fuerza y espera su terminación si SCM falla. Esa recuperación de pruebas no es la política del desinstalador de producción.

Las pruebas portables de las ayudas de entorno, errores y límites se pueden ejecutar sin Windows: `python3 -m unittest discover -s tests/windows -p 'test_*.py'`. No sustituyen la aceptación elevada.

Antes de instalar, el runner ejecuta `json-fixtures.ps1` con **Windows PowerShell 5.1 Desktop real** y conserva versión y payloads en `target/windows-json-fixtures.json`. `check_ps51_fixtures.py` comprueba los seis lectores contra esas serializaciones, incluidas colecciones escalares, listas, `value`/`Count` y la proyección PSObject anterior. Recogida y comprobación tienen un plazo conjunto de 30 segundos; el presupuesto total sigue dentro de los 15 minutos del paso. Las fixtures locales cubren la lógica, pero solo la ejecución de ese paso demuestra el formato real PS5.1.

La recogida captura siempre la salida de `ConvertTo-Json` mediante `@(...)`: PS5.1 puede no emitir ningún objeto para `$null`. El registro acotado no consulta `.Length` ni indexa un escalar vacío. Los lanzadores de Windows PowerShell usan `-OutputFormat Text` y UTF-8 explícito; los errores quedan legibles, sin el envoltorio CLIXML, y los registros Rust se leen con `Get-Content -Encoding UTF8`. Solo se suprime el canal de progreso; los errores y avisos se conservan.

No ejecutar esa prueba en la máquina del responsable: requiere `GITHUB_ACTIONS=true` y elevación. La definición de CI no es un resultado observado: hasta ejecutarla en un push no se afirma que haya pasado. Pendientes: certificado de firma de código, instalación firmada y matriz Linux↔Windows↔macOS en máquinas reales, P2P/relay, suspensión/reanudación y cambios de Wi-Fi. El runner Windows no sustituye pruebas ARM64 ni dispositivos físicos.
