// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Variables de entorno de los servidores durante el cambio de nombre (ADR-042): se leen `ATENEA_ONE_*` y, si
//! faltan, las antiguas `ATENEA_*`, con un aviso por cada una.
// shortcut: la lectura de los nombres `ATENEA_*` se borra en la versión de retirada (renombrar-a-atenea-one, fase 11).

/// `ATENEA_ONE_<sufijo>`, o `ATENEA_<sufijo>` si falta. El aviso lo da `warn_legacy` para toda la familia.
pub fn var(suffix: &str) -> Option<String> {
    std::env::var(format!("ATENEA_ONE_{suffix}"))
        .or_else(|_| std::env::var(format!("ATENEA_{suffix}")))
        .ok()
}

/// Avisa de cada `ATENEA_<prefijo>*` definida sin su `ATENEA_ONE_<prefijo>*`, que es la que se está usando.
pub fn warn_legacy(prefix: &str) {
    for name in legacy(
        prefix,
        std::env::vars_os().filter_map(|(k, _)| k.into_string().ok()),
    ) {
        tracing::warn!(
            "{name} está obsoleta y se retirará: usa ATENEA_ONE_{}",
            &name["ATENEA_".len()..]
        );
    }
}

fn legacy(prefix: &str, names: impl Iterator<Item = String>) -> Vec<String> {
    let names: Vec<String> = names.collect();
    let old = format!("ATENEA_{prefix}");
    let mut found: Vec<String> = names
        .iter()
        .filter(|n| n.starts_with(&old))
        .filter(|n| !names.contains(&format!("ATENEA_ONE_{}", &n["ATENEA_".len()..])))
        .cloned()
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::legacy;

    #[test]
    fn solo_avisa_de_las_antiguas_sin_sustituta() {
        let names = [
            "ATENEA_CP_LISTEN",
            "ATENEA_CP_PUBLIC_URL",
            "ATENEA_ONE_CP_PUBLIC_URL",
            "ATENEA_ONE_CP_X",
            "ATENEA_COORD_LISTEN",
            "PATH",
        ];
        assert_eq!(
            legacy("CP_", names.iter().map(|s| (*s).to_owned())),
            ["ATENEA_CP_LISTEN"]
        );
        assert_eq!(
            legacy("COORD_", names.iter().map(|s| (*s).to_owned())),
            ["ATENEA_COORD_LISTEN"]
        );
        assert!(legacy("RELAY_", names.iter().map(|s| (*s).to_owned())).is_empty());
    }
}
