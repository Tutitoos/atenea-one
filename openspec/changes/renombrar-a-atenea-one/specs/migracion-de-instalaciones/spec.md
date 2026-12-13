## Purpose

Actualizar una instalación con los nombres anteriores (`atenea`) a la versión con nombres `atenea-one` conserva la identidad del dispositivo, sus redes y sus servicios, sin reinscribirse ni intervenir a mano.

## ADDED Requirements

### Requirement: Actualizar conserva identidad y redes
Al actualizar desde la versión anterior, el sistema SHALL trasladar la configuración y el estado a las rutas nuevas y dejar en marcha, con los nombres nuevos, el agente y las redes que estaban en marcha antes.

#### Scenario: Linux con dos redes
- **GIVEN** un Linux con la versión anterior unido a dos redes en marcha, **WHEN** se instala el paquete de la versión de transición, **THEN** el panel muestra el mismo dispositivo en línea en ambas redes, sin aprobaciones nuevas, y las dos unidades `atenea-one-network@<id>` están activas.

#### Scenario: Red detenida
- **GIVEN** una red unida pero detenida antes de actualizar, **WHEN** termina la actualización, **THEN** la red sigue detenida y `atenea-one network up` la arranca sin unirse de nuevo.

#### Scenario: macOS y Windows
- **GIVEN** un macOS o un Windows con la versión anterior unido a una red en marcha, **WHEN** se instala la versión de transición, **THEN** el dispositivo sigue en línea en esa red sin aprobación nueva y el servicio antiguo de la red ya no existe.

### Requirement: Migración repetible
La migración SHALL poder repetirse sin perder ni duplicar estado, también tras una interrupción a medias.

#### Scenario: Actualización interrumpida
- **GIVEN** una actualización cortada después de mover el estado y antes de arrancar los servicios nuevos, **WHEN** se vuelve a instalar el mismo paquete, **THEN** el dispositivo vuelve a estar en línea en sus redes con la misma identidad y hay un solo servicio por red.

#### Scenario: Estado en las dos rutas
- **GIVEN** un equipo con estado real tanto en la ruta antigua como en la nueva, **WHEN** se instala la versión de transición, **THEN** la instalación se detiene con un mensaje que nombra las dos rutas y no modifica ninguna.

### Requirement: Rutas antiguas legibles en la transición
En la versión de transición las rutas anteriores de configuración, estado y sockets SHALL seguir resolviendo a las nuevas, para que los scripts que las citan sigan funcionando.

#### Scenario: Herramienta con la ruta antigua
- **GIVEN** un Linux migrado a la versión de transición, **WHEN** se ejecuta `atenea-one status --socket /run/atenea/<id>/status.sock`, **THEN** muestra el estado de esa red.

### Requirement: Volver a la versión anterior
Desde la versión de transición, reinstalar la versión anterior SHALL conservar la identidad y las redes del dispositivo.

#### Scenario: Retroceso en Linux
- **GIVEN** un Linux migrado a la versión de transición, **WHEN** se instala el paquete de la versión anterior, **THEN** el dispositivo sigue en línea en sus redes con la misma identidad.

### Requirement: Preferencias del escritorio
Al actualizar el escritorio, el sistema SHALL conservar el historial, los nombres locales, la última sección abierta y el arranque al iniciar sesión, sin duplicar este último.

#### Scenario: Arranque al iniciar sesión
- **GIVEN** un escritorio con arranque al iniciar sesión activado, **WHEN** se actualiza y se reinicia la sesión, **THEN** se abre una sola instancia, la del binario nuevo, con el historial anterior.

### Requirement: Servidor sin pérdida de datos
Desplegar la versión de transición sobre un servidor existente SHALL conservar la base de datos, los certificados, el estado del proveedor de identidad y el archivado de copias.

#### Scenario: Despliegue sobre la pila existente
- **GIVEN** una pila de servidor de la versión anterior con redes y usuarios, **WHEN** se despliega la versión de transición, **THEN** el panel muestra las mismas redes y usuarios, el certificado HTTPS no se reemite y la siguiente copia programada termina bien.

### Requirement: Retirada de la compatibilidad
La versión de retirada SHALL borrar las rutas antiguas que dejó la transición y SHALL negarse a instalarse sobre una instalación que no haya pasado por la transición.

#### Scenario: Desde la transición
- **GIVEN** un Linux con la versión de transición, **WHEN** se actualiza a la de retirada, **THEN** ya no existen `/etc/atenea`, `/var/lib/atenea` ni `/run/atenea` y el dispositivo sigue en línea en sus redes.

#### Scenario: Salto directo
- **GIVEN** un equipo con la versión anterior a la transición, **WHEN** se intenta instalar directamente la de retirada, **THEN** la instalación se detiene con un mensaje que pide instalar antes la versión de transición y el estado del dispositivo queda intacto.
