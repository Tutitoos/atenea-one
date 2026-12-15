// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Edición de `[services] publish` en el `agent.toml` de una red (ADR-024); la comparten la CLI y el móvil.
use toml_edit::{DocumentMut, Item, Value};

/// Fija `[services] publish` conservando el resto del texto (comentarios, orden, espacios).
/// `Ok(None)`: ya estaba así (apagar sin clave equivale a apagado: no añade nada).
pub fn set_publish(text: &str, on: bool) -> Result<Option<String>, String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e| format!("agent.toml no válido; no se ha cambiado nada: {e}"))?;
    let services = doc.entry("services").or_insert_with(toml_edit::table);
    let table = services
        .as_table_like_mut()
        .ok_or("agent.toml: `services` no es una tabla; no se ha cambiado nada")?;
    match table.get("publish").map(Item::as_bool) {
        Some(Some(now)) if now == on => return Ok(None),
        None if !on => return Ok(None),
        _ => {}
    }
    match table.get_mut("publish") {
        Some(Item::Value(v)) => {
            let decor = v.decor().clone();
            *v = Value::from(on);
            *v.decor_mut() = decor;
        }
        _ => {
            table.insert("publish", toml_edit::value(on));
        }
    }
    // `[[services.entry]]` sin `[services]` deja la tabla implícita: sin cabecera no se vería la clave.
    if let Some(t) = services.as_table_mut() {
        t.set_implicit(false);
    }
    Ok(Some(doc.to_string()))
}

#[cfg(test)]
mod tests {
    use super::set_publish;

    #[test]
    fn set_publish_edits_only_the_flag_and_is_idempotent() {
        // Sin sección: se añade al final; apagar sin clave no cambia nada.
        let base = "# configuración\ninterface = \"atenea-one0\"  # comentario\n\n[sync]\nurl = \"https://panel.example.org\"\n";
        assert_eq!(set_publish(base, false).unwrap(), None);
        let on = set_publish(base, true).unwrap().unwrap();
        assert!(on.starts_with(base), "{on}");
        assert_eq!(on[base.len()..].trim(), "[services]\npublish = true");
        assert_eq!(set_publish(&on, true).unwrap(), None);
        // Existente: cambia solo el valor y conserva comentarios y el resto exacto.
        let existing = "a = 1\n[services]\n# nota\npublish = false # off\nexclude = [22]\n\n[[services.entry]]\nport = 8080\n";
        let on = set_publish(existing, true).unwrap().unwrap();
        assert_eq!(on, existing.replace("publish = false", "publish = true"));
        assert_eq!(set_publish(&on, false).unwrap().unwrap(), existing);
        // Sección sin la clave, solo con entradas `[[services.entry]]`.
        let entries = "a = 1\n\n[[services.entry]]\nport = 8080\n";
        let on = set_publish(entries, true).unwrap().unwrap();
        let parsed: toml::Table = toml::from_str(&on).unwrap();
        assert_eq!(parsed["services"]["publish"].as_bool(), Some(true));
        assert_eq!(
            parsed["services"]["entry"][0]["port"].as_integer(),
            Some(8080)
        );
        assert!(on.contains("[[services.entry]]\nport = 8080"), "{on}");
        // Sin salto de línea final.
        let on = set_publish("a = 1", true).unwrap().unwrap();
        assert_eq!(
            toml::from_str::<toml::Table>(&on).unwrap()["services"]["publish"].as_bool(),
            Some(true)
        );
    }

    #[test]
    fn set_publish_rejects_invalid_files() {
        assert!(
            set_publish("a = = 1", true)
                .unwrap_err()
                .contains("no se ha cambiado nada")
        );
        assert!(
            set_publish("services = 3\n", true)
                .unwrap_err()
                .contains("no es una tabla")
        );
    }
}
