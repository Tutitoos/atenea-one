// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Variables de entorno de los servidores (ADR-042): solo se leen `ATENEA_ONE_*`. Las antiguas `ATENEA_*` se
//! ignoran y `warn_legacy` avisa de cada una sin sustituta.

/// `ATENEA_ONE_<sufijo>`.
pub fn var(suffix: &str) -> Option<String> {
    std::env::var(format!("ATENEA_ONE_{suffix}")).ok()
}

/// Avisa de cada `ATENEA_<prefijo>*` definida sin su `ATENEA_ONE_<prefijo>*`, que es la que se ignora.
pub fn warn_legacy(prefix: &str) {
    for name in legacy(
        prefix,
        std::env::vars_os().filter_map(|(k, _)| k.into_string().ok()),
    ) {
        tracing::warn!("{}", aviso(&name));
    }
}

/// Texto del aviso para una variable antigua `ATENEA_<sufijo>` que se ignora.
fn aviso(name: &str) -> String {
    format!(
        "{name} se ignora desde la versión de retirada: usa ATENEA_ONE_{}",
        &name["ATENEA_".len()..]
    )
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
    use super::{aviso, legacy};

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

    #[test]
    fn el_aviso_dice_que_se_ignora_y_da_el_nombre_nuevo() {
        assert_eq!(
            aviso("ATENEA_CP_LISTEN"),
            "ATENEA_CP_LISTEN se ignora desde la versión de retirada: usa ATENEA_ONE_CP_LISTEN"
        );
    }
}
