// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Administración delegada (ADR-026): las peticiones firmadas a `/api/v1/device/admin/` y las escrituras que la
//! interfaz móvil pide con una lista cerrada de operaciones. La CLI usa las mismas piezas de bajo nivel
//! (`call`, validadores) y pone encima su propia salida.
use crate::signed;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

const BASE: &str = "/api/v1/device/admin";

/// La red y la identidad con la que se firma.
pub struct Target {
    pub url: String,
    pub device_id: String,
    pub dir: PathBuf,
}

/// Traduce la respuesta de error del servidor; ninguna lleva datos del cuerpo salvo el código estable.
pub fn message(status: u16, body: &str) -> String {
    let code = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("error")?.get("code")?.as_str().map(str::to_owned));
    let text = match (status, code.as_deref()) {
        (403, Some("grant_missing")) => {
            "este dispositivo no tiene ese permiso en la red: pídeselo a un administrador"
        }
        (403, Some("out_of_scope")) => {
            "fuera del alcance que un administrador concedió a este dispositivo"
        }
        (403, Some("device_not_approved")) => "este dispositivo no está aprobado en la red",
        (401, _) => {
            "firma rechazada: comprueba el reloj del equipo y que el dispositivo no esté revocado"
        }
        (404, Some("not_found")) => "no encontrado en esta red",
        (404, _) => "el servidor no admite administración delegada (actualiza el control plane)",
        (409, Some("fingerprint_mismatch")) => "la huella no coincide con la del dispositivo",
        (409, Some("device_not_pending")) => "el dispositivo ya no está pendiente",
        (409, Some("join_code_limit")) => {
            "hay demasiados códigos vivos de este dispositivo: espera a que caduquen o se usen"
        }
        (409, Some("policy_overflow")) => "se alcanzó el máximo de políticas",
        (409, Some("grant_limit")) => "se alcanzó el máximo de permisos concedidos",
        (409, Some("device_not_approved")) => "el dispositivo de destino no está aprobado",
        (403, Some("grant_self")) => "un dispositivo no cambia sus propios permisos",
        (403, Some("grant_exceeds_own")) => {
            "no se pueden dar más permisos ni más alcance de los propios, ni write:grants"
        }
        (403, Some("grant_not_yours")) => {
            "solo se cambian o retiran los permisos que diste tú, no los de un administrador"
        }
        (400, Some("invalid_grant")) => "permisos o alcance no válidos",
        (400, Some("invalid_ttl")) => "la caducidad debe estar entre 60 y 3600 segundos",
        (400, Some("invalid_selector")) => {
            "un dispositivo de la política no existe en la red o está revocado"
        }
        (400, Some("invalid_ports")) => "puertos o protocolo no válidos",
        (429, _) => "demasiadas peticiones; inténtalo más tarde",
        (500..=599, _) => "control plane no disponible",
        _ => return format!("respuesta inesperada del servidor (HTTP {status})"),
    };
    text.into()
}

/// Petición firmada con la identidad del dispositivo; devuelve el JSON del servidor.
pub fn call(t: &Target, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let bytes = body.map(Value::to_string).unwrap_or_default();
    let reply = signed(
        &t.url,
        &t.device_id,
        &t.dir,
        method,
        &format!("{BASE}{path}"),
        bytes.as_bytes(),
    )?;
    if !(200..300).contains(&reply.status) {
        return Err(message(reply.status, &reply.body));
    }
    Ok(serde_json::from_str(&reply.body).unwrap_or(Value::Null))
}

pub fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("-")
}

pub fn looks_like_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Una huella completa: 8 grupos de 4 hex en minúsculas separados por guiones.
pub fn valid_fingerprint(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.len() == 8
        && groups
            .iter()
            .all(|g| g.len() == 4 && g.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// Rango de puertos de una política; solo existe con tcp o udp (`tcp_or_udp`). Sin texto, todos.
pub fn ports(tcp_or_udp: bool, text: Option<&str>) -> Result<(u16, u16), String> {
    let Some(text) = text else { return Ok((0, 0)) };
    if !tcp_or_udp {
        return Err("los puertos solo existen con el protocolo tcp o udp".into());
    }
    let port = |s: &str| {
        s.parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| format!("puerto no válido: {s}"))
    };
    let (min, max) = match text.split_once('-') {
        Some((a, b)) => (port(a)?, port(b)?),
        None => {
            let p = port(text)?;
            (p, p)
        }
    };
    if min > max {
        return Err("el rango de puertos va de menor a mayor".into());
    }
    Ok((min, max))
}

/// Número de protocolo IP de la política; `None` si no es uno de los cinco admitidos.
pub fn proto_number(name: &str) -> Option<u8> {
    match name {
        "any" => Some(0),
        "icmp" => Some(1),
        "tcp" => Some(6),
        "udp" => Some(17),
        "icmpv6" => Some(58),
        _ => None,
    }
}

pub fn devices(t: &Target) -> Result<Vec<Value>, String> {
    match call(t, "GET", "/devices", None)? {
        Value::Array(list) => Ok(list),
        _ => Err("respuesta inesperada del servidor".into()),
    }
}

/// Id de un dispositivo dado por id o por nombre; un nombre debe ser único entre los no revocados.
pub fn device_id(t: &Target, spec: &str) -> Result<String, String> {
    if looks_like_uuid(spec) {
        return Ok(spec.to_lowercase());
    }
    pick(&devices(t)?, spec)
}

pub fn pick(list: &[Value], name: &str) -> Result<String, String> {
    let found: Vec<&Value> = list
        .iter()
        .filter(|d| text(d, "name") == name && text(d, "status") != "revoked")
        .collect();
    match found.as_slice() {
        [one] => Ok(text(one, "id").to_owned()),
        [] => Err(format!("ningún dispositivo se llama «{name}»; usa su id")),
        _ => Err(format!(
            "hay varios dispositivos llamados «{name}»; usa su id"
        )),
    }
}

pub fn scope_text(scope: &Value) -> String {
    match text(scope, "kind") {
        "network" => "toda la red".to_owned(),
        "devices" => format!(
            "{} dispositivo(s) concretos",
            scope["devices"].as_array().map_or(0, Vec::len)
        ),
        _ => "los dispositivos que dio de alta y él mismo".into(),
    }
}

/// Permisos que un dispositivo puede conceder: la lista cerrada del servidor sin `write:grants`, que solo da un administrador.
const GRANTABLE: [&str; 6] = [
    "read:devices",
    "read:policies",
    "write:join-codes",
    "write:approve-devices",
    "write:policies",
    "write:revoke-devices",
];

pub fn permissions(list: &[String]) -> Result<Vec<String>, String> {
    if list.is_empty() {
        return Err("indica al menos un permiso con --permission".into());
    }
    for (i, p) in list.iter().enumerate() {
        if p == "write:grants" {
            return Err(
                "write:grants solo lo concede un administrador de la red desde el panel".into(),
            );
        }
        if !GRANTABLE.contains(&p.as_str()) {
            return Err(format!(
                "permiso desconocido: {p} (válidos: {})",
                GRANTABLE.join(", ")
            ));
        }
        if list[..i].contains(p) {
            return Err(format!("permiso repetido: {p}"));
        }
    }
    Ok(list.to_vec())
}

/// Argumentos de una escritura delegada; cada operación usa solo los suyos.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Params {
    ttl: u64,
    fingerprint: String,
    device: String,
    policy: String,
    from: String,
    to: String,
    proto: String,
    ports: String,
    permissions: Vec<String>,
    scope: String,
    devices: Vec<String>,
}

/// Un identificador de la interfaz: siempre un UUID (la interfaz nunca envía nombres), nunca texto libre.
fn id(v: &str, what: &str) -> Result<String, String> {
    if looks_like_uuid(v) {
        Ok(v.to_lowercase())
    } else {
        Err(format!("{what} no válido"))
    }
}

/// Las siete escrituras delegadas (lista cerrada). Devuelve lo que muestra la interfaz: para `join-code`, el JSON
/// `{code, expires_at}`; para las demás, una línea de resultado.
pub fn apply(op: &str, t: &Target, p: &Params) -> Result<String, String> {
    match op {
        "join-code" => {
            if !(60..=3600).contains(&p.ttl) {
                return Err("la caducidad debe estar entre 60 y 3600 segundos".into());
            }
            let r = call(t, "POST", "/join-codes", Some(&json!({"ttl_secs": p.ttl})))?;
            let code = r["code"]
                .as_str()
                .filter(|c| !c.is_empty())
                .ok_or("el servidor no devolvió un código de unión")?;
            Ok(
                json!({"code": code, "expires_at": r["expires_at"].as_str().unwrap_or("")})
                    .to_string(),
            )
        }
        "approve" => {
            if !valid_fingerprint(&p.fingerprint) {
                return Err("se exige la huella completa".into());
            }
            let list = devices(t)?;
            let d = list
                .iter()
                .find(|d| text(d, "fingerprint") == p.fingerprint)
                .ok_or("ningún dispositivo de la red tiene esa huella")?;
            if text(d, "status") != "pending" {
                return Err(format!(
                    "el dispositivo está {}, no pendiente",
                    text(d, "status")
                ));
            }
            let did = text(d, "id");
            call(
                t,
                "POST",
                &format!("/devices/{did}/approve"),
                Some(&json!({"fingerprint": p.fingerprint})),
            )?;
            Ok(format!("Aprobado «{}» ({did}).", text(d, "name")))
        }
        "revoke" => {
            let did = id(&p.device, "dispositivo")?;
            call(t, "POST", &format!("/devices/{did}/revoke"), None)?;
            Ok(format!("Revocado {did}."))
        }
        "policy-add" => {
            let (src, dst) = (id(&p.from, "origen")?, id(&p.to, "destino")?);
            let proto = proto_number(&p.proto).ok_or("protocolo no válido")?;
            let range = (!p.ports.is_empty()).then_some(p.ports.as_str());
            let (min, max) = ports(matches!(proto, 6 | 17), range)?;
            let r = call(
                t,
                "POST",
                "/policies",
                Some(&json!({
                    "src": {"kind": "device", "device_id": src},
                    "dst": {"kind": "device", "device_id": dst},
                    "proto": proto,
                    "port_min": min,
                    "port_max": max,
                })),
            )?;
            Ok(format!("Política creada: {}.", text(&r, "id")))
        }
        "policy-remove" => {
            let pid = id(&p.policy, "identificador de política")?;
            call(t, "DELETE", &format!("/policies/{pid}"), None)?;
            Ok(format!("Política {pid} borrada."))
        }
        "grant" => {
            let did = id(&p.device, "dispositivo")?;
            let scopes = permissions(&p.permissions)?;
            let mut scope = json!({"kind": p.scope});
            match p.scope.as_str() {
                "enrolled" | "network" if p.devices.is_empty() => {}
                "enrolled" | "network" => {
                    return Err("solo el alcance de una lista admite dispositivos".into());
                }
                "devices" => {
                    if p.devices.is_empty() || p.devices.len() > 64 {
                        return Err("el alcance de una lista pide de 1 a 64 dispositivos".into());
                    }
                    let ids = p
                        .devices
                        .iter()
                        .map(|d| id(d, "dispositivo del alcance"))
                        .collect::<Result<Vec<_>, _>>()?;
                    if (1..ids.len()).any(|i| ids[..i].contains(&ids[i])) {
                        return Err("dispositivo del alcance no válido".into());
                    }
                    scope["devices"] = json!(ids);
                }
                _ => return Err("alcance no válido".into()),
            }
            let r = call(
                t,
                "PUT",
                &format!("/devices/{did}/grant"),
                Some(&json!({"scopes": scopes, "scope": scope})),
            )?;
            // El nombre no llega aquí (`Params` solo lleva el id y la respuesta del servidor no lo trae): el id, una vez.
            Ok(format!(
                "Permisos de {did}: {} | {}",
                scopes.join(", "),
                scope_text(&r["scope"])
            ))
        }
        "ungrant" => {
            let did = id(&p.device, "dispositivo")?;
            call(t, "DELETE", &format!("/devices/{did}/grant"), None)?;
            Ok(format!("Permisos de {did} retirados."))
        }
        _ => Err("operación no permitida".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    const A: &str = "11111111-2222-3333-4444-555555555555";
    const B: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";

    fn params(v: Value) -> Params {
        serde_json::from_value(v).unwrap()
    }

    /// Un destino que no existe: las validaciones deben fallar antes de cualquier petición.
    fn offline() -> Target {
        Target {
            url: "http://127.0.0.1:9".into(),
            device_id: A.into(),
            dir: std::env::temp_dir().join("atenea-one-admin-sin-claves"),
        }
    }

    #[test]
    fn invalid_arguments_fail_before_any_request() {
        let t = offline();
        let bad = |op: &str, v: Value| apply(op, &t, &params(v)).unwrap_err();
        assert!(bad("join-code", json!({"ttl": 59})).contains("60 y 3600"));
        assert!(bad("join-code", json!({"ttl": 3601})).contains("60 y 3600"));
        assert!(bad("approve", json!({"fingerprint": "1234"})).contains("huella completa"));
        assert!(bad("revoke", json!({"device": "casa"})).contains("no válido"));
        assert!(
            bad(
                "policy-add",
                json!({"from": A, "to": B, "proto": "icmp", "ports": "22"})
            )
            .contains("tcp o udp")
        );
        assert!(
            bad("policy-add", json!({"from": A, "to": B, "proto": "gre"})).contains("protocolo")
        );
        assert!(
            bad(
                "policy-add",
                json!({"from": A, "to": B, "proto": "tcp", "ports": "9-1"})
            )
            .contains("menor a mayor")
        );
        assert!(bad("policy-remove", json!({"policy": "x"})).contains("política"));
        let grant = |extra: Value| {
            let mut v = json!({"device": A, "permissions": ["read:devices"]});
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            bad("grant", v)
        };
        assert!(grant(json!({"scope": "network", "devices": [B]})).contains("lista admite"));
        assert!(grant(json!({"scope": "devices", "devices": []})).contains("1 a 64"));
        assert!(
            grant(json!({"scope": "devices", "devices": [B, B]})).contains("alcance no válido")
        );
        assert!(grant(json!({"scope": "todo"})).contains("alcance no válido"));
        assert!(
            bad(
                "grant",
                json!({"device": A, "permissions": ["write:grants"], "scope": "network"})
            )
            .contains("administrador")
        );
        assert!(bad("borrar-todo", json!({})).contains("no permitida"));
    }

    /// Servidor de mentira que anota `método ruta cuerpo` y responde `body` con 200.
    fn server(body: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { return };
                // Lee la petición entera (cabeceras y cuerpo): responder y cerrar con bytes sin leer provoca un
                // `Connection reset by peer` en el cliente cuando la petición llega en varios segmentos.
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = s.read(&mut chunk).unwrap_or(0);
                    buf.extend_from_slice(&chunk[..n]);
                    let head = String::from_utf8_lossy(&buf).into_owned();
                    let Some(end) = head.find("\r\n\r\n") else {
                        if n == 0 {
                            break;
                        }
                        continue;
                    };
                    let length = head[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap_or(0))
                        })
                        .unwrap_or(0usize);
                    if buf.len() >= end + 4 + length || n == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                log.lock()
                    .unwrap()
                    .push(text.lines().next().unwrap_or("").to_owned());
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, seen)
    }

    #[test]
    fn join_code_and_ungrant_send_the_signed_request_and_shape_the_reply() {
        let dir = std::env::temp_dir().join(format!("atenea-one-admin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::device_create(&dir).unwrap();
        let (url, seen) = server(r#"{"code":"ABC","expires_at":"2026-12-03T10:00:00Z"}"#);
        let t = Target {
            url,
            device_id: A.into(),
            dir,
        };
        let out = apply("join-code", &t, &params(json!({"ttl": 600}))).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap(),
            json!({"code": "ABC", "expires_at": "2026-12-03T10:00:00Z"})
        );
        assert_eq!(
            apply("ungrant", &t, &params(json!({"device": B}))).unwrap(),
            format!("Permisos de {B} retirados.")
        );
        let lines = seen.lock().unwrap().clone();
        assert!(
            lines[0].starts_with("POST /api/v1/device/admin/join-codes "),
            "{lines:?}"
        );
        assert!(
            lines[1].starts_with(&format!("DELETE /api/v1/device/admin/devices/{B}/grant ")),
            "{lines:?}"
        );
    }

    #[test]
    fn grant_reply_names_the_device_id_once() {
        let dir =
            std::env::temp_dir().join(format!("atenea-one-admin-grant-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::device_create(&dir).unwrap();
        let (url, _seen) = server(r#"{"scope":{"kind":"network"}}"#);
        let t = Target {
            url,
            device_id: A.into(),
            dir,
        };
        let message = apply(
            "grant",
            &t,
            &params(json!({"device": B, "permissions": ["read:devices"], "scope": "network"})),
        )
        .unwrap();
        assert_eq!(
            message,
            format!("Permisos de {B}: read:devices | toda la red")
        );
    }
}
