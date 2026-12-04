---
name: "<!-- nombre del cambio -->"
description: "<!-- una frase -->"
created_at: "<!-- YYYY-MM-DDTHH:MM:SSZ -->"

created_by:
  tool: "<!-- p. ej. omp -->"
  model:
    name: "<!-- p. ej. Claude Sonnet -->"
    version: "<!-- p. ej. 5.5 -->"
    reasoning_effort: "<!-- low | medium | high -->"
---

# <!-- Título del plan -->

## Goal

<!-- 1-3 frases: qué se construye y por qué importa -->

## Decisions

- ADR: <!-- ADR existente que aplica, ADR que hay que escribir antes del código, o ninguno -->
- <!-- elección o supuesto (en lugar de <alternativa descartada>, si no es obvio) -->
- Fuera de alcance: <!-- lo que este cambio no hace -->

## Phases

### Phase 1: <!-- corte vertical -->

<!-- Qué entrega esta fase -->

**Contracts**

```<!-- lenguaje del contrato -->
<!-- Tipo de contrato, como comentario -->
<!-- firma -->
```

**Tests**

- `<!-- suite de pruebas -->`: <!-- comportamientos que cubre -->

- [ ] <!-- tarea -->
- [ ] Verificar con `scripts/check.sh` (o los comandos acotados que cubran lo tocado). Si hay un entorno barato, comprobar además el comportamiento de la fase en la aplicación en ejecución; si no, anotar aquí qué no se comprobó y por qué. Corregir lo que falle.

## Next step

Ejecuta `/openspec-apply-change` para implementar la primera fase.
