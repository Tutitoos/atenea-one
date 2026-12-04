# comprobacion-de-documentacion Specification

## Purpose

La documentación de auditoría enlaza código real y no contiene secretos ni rutas personales. Una comprobación automática lo vigila en cada ejecución de `scripts/check.sh`, para que un enlace roto no llegue a `main`.

## Requirements

### Requirement: Enlaces de auditoría vigentes
El sistema SHALL fallar la comprobación local cuando un documento de `docs/audit/` enlace un fichero o un fragmento que no existe.

#### Scenario: Enlace a un fichero movido
- **GIVEN** un documento de `docs/audit/` que enlaza un fichero que ya no existe, **WHEN** se ejecuta `scripts/check.sh`, **THEN** termina con error e indica el documento y el enlace roto.

#### Scenario: Documentación consistente
- **GIVEN** que todos los enlaces locales de `docs/audit/` existen, **WHEN** se ejecuta `scripts/check.sh`, **THEN** la comprobación de documentación pasa.

### Requirement: Higiene de la documentación de auditoría
El sistema SHALL rechazar en `docs/audit/` credenciales literales, claves privadas y rutas personales absolutas.

#### Scenario: Credencial literal en un documento
- **GIVEN** un documento de `docs/audit/` con un token de GitHub literal, **WHEN** se ejecuta `scripts/check.sh`, **THEN** termina con error indicando documento y línea.
