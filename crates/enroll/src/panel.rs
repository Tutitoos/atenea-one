// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! URLs que la interfaz pide abrir en el navegador del sistema: el panel del servidor y un servicio que un par
//! publica (ADR-024). La interfaz solo aporta identificadores y un puerto, nunca una URL. Es el mismo criterio
//! que el del escritorio (`apps/desktop/internal/panel`).
use serde_json::Value;
use std::net::IpAddr;

/// UUID en minúsculas con la forma canónica 8-4-4-4-12.
pub fn valid_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

/// `https://<host>/?net=<red>&view=Dispositivos`. `device`, si no está vacío, solo se valida.
pub fn panel_url(base: &str, network: &str, device: &str) -> Result<String, String> {
    if !valid_uuid(network) || (!device.is_empty() && !valid_uuid(device)) {
        return Err("identificador no válido".into());
    }
    let uri: ureq::http::Uri = base
        .parse()
        .map_err(|_| "URL del servidor no válida".to_string())?;
    let authority = uri.authority().map(|a| a.as_str()).unwrap_or_default();
    if uri.scheme_str() != Some("https")
        || uri.host().is_none_or(str::is_empty)
        || authority.contains('@')
    {
        return Err("el panel necesita una URL HTTPS sin credenciales".into());
    }
    let host = authority.to_ascii_lowercase();
    let host = host.strip_suffix(":443").unwrap_or(&host);
    Ok(format!("https://{host}/?net={network}&view=Dispositivos"))
}

/// URL de un servicio publicado por un par, a partir del estado de SU red. El par debe estar en el estado,
/// el puerto debe figurar en su lista `services` (TCP) y la dirección sale de las `addrs` de ese par: IPv4 si
/// la tiene y, si no, IPv6 entre corchetes. El esquema es el publicado, solo http o https.
pub fn service_url(status: &Value, device_id: &str, port: u32) -> Result<String, String> {
    if !valid_uuid(device_id) {
        return Err("identificador de dispositivo no válido".into());
    }
    let port = u16::try_from(port)
        .ok()
        .filter(|p| *p >= 1)
        .ok_or("puerto no válido")?;
    let peers = status.get("peers").and_then(Value::as_array);
    let peer = peers
        .into_iter()
        .flatten()
        .find(|p| p.get("device_id").and_then(peer_device_id).as_deref() == Some(device_id))
        .ok_or("el dispositivo no está en esta red")?;
    let scheme = published_scheme(peer.get("services"), port)?;
    let host = match peer_addr(peer.get("addrs"))? {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    };
    Ok(format!("{scheme}://{host}:{port}/"))
}

/// El id como lo emite el agente: lista de 16 bytes, o UUID canónico en minúsculas.
fn peer_device_id(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => valid_uuid(s).then(|| s.clone()),
        Value::Array(items) if items.len() == 16 => {
            let b: Vec<u8> = items
                .iter()
                .map(|x| x.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect::<Option<_>>()?;
            let h = |r: std::ops::Range<usize>| {
                b[r].iter().map(|x| format!("{x:02x}")).collect::<String>()
            };
            Some(format!(
                "{}-{}-{}-{}-{}",
                h(0..4),
                h(4..6),
                h(6..8),
                h(8..10),
                h(10..16)
            ))
        }
        _ => None,
    }
}

fn published_scheme(services: Option<&Value>, port: u16) -> Result<&'static str, String> {
    for s in services.and_then(Value::as_array).into_iter().flatten() {
        if s.get("port").and_then(Value::as_u64) != Some(u64::from(port)) {
            continue;
        }
        if s.get("proto")
            .and_then(Value::as_str)
            .is_some_and(|p| p != "tcp")
        {
            continue;
        }
        // El agente publica siempre el esquema; http es su valor por defecto.
        return match s.get("scheme").and_then(Value::as_str).unwrap_or("http") {
            "http" => Ok("http"),
            "https" => Ok("https"),
            _ => Err("el par publica un esquema no admitido".into()),
        };
    }
    Err("el par no publica ese servicio".into())
}

/// La IPv4 del par o, si no tiene, su IPv6. Descarta lo que no es una dirección de túnel unicast.
fn peer_addr(addrs: Option<&Value>) -> Result<IpAddr, String> {
    let mut v6 = None;
    for a in addrs.and_then(Value::as_array).into_iter().flatten() {
        let Some(ip) = a.as_str().and_then(|s| s.parse::<IpAddr>().ok()) else {
            continue; // también descarta las zonas (`fe80::1%eth0`), que Rust no admite
        };
        let link_local = match ip {
            IpAddr::V4(v) => v.is_link_local(),
            IpAddr::V6(v) => v.segments()[0] & 0xffc0 == 0xfe80,
        };
        let mapped = matches!(ip, IpAddr::V6(v) if v.to_ipv4_mapped().is_some());
        if mapped || ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || link_local {
            continue;
        }
        if ip.is_ipv4() {
            return Ok(ip);
        }
        v6.get_or_insert(ip);
    }
    v6.ok_or_else(|| "el par no tiene una dirección válida en esta red".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "00000000-0000-0000-0000-000000000001";
    const PEER: &str = "0199ab12-3456-7def-8abc-0123456789ab";
    const PEER_BYTES: [u8; 16] = [
        1, 153, 171, 18, 52, 86, 125, 239, 138, 188, 1, 35, 69, 103, 137, 171,
    ];

    #[test]
    fn el_panel_es_https_sin_credenciales_y_solo_con_identificadores_validos() {
        assert_eq!(
            panel_url("https://panel.example.test/api?old=x#old", ID, ID).unwrap(),
            format!("https://panel.example.test/?net={ID}&view=Dispositivos")
        );
        assert_eq!(
            panel_url("https://Panel.Example.test:443", ID, "").unwrap(),
            format!("https://panel.example.test/?net={ID}&view=Dispositivos")
        );
        for base in [
            "http://panel.example.test",
            "javascript:alert(1)",
            "https://user:pass@panel.example.test",
            "https://:x@panel.example.test",
        ] {
            assert!(panel_url(base, ID, "").is_err(), "{base}");
        }
        assert_eq!(
            panel_url("https://panel.example.test", "bad", "").unwrap_err(),
            "identificador no válido"
        );
        assert!(panel_url("https://panel.example.test", ID, "bad").is_err());
        assert_eq!(
            panel_url("https://[::1", ID, "").unwrap_err(),
            "URL del servidor no válida"
        );
        assert!(panel_url("https://panel.example.test", &PEER.to_uppercase(), "").is_err());
    }

    fn status(peer: Value) -> Value {
        json!({"peers": [peer]})
    }

    #[test]
    fn el_servicio_usa_el_esquema_publicado_y_la_familia_de_direcciones() {
        let case = |peer: Value, port: u32| service_url(&status(peer), PEER, port);
        let svc = |port: u32, extra: Value| {
            let mut s = json!({"port": port, "proto": "tcp"});
            s.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            s
        };
        assert_eq!(case(json!({"device_id": PEER, "addrs": ["fd99::2", "10.99.0.2"], "services": [svc(8080, json!({"scheme": "http"}))]}), 8080).unwrap(), "http://10.99.0.2:8080/");
        assert_eq!(case(json!({"device_id": PEER, "addrs": ["10.99.0.2"], "services": [svc(443, json!({"scheme": "https", "label": "Panel"}))]}), 443).unwrap(), "https://10.99.0.2:443/");
        assert_eq!(case(json!({"device_id": PEER, "addrs": ["fd99::2"], "services": [svc(3000, json!({"scheme": "http"}))]}), 3000).unwrap(), "http://[fd99::2]:3000/");
        assert_eq!(case(json!({"device_id": PEER_BYTES, "addrs": ["10.99.0.2"], "services": [{"port": 22, "scheme": "https"}]}), 22).unwrap(), "https://10.99.0.2:22/");
        assert_eq!(case(json!({"device_id": PEER, "addrs": ["10.99.0.2"], "services": [{"port": 80, "proto": "tcp"}]}), 80).unwrap(), "http://10.99.0.2:80/");
    }

    #[test]
    fn el_servicio_rechaza_todo_lo_que_el_par_no_publico() {
        let ok = json!({"device_id": PEER, "addrs": ["10.99.0.2"], "services": [{"port": 8080, "proto": "tcp", "scheme": "http"}]});
        let other = "0199ab12-3456-7def-8abc-0123456789ac";
        let with = |peer: Value, id: &str, port: u32| service_url(&status(peer), id, port);
        assert!(with(ok.clone(), other, 8080).is_err(), "par desconocido");
        assert!(with(ok.clone(), "no-es-uuid", 8080).is_err());
        assert!(
            with(ok.clone(), "0199AB12-3456-7DEF-8ABC-0123456789AB", 8080).is_err(),
            "mayúsculas"
        );
        for port in [22, 0, 65536] {
            assert!(with(ok.clone(), PEER, port).is_err(), "puerto {port}");
        }
        let bad = [
            json!({"device_id": PEER, "addrs": ["10.99.0.2"]}),
            json!({"device_id": PEER, "addrs": ["10.99.0.2"], "services": [{"port": 8080, "proto": "udp"}]}),
            json!({"device_id": PEER, "addrs": ["10.99.0.2"], "services": [{"port": 8080, "scheme": "file"}]}),
            json!({"device_id": PEER, "addrs": [], "services": [{"port": 8080, "scheme": "http"}]}),
            json!({"device_id": PEER, "addrs": ["127.0.0.1", "::1", "0.0.0.0", "224.0.0.1", "fe80::1%eth0", "169.254.1.1", "::ffff:10.0.0.1"], "services": [{"port": 8080, "scheme": "http"}]}),
            json!({"device_id": PEER, "addrs": ["ejemplo.test"], "services": [{"port": 8080, "scheme": "http"}]}),
            json!({"device_id": [1, 2, 3], "addrs": ["10.99.0.2"], "services": [{"port": 8080}]}),
        ];
        for peer in bad {
            assert!(with(peer.clone(), PEER, 8080).is_err(), "{peer}");
        }
        // Con otro par en la lista, los servicios del otro no valen para este.
        let two = json!({"peers": [
            {"device_id": other, "addrs": ["10.99.0.3"], "services": [{"port": 22, "scheme": "http"}]},
            ok,
        ]});
        assert!(service_url(&two, PEER, 22).is_err());
        assert!(service_url(&two, PEER, 8080).is_ok());
    }
}
