# notas-de-dispositivo Specification

## Purpose

Un administrador puede dejar una nota de texto sobre cada dispositivo de una red (para qué sirve, quién lo usa, qué pasó) y ver de un vistazo qué dispositivos tienen nota. Las notas son solo para administradores: no forman parte de la configuración firmada ni se muestran a miembros ni a asistentes de IA.

## Requirements

### Requirement: Guardar y borrar la nota de un dispositivo
El sistema SHALL permitir a un administrador de la red guardar una nota de 1 a 500 caracteres en cualquier dispositivo de la red, sustituir la existente o borrarla.

#### Scenario: Guardar y leer la nota
- **GIVEN** un administrador y un dispositivo sin nota, **WHEN** guarda la nota «Router del almacén», **THEN** al consultarla recibe esa nota y la fecha de su última modificación.

#### Scenario: Nota inválida
- **GIVEN** un administrador, **WHEN** guarda una nota vacía o de más de 500 caracteres, **THEN** se rechaza y la nota anterior no cambia.

#### Scenario: Borrar la nota
- **GIVEN** un dispositivo con nota, **WHEN** el administrador la borra, **THEN** al consultarla no hay nota.

### Requirement: Las notas son privadas de los administradores
El sistema SHALL denegar la lectura y la escritura de notas a quien no sea administrador de la red, incluidos los miembros por invitación y los tokens de servicio, y no SHALL incluirlas en la lista general de dispositivos.

#### Scenario: Un miembro intenta leer una nota
- **GIVEN** un miembro de la red sin rol de administrador, **WHEN** consulta la nota de un dispositivo, **THEN** recibe un error de permiso y ningún texto de la nota.

#### Scenario: Un token de servicio intenta leer una nota
- **GIVEN** un token de servicio de solo lectura, **WHEN** consulta la nota de un dispositivo, **THEN** recibe un error de permiso.

### Requirement: Auditar los cambios de nota sin guardar su contenido
El sistema SHALL registrar en la auditoría quién guardó o borró una nota y cuándo, sin copiar su texto.

#### Scenario: Auditoría de una nota
- **GIVEN** un administrador que guarda una nota, **WHEN** se consulta la auditoría de la red, **THEN** aparece el cambio con su autor y sin el texto de la nota.

### Requirement: Editar la nota desde el detalle del dispositivo
El sistema SHALL mostrar a los administradores, en el detalle de cada dispositivo del panel, la nota con acciones para guardarla y borrarla, y no SHALL mostrar nada de esto a quien solo puede leer.

#### Scenario: Editar desde el panel
- **GIVEN** un administrador con el detalle de un dispositivo abierto, **WHEN** escribe una nota y pulsa «Guardar nota», **THEN** la nota queda visible en ese detalle.

#### Scenario: Panel de solo lectura
- **GIVEN** un usuario sin rol de administrador, **WHEN** abre el detalle de un dispositivo, **THEN** no ve la sección de nota.

### Requirement: Ver y buscar las notas en el inventario
El sistema SHALL marcar en el inventario de los administradores los dispositivos que tienen nota y SHALL incluir el texto de las notas en la búsqueda de dispositivos.

#### Scenario: Buscar por el texto de una nota
- **GIVEN** un dispositivo con la nota «Router del almacén» y otro sin nota, **WHEN** un administrador busca «almacén», **THEN** solo se lista el dispositivo con esa nota, marcado como «Con nota».

#### Scenario: Un miembro no ve marcas ni busca en notas
- **GIVEN** un usuario sin rol de administrador, **WHEN** busca «almacén» en el inventario, **THEN** no se listan dispositivos por el texto de ninguna nota ni se ven marcas de nota.
