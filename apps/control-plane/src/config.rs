// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
use figment::{
    Figment,
    providers::{Env, Format, Serialized, Toml},
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Config {
    pub database_url: String,
    pub listen: String,
    pub metrics_listen: String,
    pub public_url: String,
    pub oidc_issuer: String,
    pub oidc_client_id: String,
    pub oidc_client_secret: String,
    pub oidc_redirect_url: String,
    pub issuer_key_file: String,
    pub config_validity_secs: u64,
    pub dev_insecure_cookies: bool,
    pub enroll_per_minute: u32,
    /// Solicitudes de unión (`pending` de origen `request`) admitidas a la vez por red.
    pub max_pending_join_requests: u32,
    /// Segundos tras los que una solicitud de unión pendiente se elimina de forma perezosa.
    pub join_request_ttl_secs: u64,
    /// Intentos de `GET /auth/login` por minuto y IP cliente.
    pub login_per_minute: u32,
    /// Registro de cuentas con correo y contraseña (ADR-028 D4). Cerrado por defecto: actualizar no lo abre.
    pub registration_open: bool,
    /// Registros por minuto y IP cliente (IPv6 agrupada por /64).
    pub register_per_minute: u32,
    /// Registros por minuto en todo el servidor.
    pub register_global_per_minute: u32,
    /// Mínimo de caracteres de una contraseña local; 12 por defecto y nunca menos de 8, aunque se configure menos.
    pub password_min_chars: usize,
    /// Fichero (0400/0600, 64 hex) con la clave que cifra las raíces de las redes gestionadas (ADR-029). Sin él no se
    /// crean redes gestionadas; las de raíz propia siguen funcionando.
    pub root_wrap_key_file: Option<std::path::PathBuf>,
    /// Redes que puede poseer una cuenta (ADR-028 D4), sumadas entre todas las organizaciones de las que es `owner`.
    /// El nombre conserva el prefijo `personal_` por compatibilidad con `ATENEA_CP_PERSONAL_MAX_NETWORKS`.
    pub personal_max_networks: u32,
    /// Dispositivos vivos (no revocados) por red, en cualquier organización. Mismo prefijo por compatibilidad.
    pub personal_max_devices: u32,
    /// Invitaciones vigentes (sin usar, sin anular y sin caducar) por red.
    pub max_open_invitations: u32,
    /// Peticiones firmadas por minuto y dispositivo (config, estado, rutas).
    pub device_per_minute: u32,
    /// Peticiones por minuto y token de servicio de solo lectura (ADR-020).
    pub service_per_minute: u32,
    /// Redes de los proxies inversos cuyo `X-Real-IP` se acepta; vacío = no se confía en cabeceras.
    pub trusted_proxies: Vec<ipnet::IpNet>,
    pub application_role: Option<String>,
    pub web_dir: Option<std::path::PathBuf>,
    /// Host STUN (nombre o IPv4, **sin puerto**) que anuncia el código de unión (ADR-018); sin él, el código no
    /// lleva conectividad y el servidor se comporta como la v0.1.8.
    pub stun_host: Option<String>,
    /// PEM con la CA del relay (un único certificado): su SHA-256 viaja en el código y se sirve en
    /// `GET /api/v1/relay-ca`. Exige `stun_host`; sin ella el relay se considera de CA pública.
    pub relay_ca_file: Option<std::path::PathBuf>,
    /// Listener interno (no publicado) con la lectura de raíces para el coordinator (ADR-018 § 3.4). Va junto a
    /// `internal_secret_file`; sin ambos no existe.
    pub internal_listen: Option<String>,
    /// Secreto Bearer (fichero 0400/0600) compartido solo con el coordinator.
    pub internal_secret_file: Option<std::path::PathBuf>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            database_url: String::new(),
            listen: "127.0.0.1:8080".into(),
            metrics_listen: "127.0.0.1:9101".into(),
            public_url: "http://127.0.0.1:8080".into(),
            oidc_issuer: String::new(),
            oidc_client_id: String::new(),
            oidc_client_secret: String::new(),
            oidc_redirect_url: String::new(),
            issuer_key_file: String::new(),
            config_validity_secs: 300,
            dev_insecure_cookies: false,
            enroll_per_minute: 10,
            service_per_minute: 120,
            max_pending_join_requests: 20,
            join_request_ttl_secs: 7 * 86400,
            login_per_minute: 20,
            registration_open: false,
            register_per_minute: 5,
            register_global_per_minute: 30,
            personal_max_networks: 3,
            password_min_chars: 12,
            personal_max_devices: 64,
            max_open_invitations: 10,
            root_wrap_key_file: None,
            device_per_minute: 30,
            trusted_proxies: Vec::new(),
            application_role: None,
            web_dir: None,
            stun_host: None,
            relay_ca_file: None,
            internal_listen: None,
            internal_secret_file: None,
        }
    }
}
impl Config {
    pub fn load() -> Result<Self, Box<figment::Error>> {
        use atenea_one_observability::env;
        env::warn_legacy("CP_");
        let mut f = Figment::from(Serialized::defaults(Self::default()));
        if let Some(path) = env::var("CP_CONFIG") {
            f = f.merge(Toml::file(path));
        }
        for field in ["DATABASE_URL", "OIDC_CLIENT_SECRET"] {
            if let Some(path) = env::var(&format!("CP_{field}_FILE")) {
                let value = read_secret(std::path::Path::new(&path)).map_err(|_| {
                    Box::new(figment::Error::from("no se pudo leer secreto por fichero"))
                })?;
                f = f.merge(Serialized::default(&field.to_lowercase(), value));
            }
        }
        // El prefijo nuevo va encima: con las dos definidas gana ATENEA_ONE_CP_* (ADR-042).
        let secrets = ["DATABASE_URL_FILE", "OIDC_CLIENT_SECRET_FILE"];
        f.merge(Env::prefixed("ATENEA_CP_").ignore(&secrets))
            .merge(Env::prefixed("ATENEA_ONE_CP_").ignore(&secrets))
            .extract()
            .map_err(Box::new)
    }
}

fn read_secret(path: &std::path::Path) -> std::io::Result<String> {
    let value = std::fs::read_to_string(path)?;
    let value = value.trim_end_matches(['\r', '\n']);
    if value.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "secreto vacío",
        ));
    }
    Ok(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::read_secret;

    #[test]
    fn secreto_por_fichero_conserva_espacios_y_rechaza_vacio() {
        let path = std::env::temp_dir().join(format!("atenea-secret-{}", std::process::id()));
        std::fs::write(&path, " valor \r\n").unwrap();
        assert_eq!(read_secret(&path).unwrap(), " valor ");
        std::fs::write(&path, "\n").unwrap();
        assert!(read_secret(&path).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(read_secret(&path).is_err());
    }
}

#[cfg(test)]
mod nombres {
    use super::Config;

    // ADR-042: la versión de transición lee ATENEA_ONE_CP_* y, si falta, ATENEA_CP_*.
    #[test]
    #[allow(clippy::result_large_err)] // el tipo de error del cierre lo fija figment::Jail
    fn variables_nuevas_y_antiguas() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("ATENEA_CP_PUBLIC_URL", "https://antigua.example.test");
            assert_eq!(
                Config::load().map_err(|e| e.to_string())?.public_url,
                "https://antigua.example.test"
            );
            jail.set_env("ATENEA_ONE_CP_PUBLIC_URL", "https://nueva.example.test");
            assert_eq!(
                Config::load().map_err(|e| e.to_string())?.public_url,
                "https://nueva.example.test"
            );
            jail.create_file("antiguo", "antigua")?;
            jail.create_file("nuevo", "nueva")?;
            jail.set_env("ATENEA_CP_DATABASE_URL_FILE", "antiguo");
            assert_eq!(
                Config::load().map_err(|e| e.to_string())?.database_url,
                "antigua"
            );
            jail.set_env("ATENEA_ONE_CP_DATABASE_URL_FILE", "nuevo");
            assert_eq!(
                Config::load().map_err(|e| e.to_string())?.database_url,
                "nueva"
            );
            Ok(())
        });
    }
}

#[cfg(test)]
mod proxies {
    use super::Config;
    use figment::{
        Figment,
        providers::{Format, Serialized, Toml},
    };
    #[test]
    fn trusted_proxies_se_leen_como_cidr_y_por_defecto_vacios() {
        let base = || Figment::from(Serialized::defaults(Config::default()));
        assert!(
            base()
                .extract::<Config>()
                .unwrap()
                .trusted_proxies
                .is_empty()
        );
        let c: Config = base()
            .merge(Toml::string("trusted_proxies=['172.18.0.0/16','fd00::/8']"))
            .extract()
            .unwrap();
        assert_eq!(c.trusted_proxies.len(), 2);
        assert!(
            base()
                .merge(Toml::string("trusted_proxies=['no-cidr']"))
                .extract::<Config>()
                .is_err()
        );
    }
}
