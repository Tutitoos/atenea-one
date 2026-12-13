## Purpose

El nombre técnico del producto es `atenea-one`. Los comandos, servicios, rutas y variables que un administrador ve o escribe en sus scripts llevan ese nombre; durante una versión de transición los nombres anteriores siguen funcionando.

## ADDED Requirements

### Requirement: Comando `atenea-one`
El sistema SHALL instalar la CLI con el comando `atenea-one`, y su línea de versión SHALL ser `atenea-one <versión> (<commit>)`.

#### Scenario: Instalación nueva
- **GIVEN** un equipo Linux, macOS o Windows sin instalación previa, **WHEN** se instala la versión de transición y se ejecuta `atenea-one --version`, **THEN** imprime `atenea-one <versión> (<commit>)` y sale con código 0.

### Requirement: Alias `atenea` en la versión de transición
En la versión de transición el sistema SHALL instalar también el comando `atenea`, que ejecuta la misma CLI con la misma salida estándar y el mismo código de salida, y escribe en la salida de error un aviso de que el nombre se retirará.

#### Scenario: Script existente
- **GIVEN** un script que ejecuta `atenea status`, **WHEN** corre tras instalar la versión de transición, **THEN** su salida estándar y su código de salida son los mismos que con `atenea-one status` y la salida de error incluye el aviso de nombre obsoleto.

### Requirement: Retirada del alias
La versión que sigue a la de transición SHALL dejar de instalar el comando `atenea` y SHALL borrar el que instaló la de transición.

#### Scenario: Actualizar a la versión de retirada
- **GIVEN** un equipo con la versión de transición, **WHEN** se actualiza a la siguiente, **THEN** `atenea` ya no se encuentra en el PATH y `atenea-one` funciona.

### Requirement: Variables de entorno `ATENEA_ONE_*`
Cada componente SHALL leer su configuración por entorno de variables con prefijo `ATENEA_ONE_`; en la versión de transición, si una falta, SHALL usar la equivalente con prefijo `ATENEA_` y registrar un aviso con su nombre.

#### Scenario: Solo la variable antigua
- **GIVEN** un control plane de la versión de transición con `ATENEA_CP_PUBLIC_URL` definida y sin `ATENEA_ONE_CP_PUBLIC_URL`, **WHEN** arranca, **THEN** usa ese valor y registra un aviso que nombra `ATENEA_CP_PUBLIC_URL`.

#### Scenario: Ambas con valores distintos
- **GIVEN** `ATENEA_ONE_CP_PUBLIC_URL` y `ATENEA_CP_PUBLIC_URL` con valores distintos, **WHEN** arranca el control plane, **THEN** usa el valor de `ATENEA_ONE_CP_PUBLIC_URL`.

#### Scenario: Variable antigua tras la retirada
- **GIVEN** la versión de retirada con solo `ATENEA_CP_PUBLIC_URL` definida, **WHEN** arranca el control plane, **THEN** no usa ese valor y registra un aviso que nombra la variable ignorada y su sustituta.

### Requirement: Rutas y servicios en Linux
En Linux el sistema SHALL guardar la configuración en `/etc/atenea-one`, el estado en `/var/lib/atenea-one` y los sockets en `/run/atenea-one`, y SHALL ejecutar el agente como `atenea-one-agent.service` y cada red como `atenea-one-network@<id>.service`.

#### Scenario: Unirse a una red tras instalar
- **GIVEN** un equipo Linux con la versión de transición, **WHEN** se une a una red con `atenea-one network join`, **THEN** el estado de la red queda bajo `/var/lib/atenea-one/networks/` y `systemctl is-active atenea-one-network@<id>` responde `active`.

### Requirement: Rutas y servicios en macOS y Windows
En macOS el sistema SHALL instalar los binarios en `/Library/Atenea One/bin` y el estado en `/Library/Application Support/Atenea One`; en Windows, los binarios en `%ProgramFiles%\Atenea One`, el estado en `%ProgramData%\Atenea One` y cada red como servicio `AteneaOneNetwork-<id>`.

#### Scenario: Unirse a una red en Windows
- **GIVEN** un Windows con la versión de transición, **WHEN** se une a una red, **THEN** existe el servicio `AteneaOneNetwork-<id>` en ejecución y el estado de la red está bajo `%ProgramData%\Atenea One\networks\`.

### Requirement: Interfaz de red en Linux
En Linux el sistema SHALL nombrar `atenea-one<N>` la interfaz de cada red nueva, con el menor N cuya `atenea-one<N>` esté libre; las `atenea<N>` de las redes migradas no lo bloquean, porque son otro nombre.

#### Scenario: Red nueva junto a una migrada
- **GIVEN** un equipo con una red migrada que usa `atenea0`, **WHEN** se une a una segunda red, **THEN** la nueva usa `atenea-one0` y la migrada sigue en `atenea0`.

### Requirement: Sesiones del panel tras actualizar el servidor
El control plane de la versión de transición SHALL aceptar las sesiones del panel abiertas con la versión anterior.

#### Scenario: Usuario con sesión abierta
- **GIVEN** un usuario con sesión abierta en el panel, **WHEN** el servidor se actualiza a la versión de transición y el usuario recarga, **THEN** sigue dentro sin volver a iniciar sesión.
