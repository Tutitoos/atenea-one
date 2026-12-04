// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::print_stderr)] // soporte de pruebas
mod common;

use common::TestApp;
use serde_json::Value;
use sqlx::{Executor, Row};

fn assert_allocation_index(plan: &Value) -> usize {
    let mut scans = 0;
    if plan["Relation Name"] == "ip_allocations" {
        assert!(
            matches!(
                plan["Node Type"].as_str(),
                Some("Index Only Scan" | "Index Scan")
            ),
            "barrido global de asignaciones: {plan}"
        );
        assert_eq!(plan["Index Name"], "ip_allocations_device_family");
        scans += 1;
    }
    if let Some(children) = plan["Plans"].as_array() {
        for child in children {
            scans += assert_allocation_index(child);
        }
    }
    scans
}

#[tokio::test]
async fn migracion_indice_asignaciones_cubre_emision_y_listado_e_idempotencia() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    // 10k dispositivos repartidos en 79 redes: 128 por red y 20k asignaciones.
    // Los bytes sintéticos satisfacen SQL; no son identidades criptográficas.
    t.pool.execute("INSERT INTO organizations(id,name) VALUES (md5('org')::uuid,'index-test');
        INSERT INTO networks(id,org_id,name,ipv4_cidr,ipv6_cidr,root_anchor)
        SELECT md5('net-' || i)::uuid,md5('org')::uuid,'net-' || i,'10.90.0.0/16','fd90::/64',decode(repeat('00',32),'hex') FROM generate_series(0,78) i;
        INSERT INTO devices(id,network_id,name,status,noise_pubkey,identity_pubkey,bundle)
        SELECT md5(i::text)::uuid,md5('net-' || ((i-1)/128))::uuid,'device-' || i,'approved',decode(md5(i::text) || md5(i::text),'hex'),decode(md5(i::text) || md5(i::text),'hex'),decode(repeat('00',146),'hex') FROM generate_series(1,10000) i;
        INSERT INTO ip_allocations(network_id,device_id,family,addr)
        SELECT md5('net-' || ((i-1)/128))::uuid,md5(i::text)::uuid,4,'10.90.0.0'::inet+i FROM generate_series(1,10000) i;
        INSERT INTO ip_allocations(network_id,device_id,family,addr)
        SELECT md5('net-' || ((i-1)/128))::uuid,md5(i::text)::uuid,6,'fd90::'::inet+i FROM generate_series(1,10000) i;
        ANALYZE ip_allocations; ANALYZE devices; ANALYZE device_reports;")
        .await.unwrap();
    // Como en el A/B del diagnóstico, fijar visibilidad tras cargar la fixture sintética.
    t.pool
        .execute("VACUUM ANALYZE ip_allocations")
        .await
        .unwrap();

    // SQL de issue::load_devices y devices::list, sin forzar enable_seqscan.
    for (query, scans) in [
        (
            "EXPLAIN (FORMAT JSON) SELECT host(addr) FROM ip_allocations WHERE device_id=md5('1')::uuid ORDER BY family",
            1,
        ),
        (
            "EXPLAIN (FORMAT JSON) SELECT d.id,d.name,d.status,d.bundle,d.endpoints,d.enrolled_at,d.approved_at,d.revoked_at,d.last_config_at,(SELECT host(addr) FROM ip_allocations WHERE device_id=d.id AND family=4) ipv4,(SELECT host(addr) FROM ip_allocations WHERE device_id=d.id AND family=6) ipv6,r.reported_at,r.nat_mapping,r.paths,r.forwarding_ok,r.dns,r.routes,GREATEST(0,floor(extract(epoch FROM now()-r.reported_at))::bigint) age_secs FROM devices d LEFT JOIN device_reports r ON r.device_id=d.id WHERE d.network_id=md5('net-0')::uuid ORDER BY d.id",
            2,
        ),
    ] {
        let row = sqlx::query(query).fetch_one(&t.pool).await.unwrap();
        let plan: Value = row.get(0);
        assert_eq!(assert_allocation_index(&plan[0]["Plan"]), scans);
    }

    let definition: String = sqlx::query_scalar("SELECT indexdef FROM pg_indexes WHERE schemaname='public' AND indexname='ip_allocations_device_family'")
        .fetch_one(&t.pool).await.unwrap();
    assert_eq!(
        definition,
        "CREATE INDEX ip_allocations_device_family ON public.ip_allocations USING btree (device_id, family) INCLUDE (addr)"
    );
    let defaults: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM devices WHERE name_source='admin' AND hostname IS NULL",
    )
    .fetch_one(&t.pool)
    .await
    .unwrap();
    assert_eq!(defaults, 10000);
    // Reconstruye el estado 0005 con filas previas para comprobar el backfill de 0006.
    t.pool
        .execute(
            "ALTER TABLE devices DROP COLUMN name_source, DROP COLUMN hostname;
        DELETE FROM _sqlx_migrations WHERE version=6;",
        )
        .await
        .unwrap();
    atenea_control_plane::db::migrate(&t.pool, None)
        .await
        .unwrap();
    let preserved: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM devices WHERE name_source='admin' AND hostname IS NULL AND name LIKE 'device-%'",
    )
    .fetch_one(&t.pool)
    .await
    .unwrap();
    assert_eq!(preserved, 10000);
    // TestApp ya ha migrado: una segunda pasada conserva índice, datos e historial.
    atenea_control_plane::db::migrate(&t.pool, None)
        .await
        .unwrap();
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&t.pool)
            .await
            .unwrap();
    assert_eq!(
        versions,
        vec![
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21
        ]
    );
    // Reconstruye el estado 0006: redes y dispositivos previos quedan `cerrada` y `token`.
    t.pool
        .execute(
            "ALTER TABLE devices DROP COLUMN join_origin; ALTER TABLE networks DROP COLUMN join_policy;
        DELETE FROM _sqlx_migrations WHERE version=7;",
        )
        .await
        .unwrap();
    atenea_control_plane::db::migrate(&t.pool, None)
        .await
        .unwrap();
    let (networks, devices): (i64, i64) = (
        sqlx::query_scalar("SELECT count(*) FROM networks WHERE join_policy='cerrada'")
            .fetch_one(&t.pool)
            .await
            .unwrap(),
        sqlx::query_scalar("SELECT count(*) FROM devices WHERE join_origin='token'")
            .fetch_one(&t.pool)
            .await
            .unwrap(),
    );
    assert_eq!((networks, devices), (79, 10000));
    let allocations: i64 = sqlx::query_scalar("SELECT count(*) FROM ip_allocations")
        .fetch_one(&t.pool)
        .await
        .unwrap();
    assert_eq!(allocations, 20000);
    // Reconstruye el estado 0009: los dispositivos previos quedan sin servicios ni informe.
    t.pool
        .execute(
            "ALTER TABLE devices DROP COLUMN services, DROP COLUMN services_at;
        DELETE FROM _sqlx_migrations WHERE version=10;",
        )
        .await
        .unwrap();
    atenea_control_plane::db::migrate(&t.pool, None)
        .await
        .unwrap();
    let empty: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM devices WHERE services='[]'::jsonb AND services_at IS NULL",
    )
    .fetch_one(&t.pool)
    .await
    .unwrap();
    assert_eq!(empty, 10000);
    t.finish().await;
}

fn assert_versions_without_seq_scan(plan: &Value) -> usize {
    let mut scans = 0;
    if plan["Relation Name"] == "configuration_versions" {
        assert_ne!(
            plan["Node Type"], "Seq Scan",
            "barrido global de versiones: {plan}"
        );
        scans += 1;
    }
    if let Some(children) = plan["Plans"].as_array() {
        for child in children {
            scans += assert_versions_without_seq_scan(child);
        }
    }
    scans
}

#[tokio::test]
async fn migracion_indice_not_after_acota_el_recuento_de_leases_expirados() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    // 50 dispositivos y 200k versiones repartidas en 139 días: solo unas diez siguen vigentes.
    // Los bytes sintéticos satisfacen SQL; no son identidades criptográficas.
    t.pool.execute("INSERT INTO organizations(id,name) VALUES (md5('org')::uuid,'versions-test');
        INSERT INTO networks(id,org_id,name,ipv4_cidr,ipv6_cidr,root_anchor)
        VALUES (md5('net')::uuid,md5('org')::uuid,'net','10.90.0.0/16','fd90::/64',decode(repeat('00',32),'hex'));
        INSERT INTO devices(id,network_id,name,status,noise_pubkey,identity_pubkey,bundle)
        SELECT md5(i::text)::uuid,md5('net')::uuid,'device-' || i,'approved',decode(md5('n' || i) || md5('n' || i),'hex'),decode(md5('i' || i) || md5('i' || i),'hex'),decode(repeat('00',146),'hex') FROM generate_series(1,50) i;
        INSERT INTO configuration_versions(device_id,version,config_hash,not_before,not_after,issuer_serial)
        SELECT md5((i % 50 + 1)::text)::uuid,i,decode(repeat('00',32),'hex'),now()-make_interval(mins=>i),now()-make_interval(mins=>i)+interval '5 minutes',1 FROM generate_series(1,200000) i;
        ANALYZE configuration_versions;")
        .await.unwrap();
    // SQL del muestreador de `panel::sampler`, con `now()` en lugar de los dos parámetros.
    let row = sqlx::query("EXPLAIN (FORMAT JSON) SELECT count(*) FROM (SELECT max(not_after) AS expires FROM configuration_versions WHERE not_after > now()-interval '6 minutes' GROUP BY device_id) leases WHERE expires <= now()")
        .fetch_one(&t.pool)
        .await
        .unwrap();
    let plan: Value = row.get(0);
    assert_eq!(assert_versions_without_seq_scan(&plan[0]["Plan"]), 1);
    let text = plan.to_string();
    assert!(
        text.contains("configuration_versions_not_after"),
        "plan sin el índice: {text}"
    );
    let definition: String = sqlx::query_scalar("SELECT indexdef FROM pg_indexes WHERE schemaname='public' AND indexname='configuration_versions_not_after'")
        .fetch_one(&t.pool).await.unwrap();
    assert_eq!(
        definition,
        "CREATE INDEX configuration_versions_not_after ON public.configuration_versions USING btree (not_after)"
    );
    t.finish().await;
}

#[tokio::test]
async fn migrar_red_existente_no_concede_acceso_automatico() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let mut tx = t.pool.begin().await.unwrap();
    tx.execute("CREATE SCHEMA anterior; SET LOCAL search_path TO anterior")
        .await
        .unwrap();
    let migrations = sqlx::migrate!("./migrations");
    for migration in migrations.iter().take_while(|m| m.version <= 18) {
        tx.execute(migration.sql.as_ref()).await.unwrap();
    }
    tx.execute("INSERT INTO organizations(id,name) VALUES (md5('org')::uuid,'Org');
        INSERT INTO networks(id,org_id,name,ipv4_cidr,root_anchor)
        VALUES (md5('red')::uuid,md5('org')::uuid,'Red','10.93.0.0/24',decode(repeat('11',32),'hex'));
        INSERT INTO devices(id,network_id,name,status,noise_pubkey,identity_pubkey,bundle)
        SELECT md5(i::text)::uuid,md5('red')::uuid,'Equipo','approved',decode(md5('n'||i)||md5('n'||i),'hex'),
          decode(md5('i'||i)||md5('i'||i),'hex'),decode(repeat('11',146),'hex') FROM generate_series(1,2) i;")
        .await.unwrap();
    tx.execute(
        migrations
            .iter()
            .find(|m| m.version == 19)
            .expect("migración de conexiones automáticas")
            .sql
            .as_ref(),
    )
    .await
    .unwrap();
    let active: bool =
        sqlx::query_scalar("SELECT auto_connect FROM networks WHERE id=md5('red')::uuid")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert!(
        !active,
        "actualizar una red manual no debe cambiar la próxima aprobación"
    );
    let inherited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM devices WHERE auto_connect_on_approval OR config_v3",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        inherited, 0,
        "ni acceso retroactivo ni capacidades supuestas"
    );
    tx.rollback().await.unwrap();
    t.finish().await;
}
