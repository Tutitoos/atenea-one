<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# Firma externa de la clave raíz

Cómo emitir certificados de emisor sin que la semilla raíz esté en un fichero de la estación de administración ([ADR-043](../architecture/ADR-043-firma-externa-de-la-raiz.md), custodia en [ADR-005](../architecture/ADR-005-custodia-clave-raiz.md)). La CLI no conoce ningún token: llama a un programa que escribes tú.

## Contrato del firmante

- Un ejecutable sin argumentos (los argumentos van dentro de un envoltorio).
- Lee de **stdin** los bytes que hay que firmar y escribe en **stdout** exactamente **64 bytes**: la firma Ed25519 en bruto, sin hexadecimal ni formato. Los mensajes para el operador van a stderr.
- Código de salida 0. Cualquier otra cosa, otra longitud o no responder en 120 s (`--root-signer-timeout`) cancela la emisión sin escribir nada.
- Los bytes a firmar son el prefijo de dominio `atenea-one/issuer-cert/v1\0` más el cuerpo del certificado: el firmante debe firmarlos tal cual, **sin** volver a aplicar hash ni prefijo (Ed25519 en bruto, no `Ed25519ph`).
- La CLI verifica la firma contra la clave pública raíz antes de escribir: un token equivocado o una clave rotada dan un error claro.

## Uso

```sh
# Una vez: la clave pública raíz en un fichero (desde la semilla o desde el valor que exporte el token).
atenea-one root-public --hex <64 dígitos hex> --out raiz.pub

# Certificar un emisor con el firmante externo.
atenea-one issuer-cert --root-public raiz.pub --root-signer ./firmar-raiz.sh \
  --issuer-pub <64 dígitos hex> --network-id <32 dígitos hex> --serial 1 --valid-days 30 --out issuer.cert

# O generar clave de emisor y certificado a la vez.
atenea-one issuer-init --root-public raiz.pub --root-signer ./firmar-raiz.sh \
  --network-id <32 dígitos hex> --serial 1 --out-dir emisor/
```

`--root` (semilla en fichero) y `--root-signer` son excluyentes.

## Envoltorio de ejemplo (sintético)

Con una herramienta de token que firma Ed25519 en bruto desde stdin, el envoltorio es de una línea. `mi-token` es un nombre inventado: sustitúyelo por la herramienta real y comprueba antes, con un mensaje cualquiera, que la firma que devuelve verifica con la clave pública raíz.

```sh
#!/bin/sh
exec mi-token sign --algorithm ed25519 --raw --key raiz
```

## Sin comprobar

Ningún token real: solo se ha ensayado con un firmante software. Antes de usar un token en producción hay que ensayar la emisión y la rotación de la raíz con él. Hoy no hay token adoptado: el responsable aceptó la custodia de laboratorio ([ADR-005](../architecture/ADR-005-custodia-clave-raiz.md), 2026-12-15).
