# dispositivos-inactivos Specification

## Purpose

Un administrador ve de un vistazo qué dispositivos aprobados de la red han dejado de informar, sin recorrer el inventario. «Inactivo» es una declaración del propio agente (su último informe), no una comprobación independiente de que el equipo esté caído.

## Requirements

### Requirement: Listar los dispositivos aprobados que no informan
El sistema SHALL ofrecer en el grupo «Observabilidad» del panel una vista «Inactivos» que liste los dispositivos aprobados de la red que no tienen ningún informe del agente o cuyo último informe tiene más de 300 segundos.

#### Scenario: Aprobado sin informe
- **GIVEN** un dispositivo aprobado que nunca ha enviado un informe, **WHEN** se abre la vista «Inactivos», **THEN** aparece con su nombre y el texto «Sin informe».

#### Scenario: Aprobado con informe antiguo
- **GIVEN** un dispositivo aprobado cuyo último informe tiene 400 segundos, **WHEN** se abre la vista, **THEN** aparece con su nombre y su antigüedad en segundos.

#### Scenario: El umbral es exacto
- **GIVEN** un dispositivo aprobado con un informe de 300 segundos y otro con uno de 301, **WHEN** se abre la vista, **THEN** solo aparece el de 301.

#### Scenario: La antigüedad sigue creciendo
- **GIVEN** un dispositivo con un informe de 290 segundos y la vista abierta, **WHEN** pasan 20 segundos sin informe nuevo, **THEN** el dispositivo pasa a aparecer en la lista sin recargar la página.

### Requirement: Solo dispositivos aprobados
El sistema SHALL excluir de la vista los dispositivos pendientes y los revocados, tengan o no informe.

#### Scenario: Pendiente y revocado
- **GIVEN** un dispositivo pendiente sin informe y otro revocado sin informe, **WHEN** se abre la vista, **THEN** ninguno aparece.

### Requirement: Orden y lista vacía
El sistema SHALL listar primero los dispositivos sin informe y después los demás de mayor a menor antigüedad, y SHALL mostrar «Todos los dispositivos aprobados han informado.» cuando no haya ninguno.

#### Scenario: Orden
- **GIVEN** un dispositivo con informe de 400 s, otro con informe de 900 s y otro sin informe, **WHEN** se abre la vista, **THEN** el orden es el sin informe, el de 900 s y el de 400 s.

#### Scenario: Nadie inactivo
- **GIVEN** que todos los dispositivos aprobados informaron hace menos de 300 segundos, **WHEN** se abre la vista, **THEN** se muestra «Todos los dispositivos aprobados han informado.».

### Requirement: Sin consultas nuevas
El sistema SHALL construir la vista con los dispositivos que el panel ya carga, sin añadir peticiones a la API.

#### Scenario: Sin peticiones propias
- **GIVEN** el panel con los dispositivos ya cargados, **WHEN** se abre la vista «Inactivos», **THEN** no se envía ninguna petición adicional a la API.
