// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Órdenes de alta de la CLI. La lógica está en `atenea-one-enroll`.
use atenea_one_crypto::hex;
use atenea_one_enroll::{
    ConfigParams, Coordinator, bundle, fetch_relay_ca, insert_coordinator, parse_join, register,
    render,
};
use std::path::PathBuf;

pub fn enroll(
    url: &str,
    token: &str,
    dir: &std::path::Path,
    name: Option<&str>,
    insecure_http: bool,
) -> Result<(), String> {
    let enrolled = register(url, "/api/v1/enroll", Some(token), dir, name, insecure_http)
        .map_err(|e| e.message)?;
    println!(
        "device_id={}\nnetwork_id={}\nstatus={}",
        enrolled.device_id, enrolled.network_id, enrolled.status
    );
    Ok(())
}

#[derive(clap::Args)]
pub struct AgentConfigArgs {
    #[arg(long)]
    join: String,
    #[arg(long)]
    dir: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value = "atenea-one0")]
    interface: String,
    #[arg(long, default_value = "0.0.0.0:51820")]
    listen: std::net::SocketAddr,
    /// INIT con MAC1 válido por segundo antes de exigir cookie; siempre positivo.
    #[arg(long, default_value = "100")]
    handshake_cookie_threshold_per_second: std::num::NonZeroU32,
    #[arg(long)]
    state_dir: Option<PathBuf>,
    #[arg(long)]
    config_file: Option<PathBuf>,
    #[arg(long)]
    ipc_socket: Option<PathBuf>,
    /// Solicita una subred privada (repetible, máximo ocho); requiere aprobación administrativa.
    #[arg(long = "advertise-route")]
    advertise_routes: Vec<String>,
    /// Socket opcional de solo lectura, distinto del socket de control.
    #[arg(long)]
    status_socket: Option<PathBuf>,
    /// Grupo numérico autorizado a consultar el socket de estado.
    #[arg(long, requires = "status_socket")]
    status_gid: Option<u32>,
    /// Solo laboratorio: acepta una URL `http://` que no sea loopback y la deja anotada en el TOML.
    #[arg(long)]
    insecure_http: bool,
    /// Servidor STUN/relay (nombre o IPv4 sin puerto): escribe `[coordinator]` con los puertos 3478 y 3479.
    /// Sin él el agente no hace rendezvous, STUN ni relay (es el `stun_host` del código de unión, ADR-018).
    #[arg(long)]
    stun_host: Option<String>,
    /// SHA-256 (hex del DER) de la CA del relay, del código de unión. Descarga `GET /api/v1/relay-ca` y solo la
    /// acepta si el hash coincide; se guarda en `--dir/relay-ca.pem`. Sin él, el relay usa una CA pública.
    #[arg(long, requires = "stun_host")]
    relay_ca_sha256: Option<String>,
}

impl AgentConfigArgs {
    fn params(&self) -> ConfigParams {
        ConfigParams {
            dir: self.dir.clone(),
            interface: self.interface.clone(),
            listen: self.listen,
            handshake_cookie_threshold_per_second: self.handshake_cookie_threshold_per_second,
            state_dir: self.state_dir.clone(),
            config_file: self.config_file.clone(),
            ipc_socket: self.ipc_socket.clone(),
            advertise_routes: self.advertise_routes.clone(),
            status_socket: self.status_socket.clone(),
            status_gid: self.status_gid,
            insecure_http: self.insecure_http,
        }
    }
}

pub fn agent_config(mut args: AgentConfigArgs) -> Result<(), String> {
    let text = if args.join.trim_start().starts_with('{') {
        args.join.clone()
    } else {
        std::fs::read_to_string(&args.join).map_err(|e| format!("join: {e}"))?
    };
    let join = parse_join(&text, args.insecure_http)?;
    args.dir = std::fs::canonicalize(&args.dir).map_err(|e| format!("dir: {e}"))?;
    let bundle = bundle(&args.dir)?;
    let mut table: toml::Table = toml::from_str(&render(&join, &args.params(), &bundle.device_id)?)
        .map_err(|e| e.to_string())?;
    // Todo lo que puede fallar sin tocar el disco va antes de escribir nada.
    let mut coordinator = args
        .stun_host
        .as_deref()
        .map(|host| Coordinator::new(host, None))
        .transpose()?;
    let ca = match args.relay_ca_sha256.as_deref() {
        Some(hash) => {
            let hash = hex::decode::<32>(hash)
                .ok_or("--relay-ca-sha256: se esperan 64 dígitos hex (SHA-256 del DER de la CA)")?;
            Some(fetch_relay_ca(&join.url, &hash, args.insecure_http)?)
        }
        None => None,
    };
    if args.out.exists() {
        return Err(format!("{}: ya existe", args.out.display()));
    }
    if let (Some(c), Some(pem)) = (coordinator.as_mut(), ca) {
        // La CA verificada queda junto a las claves del dispositivo, con permisos privados.
        let path = args.dir.join("relay-ca.pem");
        atenea_one_enroll::write_secret(&path, pem.trim_end())?;
        c.relay_ca = Some(path);
    }
    if let Some(c) = &coordinator {
        insert_coordinator(&mut table, &join.url, c, args.insecure_http)?;
    }
    atenea_one_enroll::write_secret(
        &args.out,
        &toml::to_string(&table).map_err(|e| e.to_string())?,
    )
}

#[cfg(test)]
#[path = "../../../crates/core/src/config.rs"]
#[allow(dead_code)]
pub(crate) mod agent_config_contract;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn join_and_generated_toml_match_agent() {
        let input = format!(
            r#"{{"url":"https://example.test","network_id":"00112233-4455-6677-8899-aabbccddeeff","root_anchor":"{}","token":"NO_GUARDAR"}}"#,
            "01".repeat(32)
        );
        let join = parse_join(&input, false).unwrap();
        let mut args = AgentConfigArgs {
            join: input,
            dir: "/tmp/device".into(),
            out: "unused".into(),
            interface: "atenea-one0".into(),
            listen: "0.0.0.0:51820".parse().unwrap(),
            handshake_cookie_threshold_per_second: std::num::NonZeroU32::new(7).unwrap(),
            state_dir: None,
            config_file: None,
            ipc_socket: None,
            advertise_routes: vec!["192.168.10.0/24".into(), "fd12:3456::/32".into()],
            status_socket: Some(
                if cfg!(windows) {
                    r"\\.\pipe\atenea-one-status"
                } else {
                    "/run/atenea-one/status.sock"
                }
                .into(),
            ),
            status_gid: Some(545),
            insecure_http: false,
            stun_host: None,
            relay_ca_sha256: None,
        };
        let text = render(&join, &args.params(), &[2; 16]).unwrap();
        let cfg = agent_config_contract::Config::parse(&text).unwrap();
        assert_eq!(cfg.trust_anchor, [1; 32]);
        assert_eq!(cfg.device_id, [2; 16]);
        assert_eq!(cfg.advertise_routes, args.advertise_routes);
        assert_eq!(cfg.status_socket, args.status_socket);
        assert_eq!(cfg.status_gid, Some(545));
        assert_eq!(cfg.handshake_cookie_threshold_per_second.get(), 7);
        assert_eq!(cfg.sync.unwrap().interval_secs, 60);
        assert!(!text.contains("NO_GUARDAR"));
        args.advertise_routes.clear();
        args.status_socket = None;
        args.status_gid = None;
        args.handshake_cookie_threshold_per_second = std::num::NonZeroU32::new(100).unwrap();
        let default_text = render(&join, &args.params(), &[2; 16]).unwrap();
        let defaults = agent_config_contract::Config::parse(&default_text).unwrap();
        assert!(defaults.advertise_routes.is_empty());
        assert!(defaults.status_socket.is_none());
        assert!(defaults.status_gid.is_none());
        assert_eq!(defaults.handshake_cookie_threshold_per_second.get(), 100);
        assert!(parse_join("{}", false).is_err());
        assert!(
            parse_join(
                &args
                    .join
                    .replace("https://example.test", "ftp://example.test"),
                false
            )
            .is_err()
        );
        let plain = args
            .join
            .replace("https://example.test", "http://198.51.100.7:8080");
        assert!(parse_join(&plain, false).is_err());
        assert!(parse_join(&plain.replace("198.51.100.7", "127.0.0.1"), false).is_ok());
        let join = parse_join(&plain, true).unwrap();
        args.insecure_http = true;
        let text = render(&join, &args.params(), &[2; 16]).unwrap();
        assert!(
            agent_config_contract::Config::parse(&text)
                .unwrap()
                .sync
                .unwrap()
                .insecure_http
        );
    }
}

#[cfg(test)]
mod agent_config_coordinator_tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use std::path::Path;

    // DER SINTÉTICO (no es X.509): una secuencia íntegra basta para el CLI.
    const DER: [u8; 12] = [0x30, 10, 2, 1, 1, 4, 5, b'c', b'a', b'-', b'o', b'k'];

    fn pem() -> String {
        format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            STANDARD.encode(DER)
        )
    }

    /// Servidor HTTP de un solo uso en loopback que responde 200 con `body`; devuelve la URL.
    fn serve(body: String) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        url
    }

    /// Dispositivo y `join.json` sintéticos en un directorio temporal nuevo.
    fn setup(tag: &str, url: &str) -> (PathBuf, String) {
        let root =
            std::env::temp_dir().join(format!("atenea-one-cfg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        atenea_one_enroll::device_create(&root.join("device")).unwrap();
        let join = format!(
            r#"{{"url":"{url}","network_id":"00112233-4455-6677-8899-aabbccddeeff","root_anchor":"{}"}}"#,
            "01".repeat(32)
        );
        (root, join)
    }

    fn args(root: &Path, join: String, stun: Option<&str>, sha: Option<String>) -> AgentConfigArgs {
        AgentConfigArgs {
            join,
            dir: root.join("device"),
            out: root.join("agent.toml"),
            interface: "atenea-one0".into(),
            listen: "0.0.0.0:51820".parse().unwrap(),
            handshake_cookie_threshold_per_second: std::num::NonZeroU32::new(100).unwrap(),
            state_dir: None,
            config_file: None,
            ipc_socket: None,
            advertise_routes: Vec::new(),
            status_socket: None,
            status_gid: None,
            insecure_http: false,
            stun_host: stun.map(str::to_owned),
            relay_ca_sha256: sha,
        }
    }

    #[test]
    fn sin_stun_host_no_hay_coordinator() {
        let (root, join) = setup("sin", "https://panel.example.org");
        agent_config(args(&root, join, None, None)).unwrap();
        let text = std::fs::read_to_string(root.join("agent.toml")).unwrap();
        assert!(!text.contains("[coordinator]"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stun_host_escribe_coordinator_con_los_dos_puertos() {
        let (root, join) = setup("stun", "https://panel.example.org");
        agent_config(args(&root, join, Some("stun.example.org"), None)).unwrap();
        let text = std::fs::read_to_string(root.join("agent.toml")).unwrap();
        // El contrato del agente valida la sección (dos puertos del mismo servidor, URL permitida).
        agent_config_contract::Config::parse(&text).unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap();
        let c = table["coordinator"].as_table().unwrap();
        assert_eq!(c["url"].as_str(), Some("https://panel.example.org"));
        assert_eq!(
            c["stun"].as_array().unwrap(),
            &["stun.example.org:3478", "stun.example.org:3479"].map(toml::Value::from)
        );
        assert!(!c.contains_key("relay_ca_file"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn la_ca_se_acepta_solo_con_el_hash_del_codigo() {
        let hash = hex::encode(&<[u8; 32]>::from(Sha256::digest(DER)));
        let url = serve(pem());
        let (root, join) = setup("ca", &url);
        agent_config(args(&root, join, Some("198.51.100.7"), Some(hash))).unwrap();
        let ca = root.join("device").join("relay-ca.pem");
        assert_eq!(
            std::fs::read_to_string(&ca).unwrap().trim_end(),
            pem().trim_end()
        );
        let text = std::fs::read_to_string(root.join("agent.toml")).unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap();
        let c = table["coordinator"].as_table().unwrap();
        assert_eq!(
            c["relay_ca_file"].as_str().unwrap(),
            std::fs::canonicalize(&ca).unwrap().to_str().unwrap()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn entradas_invalidas_se_rechazan_sin_tocar_el_disco() {
        // CA con otro hash: el servidor no manda.
        let url = serve(pem());
        let (root, join) = setup("mal", &url);
        let e = agent_config(args(
            &root,
            join.clone(),
            Some("198.51.100.7"),
            Some("ab".repeat(32)),
        ))
        .unwrap_err();
        assert!(e.contains("no coincide"), "{e}");
        // Host STUN con puerto y hash que no es hex.
        for (stun, sha) in [
            ("host:3478", None),
            ("198.51.100.7", Some("xyz".to_owned())),
        ] {
            assert!(agent_config(args(&root, join.clone(), Some(stun), sha)).is_err());
        }
        assert!(!root.join("agent.toml").exists());
        assert!(!root.join("device").join("relay-ca.pem").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
