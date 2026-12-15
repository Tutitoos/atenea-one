// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::print_stdout, clippy::print_stderr)] // salida de CLI/arranque intencionada
#[path = "../../../crates/core/src/build_info.rs"]
mod build_info;
use atenea_one_control_plane::{AppState, config::Config};
#[tokio::main]
async fn main() {
    if build_info::print_version("atenea-one-control-plane") {
        return;
    }
    if run().await.is_err() {
        eprintln!("Fallo del control plane; compruebe configuración, base de datos y listeners");
        std::process::exit(1);
    }
}
async fn run() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    if std::env::args().any(|a| a == "--openapi") {
        println!(
            "{}",
            serde_json::to_string_pretty(&atenea_one_control_plane::openapi())?
        );
        return Ok(());
    }
    let config = Config::load()?;
    if let Some(position) = std::env::args().position(|a| a == "rotate-wrap-key") {
        let args: Vec<String> = std::env::args().skip(position + 1).collect();
        if let Err(error) = rotate_wrap_key(&config, &args).await {
            eprintln!("rotate-wrap-key: {error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if config.config_validity_secs == 0
        || config.config_validity_secs > 3600
        || config.enroll_per_minute == 0
        || config.login_per_minute == 0
        || config.device_per_minute == 0
        || config.join_request_ttl_secs == 0
        || config.join_request_ttl_secs > 31_536_000
    {
        return Err("Validez o límite de tasa inválidos".into());
    }
    // Una configuración de conectividad a medias o ilegible impide arrancar (ADR-018): nunca se anuncia algo que
    // no se puede cumplir.
    let connectivity = atenea_one_control_plane::connectivity::Connectivity::load(&config)?;
    // Igual: o el listener interno y su secreto están completos, o no arranca.
    let internal = atenea_one_control_plane::internal::Access::load(&config)?;
    if connectivity.is_some() {
        tracing::info!(
            "Conectividad del código de unión activada (STUN y, si se configuró, hash de la CA)"
        );
    }
    if config.dev_insecure_cookies {
        tracing::warn!("Cookies sin Secure: modo de desarrollo explícito");
    }
    let metadata = std::fs::symlink_metadata(&config.issuer_key_file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !issuer_key_mode(metadata.permissions().mode()) || !metadata.is_file() {
            return Err("El fichero de emisor debe ser regular y 0400 o 0600".into());
        }
    }
    let mut seed = std::fs::read_to_string(&config.issuer_key_file)?;
    let bytes: [u8; 32] = hex::decode(seed.trim())?
        .try_into()
        .map_err(|_| "Semilla de emisor inválida")?;
    use zeroize::Zeroize;
    seed.zeroize();
    let migrate = std::env::args().any(|a| a == "--migrate");
    let options: sqlx::postgres::PgConnectOptions = config.database_url.parse()?;
    let pool = atenea_one_control_plane::db::pool(options, !migrate).await?;
    if migrate {
        atenea_one_control_plane::db::migrate(&pool, config.application_role.as_deref()).await?;
        return Ok(());
    }
    let writable:bool=sqlx::query_scalar("SELECT has_table_privilege(current_user,'audit_events','UPDATE') OR has_table_privilege(current_user,'audit_events','DELETE') OR has_table_privilege(current_user,'audit_events','TRUNCATE')").fetch_one(&pool).await?;
    if writable {
        return Err(
            "El rol de aplicación no puede modificar auditoría; use un rol restringido".into(),
        );
    }
    let listener = tokio::net::TcpListener::bind(&config.listen).await?;
    let internal_listener = match &internal {
        Some(a) => Some(tokio::net::TcpListener::bind(&a.listen).await?),
        None => None,
    };
    // Con la clave de envoltura (ADR-029) el servidor crea redes gestionadas y renueva sus certificados; si el fichero
    // se configura pero no se puede leer, no arranca: nunca se queda a medias.
    let wrap = config
        .root_wrap_key_file
        .as_deref()
        .map(atenea_one_control_plane::managed::Wrap::load)
        .transpose()?;
    let state = AppState::new(pool, config, atenea_one_identity::signing_key(bytes))
        .with_connectivity(connectivity)
        .with_wrap(wrap);
    let internal_task = internal_listener.zip(internal).map(|(listener, access)| {
        tracing::info!("listener interno de raíces activado");
        use std::future::IntoFuture;
        tokio::spawn(
            axum::serve(
                listener,
                atenea_one_control_plane::internal::router(state.clone(), &access.secret),
            )
            .into_future(),
        )
    });
    let metrics_state = state.clone();
    let metrics_task = atenea_one_observability::serve(
        &state.config.metrics_listen,
        std::sync::Arc::new(move || {
            format!(
                "{}# TYPE atenea_one_websocket_connections gauge\natenea_one_websocket_connections {}\n",
                metrics_state.metrics.encode(),
                metrics_state.panel.connection_count()
            )
        }),
    )
    .await?;
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let sampler = tokio::spawn(atenea_one_control_plane::panel::sampler(
        state.clone(),
        stop_rx.clone(),
    ));
    let renewer = tokio::spawn(atenea_one_control_plane::managed::renewer(
        state.clone(),
        stop_rx,
    ));
    axum::serve(
        listener,
        atenea_one_control_plane::router(state)
            .into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    let _ = stop_tx.send(true);
    sampler.await?;
    renewer.await?;
    metrics_task.abort();
    if let Some(task) = internal_task {
        task.abort();
    }
    Ok(())
}

const ROTATE_USAGE: &str =
    "uso: atenea-one-control-plane rotate-wrap-key --old FICHERO --new FICHERO [--dry-run]";

/// Rotación de la clave de envoltura de las raíces gestionadas (ADR-040). Con el control plane parado.
async fn rotate_wrap_key(
    config: &Config,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use atenea_one_control_plane::managed::{Wrap, rewrap_all};
    let (mut old, mut new, mut dry_run) = (None, None, false);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--old" => old = it.next().map(std::path::PathBuf::from),
            "--new" => new = it.next().map(std::path::PathBuf::from),
            "--dry-run" => dry_run = true,
            _ => return Err(ROTATE_USAGE.into()),
        }
    }
    let (Some(old), Some(new)) = (old, new) else {
        return Err(ROTATE_USAGE.into());
    };
    let read = |path: &std::path::Path| std::fs::read_to_string(path).map(zeroize::Zeroizing::new);
    if read(&old)?.trim() == read(&new)?.trim() {
        return Err("--old y --new son la misma clave".into());
    }
    let (old, new) = (Wrap::load(&old)?, Wrap::load(&new)?);
    let options: sqlx::postgres::PgConnectOptions = config.database_url.parse()?;
    let pool = atenea_one_control_plane::db::pool(options, false).await?;
    let count = rewrap_all(&pool, &old, &new, dry_run).await?;
    if dry_run {
        println!(
            "comprobación correcta: {count} raíz(ces) gestionada(s) se pueden resellar; no se ha cambiado nada"
        );
    } else {
        println!(
            "{count} raíz(ces) gestionada(s) selladas con la clave nueva; sustituye wrap.key y reinicia el control plane"
        );
    }
    Ok(())
}

#[cfg(unix)]
fn issuer_key_mode(mode: u32) -> bool {
    matches!(mode & 0o777, 0o400 | 0o600)
}

#[cfg(all(test, unix))]
#[test]
fn permisos_clave_emisor() {
    for mode in [0o400, 0o600] {
        assert!(issuer_key_mode(mode));
    }
    for mode in [0o440, 0o640, 0o644, 0o604, 0o700] {
        assert!(!issuer_key_mode(mode));
    }
}
