---
name: "firma-externa-de-la-raiz"
description: "La CLI emite certificados de emisor con un firmante externo para la raíz, sin depender de un token concreto."
created_at: "2026-12-15T16:00:00Z"

created_by:
  tool: "omp"
  model:
    name: "Claude Sonnet"
    version: "5.5"
    reasoning_effort: "low"
---

# Firma externa de la clave raíz

## Goal

Cerrar el código de P1 (ADR-005): la raíz puede vivir en un token sin que la CLI conozca el token. El token lo elige el responsable después.

## Decisions

- ADR: escribir ADR-043 «Firma externa de la clave raíz» antes del código (aceptado por el responsable el 2026-12-15, con el límite de 120 s del firmante).
- Contrato por entrada/salida estándar, no PKCS#11 (en lugar de enlazar una biblioteca de token: `unsafe` prohibido y token aún sin elegir).
- Verificar la firma contra la clave pública antes de escribir (en lugar de confiar en el firmante).
- Fuera de alcance: elegir o comprar el token, envoltorios para un token concreto, firma de otras cosas que no sean certificados de emisor, cambiar formato o dominios, publicar o desplegar.

## Phases

### Phase 1: ADR y comando `root-public`

ADR-043 aceptado, enmienda de ADR-005 (apunta a ADR-043) y `root-public` que escribe la clave pública a fichero.

**Contracts**

```rust
// apps/cli/src/issue.rs
pub fn root_public(from: RootPublicSource, out: &Path) -> Result<(), String>;
pub enum RootPublicSource { Seed(PathBuf), Hex(String) }
```

**Tests**

- `apps/cli/tests/root_public.rs`: desde semilla y desde hex dan la misma clave; longitud distinta de 32 bytes se rechaza.

- [x] Aceptar ADR-043 y enmendar ADR-005 y `docs/operations/pendientes.md` (P1: código hecho, falta el token).
- [x] Añadir `Cmd::RootPublic` en `apps/cli/src/main.rs` y `root_public` en `issue.rs`, con `write_new`/`write_secret` como `root_init`.
- [ ] Verificar con `scripts/check.sh` (o `cargo test -p atenea-one-cli --test root_public`).

### Phase 2: Emisión con `--root-signer`

`issuer-init` e `issuer-cert` aceptan `--root-public` + `--root-signer` como alternativa excluyente a `--root`.

**Contracts**

```rust
// crates/identity/src/lib.rs
impl IssuerCert {
    /// Bytes que la raíz debe firmar: dominio + 114 bytes del cuerpo.
    pub fn unsigned(root: &PublicKey, network_id: NetworkId, issuer_serial: u64, not_before: u64, not_after: u64, issuer_pubkey: PublicKey, next_anchor: Option<PublicKey>) -> Result<Self, Error>;
    pub fn signing_input(&self) -> Vec<u8>;
    /// Cierra un certificado con una firma externa y la verifica contra la raíz.
    pub fn with_signature(self, root: &PublicKey, sig: [u8; 64]) -> Result<Self, Error>;
}
// apps/cli/src/issue.rs
fn run_root_signer(program: &Path, input: &[u8], timeout: Duration) -> Result<[u8; 64], String>; // `--root-signer-timeout`, 120 s por defecto
```

**Tests**

- `crates/identity` (unitarias): certificado con firma externa de la raíz correcta es idéntico byte a byte al de `issue`; firma de otra clave o alterada → `Error`.
- `apps/cli/tests/root_signer.rs` (aceptación, firmante = script de prueba con la clave de prueba): emisión correcta; firma de otra clave, salida de 63 bytes, código de salida ≠ 0 y cuelgue (con `--root-signer-timeout 1`) no dejan fichero; `--root` con `--root-signer` se rechaza. Mutación de control: quitar la verificación hace fallar el caso de otra clave.

- [x] Refactorizar `IssuerCert::issue` para reutilizar `signing_input`/`with_signature` sin cambiar su salida (hay pruebas existentes de `issue`).
- [x] Añadir `--root-public`/`--root-signer` a `IssuerInit` e `IssuerCert` (patrón de `read_seed(root)` en `issuer_init`), escribir con `write_atomic`.
- [x] Documentar en `docs/operations/` el contrato del firmante con un ejemplo sintético de envoltorio.
- [ ] Verificar con `scripts/check.sh`. Sin comprobar: token real.

## Next step

Ejecuta `/openspec-apply-change` para implementar la primera fase.
