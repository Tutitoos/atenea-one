# Contribuir

1. Abre un issue antes de cambios grandes; los cambios de protocolo o criptografía requieren un ADR en `docs/architecture/`.
2. Rama desde `main`, un tema por PR.
3. Ejecuta `scripts/check.sh` antes de abrir el PR (`--completo` añade la integración con PostgreSQL, `cargo deny`, `pnpm audit` y `govulncheck`, como los jobs de Linux de CI); macOS, Windows e infraestructura solo los prueba CI.
4. No incluyas secretos, claves, inventarios, volcados, logs ni capturas reales. Solo datos sintéticos en `tests/fixtures/`.
5. Las PRs externas se validan sin secretos ni permisos de publicación.

Al contribuir aceptas que tu aportación se licencia bajo Apache-2.0.
