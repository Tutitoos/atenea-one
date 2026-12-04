# inventario-de-dispositivos Specification

## Purpose

El inventario de dispositivos de una red permite localizar rápido los equipos que no responden. Cada fila ya muestra su estado de conexión; el filtro permite acotar la lista por ese mismo estado.

## Requirements

### Requirement: Filtrar el inventario por conexión
El sistema SHALL ofrecer en el inventario un filtro «Conexión» con las opciones Todas, En línea, Informe antiguo, Sin conexión y Desconocida, que muestra solo los dispositivos cuyo estado de conexión visible coincide.

#### Scenario: Filtrar por sin conexión
- **GIVEN** un inventario con un dispositivo en línea y otro sin conexión, **WHEN** se elige «Sin conexión», **THEN** solo se lista el dispositivo sin conexión.

#### Scenario: Estado que cambia con el tiempo
- **GIVEN** un dispositivo cuyo último informe tiene 80 segundos y el filtro «En línea», **WHEN** pasan 11 segundos sin informe nuevo, **THEN** el dispositivo deja de listarse como en línea y pasa a «Informe antiguo».

### Requirement: Combinar el filtro de conexión con los demás
El sistema SHALL aplicar el filtro de conexión junto con la búsqueda, el estado y el tipo, y «Limpiar filtros» lo restablece a Todas.

#### Scenario: Combinación sin resultados
- **GIVEN** el filtro «Sin conexión» y una búsqueda que solo coincide con un dispositivo en línea, **WHEN** se muestran los resultados, **THEN** aparece «Ningún resultado para el filtro.» con la acción «Limpiar filtros».

#### Scenario: Limpiar filtros
- **GIVEN** el filtro «Sin conexión» activo y sin resultados, **WHEN** se pulsa «Limpiar filtros», **THEN** el filtro vuelve a «Todas» y se listan todos los dispositivos.
