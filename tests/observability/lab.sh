#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
set -euo pipefail
cargo build --release --locked -p atenea-one-cli -p atenea-one-agent -p atenea-one-control-plane -p atenea-one-coordinator -p atenea-one-relay
export PATH="$CARGO_TARGET_DIR/release:$PATH"
export ATENEA_ONE_CP_METRICS_LISTEN=0.0.0.0:9101 ATENEA_ONE_COORD_METRICS_LISTEN=0.0.0.0:9102 ATENEA_ONE_RELAY_METRICS_LISTEN=0.0.0.0:9103
for attempt in $(seq 1 60); do pg_isready -h postgres -U postgres >/dev/null 2>&1 && break; sleep 1; done
bash tests/e2e-panel/lab.sh setup
python3 tests/observability/traffic.py
# Mantiene servicios y namespaces mientras Prometheus/Alloy consumen las muestras.
sleep infinity
