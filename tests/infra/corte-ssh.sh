#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Reproduce el incidente del 2026-12-14 (docs/operations/v0.1.46.md §6): Ansible entraba al nodo por el túnel de Atenea,
# que depende del relay. Corta el SSH del nodo en cuanto desaparece el proyecto Compose anterior y solo lo devuelve
# cuando el relay del proyecto nuevo está sano. Si el despliegue necesitara la sesión para arrancar el proyecto nuevo,
# el corte no terminaría nunca. Uso: corte-ssh.sh PROYECTO_ANTERIOR PROYECTO_NUEVO REGISTRO PLAZO
set -euo pipefail
old=$1 new=$2 log=$3 deadline=$4
present() {
    docker compose ls --all --format json | python3 -c 'import json, sys; sys.exit(0 if any(p["Name"] == sys.argv[1] for p in json.load(sys.stdin)) else 1)' "$1"
}
until ! present "$old"; do sleep 0.2; done
nft -f - <<'EOF'
table inet corte_ssh {
    chain entrada {
        type filter hook input priority -10;
        tcp dport 22 drop
    }
}
EOF
pkill -f '^sshd(-session)?: operador' || true
echo "corte $(date +%s)" > "$log"
for ((i = 0; i < deadline; i++)); do
    id=$(docker compose --project-name "$new" ps -q relay 2>/dev/null || true)
    if [[ -n $id && $(docker inspect -f '{{.State.Health.Status}}' "$id" 2>/dev/null) == healthy ]]; then
        nft delete table inet corte_ssh
        echo "vuelta $(date +%s)" >> "$log"
        exit 0
    fi
    sleep 1
done
nft delete table inet corte_ssh
echo "SIN VUELTA: el relay de $new no llegó a estar sano en $deadline s" >> "$log"
exit 1
