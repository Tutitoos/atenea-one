## Purpose

Emitir certificados de emisor con una clave raíz que no tiene por qué estar en un fichero de la estación de administración.

## ADDED Requirements

### Requirement: Emisión con firmante externo
El sistema SHALL emitir un certificado de emisor cuando la raíz firma mediante un programa externo indicado por el operador, sin que la CLI lea nunca la semilla raíz. El certificado resultante SHALL ser idéntico en formato al emitido con la semilla y verificarse igual en agentes y control plane.

#### Scenario: Firmante correcto
- **GIVEN** una clave pública raíz y un firmante que devuelve una firma válida, **WHEN** el operador emite el certificado, **THEN** se escribe un certificado que verifica con esa raíz.

#### Scenario: Raíz y semilla a la vez
- **GIVEN** que el operador indica a la vez la semilla y un firmante, **WHEN** lanza la emisión, **THEN** la CLI se niega sin escribir nada.

### Requirement: Firma comprobada antes de escribir
El sistema SHALL comprobar la firma devuelta contra la clave pública raíz y no escribir ningún certificado si no verifica, si el firmante falla, si devuelve una longitud distinta de 64 bytes o si no responde en 120 segundos.

#### Scenario: Firma de otra clave
- **GIVEN** un firmante que responde con la firma de una clave distinta de la raíz indicada, **WHEN** el operador emite el certificado, **THEN** la CLI falla con un error claro y no deja ningún fichero.

#### Scenario: Firmante que falla
- **GIVEN** un firmante que sale con error o devuelve menos de 64 bytes, **WHEN** el operador emite el certificado, **THEN** la CLI falla y no deja ningún fichero.

### Requirement: Clave pública raíz en fichero
El sistema SHALL poder escribir la clave pública raíz a un fichero a partir de la semilla o de un valor hexadecimal, para usarla con el firmante externo.

#### Scenario: Desde hexadecimal
- **GIVEN** una clave pública en hexadecimal de 32 bytes, **WHEN** el operador la importa, **THEN** se escribe el fichero y una clave de otra longitud se rechaza.
