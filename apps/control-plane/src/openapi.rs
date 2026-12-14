// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Contrato de las rutas reales del control plane, construido con los tipos de utoipa.
use utoipa::openapi::{
    ComponentsBuilder, Content, Header, Info, OpenApi, OpenApiBuilder, Ref, RefOr, Required,
    Schema,
    path::{HttpMethod, OperationBuilder, ParameterBuilder, ParameterIn, PathItem, PathsBuilder},
    request_body::RequestBodyBuilder,
    response::ResponseBuilder,
    schema::{ArrayBuilder, ObjectBuilder, SchemaFormat, SchemaType, Type},
    security::{ApiKey, ApiKeyValue, Http, HttpAuthScheme, SecurityRequirement, SecurityScheme},
};

fn text() -> RefOr<Schema> {
    ObjectBuilder::new().schema_type(Type::String).into()
}

fn uuid() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .format(Some(SchemaFormat::Custom("uuid".into())))
        .into()
}

fn timestamp() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .format(Some(SchemaFormat::Custom("date-time".into())))
        .into()
}

fn nullable_timestamp() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::String, Type::Null]))
        .format(Some(SchemaFormat::Custom("date-time".into())))
        .into()
}

fn integer() -> RefOr<Schema> {
    ObjectBuilder::new().schema_type(Type::Integer).into()
}

fn boolean() -> RefOr<Schema> {
    ObjectBuilder::new().schema_type(Type::Boolean).into()
}

fn config_v3_flag() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Boolean)
        .default(Some(serde_json::json!(false)))
        .description(Some("true: el agente sabe leer la configuración firmada v3 (ADR-031). Ausente o false: solo v1/v2."))
        .into()
}

fn nullable_text() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::String, Type::Null]))
        .into()
}

fn nullable_uuid(description: &str) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::String, Type::Null]))
        .format(Some(SchemaFormat::Custom("uuid".into())))
        .description(Some(description))
        .into()
}

fn named(name: &str) -> RefOr<Schema> {
    if let Some(item) = name.strip_prefix("[]") {
        ArrayBuilder::new()
            .items(Ref::from_schema_name(item))
            .into()
    } else {
        Ref::from_schema_name(name).into()
    }
}

fn object(fields: &[(&str, RefOr<Schema>)], required: &[&str]) -> RefOr<Schema> {
    let mut schema = ObjectBuilder::new().schema_type(Type::Object);
    for (name, field) in fields {
        schema = schema.property(*name, field.clone());
    }
    for name in required {
        schema = schema.required(*name);
    }
    schema.into()
}

fn complete(fields: &[(&str, RefOr<Schema>)]) -> RefOr<Schema> {
    object(
        fields,
        &fields.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
    )
}

fn choices(values: &[&str]) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(values.iter().copied()))
        .into()
}

fn hex(bytes: usize) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length(Some(bytes * 2))
        .max_length(Some(bytes * 2))
        .pattern(Some("^[0-9a-fA-F]+$"))
        .into()
}

fn schemas() -> ComponentsBuilder {
    let name: RefOr<Schema> = ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length(Some(1))
        .max_length(Some(255))
        .description(Some(
            "Nombre no vacío ni compuesto solo por espacios; máximo 255 bytes UTF-8.",
        ))
        .into();
    let device_name: RefOr<Schema> = ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length(Some(1))
        .max_length(Some(64))
        .description(Some("Nombre recortado de 1 a 64 caracteres Unicode; sin controles C0/C1 (U+0000–U+001F, U+007F–U+009F) ni U+202A–U+202E o U+2066–U+2069. Solo visualización; no es identidad, DNS ni autorización."))
        .into();
    let endpoints: RefOr<Schema> = ArrayBuilder::new()
        .items(text())
        .max_items(Some(4))
        .description(Some(
            "Direcciones IP:puerto; IPv6 entre corchetes. Puerto distinto de cero.",
        ))
        .into();
    let mut c = ComponentsBuilder::new();
    let definitions = [
        ("Error", complete(&[("error", complete(&[("code", text()), ("message", text())]))])),
        ("Role", choices(&["owner", "admin", "member"])),
        ("DeviceStatus", choices(&["pending", "approved", "revoked"])),
        ("DeviceRole", choices(&["device", "server"])),
        ("ServiceVersion", complete(&[("version", text()), ("commit", text())])),
        ("ServerInfo", complete(&[("control_plane", named("ServiceVersion")), ("server_time_unix", integer()), ("issuer_cert_not_after_unix", ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::Integer, Type::Null])).into())])),
        ("Server", complete(&[("control_plane", named("ServiceVersion")), ("server_time", timestamp())])),
        ("DeviceName", device_name),
        ("DeviceNameSource", choices(&["admin", "device"])),
        ("DeviceServiceLabel", ObjectBuilder::new().schema_type(Type::String).min_length(Some(1)).max_length(Some(32)).description(Some("Etiqueta de 1 a 32 caracteres Unicode tras recortar espacios; mismas reglas de caracteres que DeviceName (sin controles ni marcas bidireccionales). Solo visualización.")).into()),
        ("DeviceService", object(&[("port", ObjectBuilder::new().schema_type(Type::Integer).minimum(Some(1)).maximum(Some(65535)).into()), ("proto", choices(&["tcp"])), ("scheme", choices(&["http", "https"])), ("label", named("DeviceServiceLabel"))], &["port", "proto", "scheme"])),
        ("DeviceServiceInput", object(&[("port", ObjectBuilder::new().schema_type(Type::Integer).minimum(Some(1)).maximum(Some(65535)).into()), ("proto", choices(&["tcp"])), ("scheme", choices(&["http", "https"])), ("label", named("DeviceServiceLabel"))], &["port", "proto"])),
        ("DeviceVersion", complete(&[("component", choices(&["agent", "cli", "desktop"])), ("version", ObjectBuilder::new().schema_type(Type::String).min_length(Some(1)).max_length(Some(32)).pattern(Some("^[0-9A-Za-z.+-]+$")).description(Some("Versión del componente instalado (de 1 a 32 caracteres de 0-9, A-Z, a-z, punto, más y guion).")).into()), ("commit", ObjectBuilder::new().schema_type(Type::String).pattern(Some("^(unknown|[0-9a-f]{7,40})$")).description(Some("Commit de la compilación: de 7 a 40 hexadecimales en minúsculas, o unknown.")).into())])),
        ("DevicePeer", complete(&[("device_id", uuid()), ("name", named("DeviceName")), ("role", named("DeviceRole")), ("services", ArrayBuilder::new().items(named("DeviceService")).max_items(Some(64)).description(Some("Servicios TCP que el par publica; [] si no publica, si el informe tiene más de 120 s o si nunca informó. Es información de visualización: publicar un servicio no lo hace alcanzable ni crea políticas (el ACL no limita puertos).")).into()), ("versions", ArrayBuilder::new().items(named("DeviceVersion")).max_items(Some(3)).description(Some("Versiones instaladas de los componentes de Atenea del par (ADR-025), una por componente instalado: un componente que no aparece no está instalado, siempre que versions_at no sea null. No caducan como services: es la última lista informada. Dato de visualización sin efecto en autorización ni enrutado.")).into()), ("versions_at", nullable_timestamp())])),
        ("Name", complete(&[("name", name.clone())])),
        ("OrganizationCreated", complete(&[("id", uuid()), ("name", text())])),
        ("Organization", complete(&[("id", uuid()), ("name", text()), ("personal", boolean()), ("role", named("Role"))])),
        ("Member", complete(&[("user_id", uuid()), ("role", named("Role")), ("display_name", nullable_text()), ("email", nullable_text())])),
        ("AddMember", complete(&[("email", text()), ("role", named("Role"))])),
        ("SetMember", complete(&[("role", named("Role"))])),
        ("NewServiceToken", complete(&[("name", name.clone()), ("ttl_secs", ObjectBuilder::new().schema_type(Type::Integer).minimum(Some(3600)).maximum(Some(7_776_000)).into())])),
        ("ServiceTokenCreated", complete(&[("id", uuid()), ("token", text()), ("expires_at", timestamp())])),
        ("ServiceToken", complete(&[("id", uuid()), ("name", text()), ("created_at", timestamp()), ("expires_at", timestamp()), ("last_used_at", nullable_timestamp()), ("revoked_at", nullable_timestamp())])),
        ("Empty", complete(&[])),
        ("User", complete(&[("id", uuid()), ("email", nullable_text()), ("display_name", nullable_text())])),
        ("Membership", complete(&[("org_id", uuid()), ("role", named("Role"))])),
        ("Session", complete(&[("user", named("User")), ("csrf_token", text()), ("memberships", named("[]Membership"))])),
        ("LocalRegister", object(&[("login", text()), ("password", ObjectBuilder::new().schema_type(Type::String).min_length(Some(8)).max_length(Some(128)).description(Some("De 8 a 128 bytes; el mínimo real lo fija el operador (password_min_chars, 12 por defecto y nunca menos de 8): invalid_password si es menor.")).into()), ("display_name", name.clone())], &["login", "password"])),
        ("LocalRegistered", complete(&[("user_id", uuid()), ("recovery_codes", ArrayBuilder::new().items(text()).min_items(Some(10)).max_items(Some(10)).description(Some("Diez códigos de un solo uso; solo se muestran ahora y se guardan como hash.")).into())])),
        ("LocalLogin", complete(&[("login", text()), ("password", text())])),
        ("LocalRecover", complete(&[("login", text()), ("recovery_code", text()), ("new_password", ObjectBuilder::new().schema_type(Type::String).min_length(Some(8)).max_length(Some(128)).description(Some("Mismo mínimo que la contraseña de registro.")).into())])),
        ("Issuer", complete(&[("issuer_pubkey", hex(32))])),
        ("LocalOptions", complete(&[("registration_open", ObjectBuilder::new().schema_type(Type::Boolean).description(Some("false si el operador no ha puesto ATENEA_CP_REGISTRATION_OPEN=true: el registro responde 403 registration_closed.")).into())])),
        ("NewInvitation", complete(&[("role", choices(&["viewer", "enroller"]))])),
        ("InvitationCreated", complete(&[("id", uuid()), ("token", text()), ("role", choices(&["viewer", "enroller"])), ("expires_at", timestamp())])),
        ("Invitation", complete(&[("id", uuid()), ("role", choices(&["viewer", "enroller"])), ("created_at", timestamp()), ("expires_at", timestamp()), ("used_at", nullable_timestamp()), ("revoked_at", nullable_timestamp())])),
        ("AcceptInvitation", complete(&[("token", text())])),
        ("NetworkAccess", complete(&[("network_id", uuid()), ("role", choices(&["viewer", "enroller"]))])),
        ("NetworkMember", complete(&[("user_id", uuid()), ("role", choices(&["viewer", "enroller"])), ("display_name", nullable_text()), ("created_at", timestamp())])),
        ("NetworkMemberRole", complete(&[("user_id", uuid()), ("role", choices(&["viewer", "enroller"]))])),
        ("SharedNetwork", complete(&[("id", uuid()), ("org_id", uuid()), ("name", text()), ("ipv4_cidr", text()), ("ipv6_cidr", nullable_text()), ("ipv4_pool", utoipa::openapi::schema::OneOfBuilder::new().item(named("Ipv4Pool")).item(ObjectBuilder::new().schema_type(Type::Null)).into()), ("root_anchor", hex(32)), ("root_mode", named("RootMode")), ("has_issuer_cert", boolean()), ("issuer_cert_not_after", nullable_timestamp()), ("join_policy", named("JoinPolicy")), ("auto_connect", boolean()), ("role", choices(&["viewer", "enroller"]))])),
        ("RootMode", choices(&["own", "managed"])),
        ("Ipv4Pool", complete(&[("start", text()), ("end", text())])),
        // Sin `default` en el esquema, como `ipv6`: openapi-typescript volvería obligatorio el campo en el cliente.
        ("NewNetwork", object(&[("name", name.clone()), ("ipv4_cidr", text()), ("ipv6_cidr", text()), ("ipv6", ObjectBuilder::new().schema_type(Type::Boolean).description(Some("Por defecto true; false crea una red solo IPv4.")).into()), ("ipv4_pool", named("Ipv4Pool")), ("root_anchor", hex(32)), ("auto_connect", ObjectBuilder::new().schema_type(Type::Boolean).description(Some("Por defecto true: los equipos aprobados con el ajuste activo se conectan con los demás (ADR-031).")).into())], &["name"])),
        ("NetworkUpdate", object(&[("name", name.clone()), ("auto_connect", ObjectBuilder::new().schema_type(Type::Boolean).description(Some("Solo afecta a las aprobaciones futuras; no altera las conexiones existentes (ADR-031).")).into())], &[])),
        ("AutoPeerIds", ArrayBuilder::new().items(uuid()).description(Some("UUID de los dispositivos con conexión automática con este (ADR-031).")).into()),
        ("ConnectApprovedRequest", object(&[("approved", integer())], &["approved"])),
        ("ConnectApproved", complete(&[("approved", integer()), ("pairs_total", integer()), ("pairs_new", integer()), ("exceptions_kept", integer()), ("manual_approved", integer()), ("fits", named("ConnectApprovedFits")), ("applied", boolean())])),
        ("ConnectApprovedFits", object(&[("ok", boolean()), ("code", choices(&["config_v3_required", "policy_overflow"])), ("device_id", uuid())], &["ok"])),
        ("JoinPolicy", choices(&["cerrada", "con_solicitud"])),
        ("JoinPolicyBody", complete(&[("policy", named("JoinPolicy"))])),
        ("JoinConnectivity", complete(&[("stun_host", text()), ("relay_ca_sha256", utoipa::openapi::schema::OneOfBuilder::new().item(hex(32)).item(ObjectBuilder::new().schema_type(Type::Null)).into())])),
        ("JoinCode", complete(&[("code", text()), ("root_anchor_fingerprint", text()), ("join_policy", named("JoinPolicy")), ("name", text()), ("url", text()), ("connectivity", utoipa::openapi::schema::OneOfBuilder::new().item(named("JoinConnectivity")).item(ObjectBuilder::new().schema_type(Type::Null)).into())])),
        ("Network", complete(&[("id", uuid()), ("org_id", uuid()), ("name", text()), ("ipv4_cidr", text()), ("ipv6_cidr", nullable_text()), ("ipv4_pool", utoipa::openapi::schema::OneOfBuilder::new().item(named("Ipv4Pool")).item(ObjectBuilder::new().schema_type(Type::Null)).into()), ("root_anchor", hex(32)), ("root_mode", named("RootMode")), ("has_issuer_cert", boolean()), ("issuer_cert_not_after", nullable_timestamp()), ("join_policy", named("JoinPolicy")), ("auto_connect", boolean())])),
        ("NewEnrollmentToken", object(&[
            ("ttl_secs", ObjectBuilder::new().schema_type(Type::Integer).minimum(Some(60)).maximum(Some(86400)).into()),
            ("auto_approve", ObjectBuilder::new().schema_type(Type::Boolean).default(Some(serde_json::json!(false))).into()),
            ("role", named("DeviceRole")),
        ], &["ttl_secs"])),
        ("Join", complete(&[("url", text()), ("token", text()), ("network_id", uuid()), ("root_anchor", hex(32))])),
        ("EnrollmentToken", complete(&[("token", text()), ("expires_at", timestamp()), ("join", named("Join")), ("code", nullable_text()), ("root_anchor_fingerprint", text()), ("connectivity", utoipa::openapi::schema::OneOfBuilder::new().item(named("JoinConnectivity")).item(ObjectBuilder::new().schema_type(Type::Null)).into())])),
        ("Enrollment", object(&[("token", text()), ("bundle", hex(146)), ("name", named("DeviceName")), ("name_auto", ObjectBuilder::new().schema_type(Type::Boolean).default(Some(serde_json::json!(false))).description(Some("true: name es el nombre del sistema; inicializa name_source=device y hostname=name. false u omitido: nombre administrativo.")).into()), ("config_v3", config_v3_flag())], &["token", "bundle", "name"])),
        ("EnrolledDevice", complete(&[("device_id", uuid()), ("network_id", uuid()), ("status", choices(&["pending", "approved"]))])),
        ("JoinRequest", object(&[("bundle", hex(146)), ("name", named("DeviceName")), ("name_auto", ObjectBuilder::new().schema_type(Type::Boolean).default(Some(serde_json::json!(false))).description(Some("true: name es el nombre del sistema; inicializa name_source=device y hostname=name. false u omitido: nombre administrativo.")).into()), ("config_v3", config_v3_flag())], &["bundle", "name"])),
        ("Device", complete(&[("id", uuid()), ("device_id", uuid()), ("role", named("DeviceRole")), ("name", text()), ("name_source", named("DeviceNameSource")), ("hostname", nullable_text()), ("services", ArrayBuilder::new().items(named("DeviceService")).max_items(Some(64)).description(Some("Último informe de servicios guardado, sin filtro de antigüedad; [] si nunca se ha publicado. Consulte services_at.")).into()), ("services_at", nullable_timestamp()), ("versions", ArrayBuilder::new().items(named("DeviceVersion")).max_items(Some(3)).description(Some("Última lista de versiones instaladas informada, sin filtro de antigüedad; [] si nunca informó o si no hay componentes que informar. Consulte versions_at para distinguirlo.")).into()), ("versions_at", nullable_timestamp()), ("status", named("DeviceStatus")), ("join_origin", choices(&["token", "request"])), ("enrolled_by_device", nullable_uuid("Delegado cuyo código de unión usó; null si lo dio de alta un administrador o entró por solicitud (ADR-026).")), ("endpoints", endpoints.clone()), ("fingerprint", text()),("ipv4",nullable_text()),("ipv6",nullable_text()),("enrolled_at",timestamp()),("approved_at",nullable_timestamp()),("revoked_at",nullable_timestamp()),("last_config_at",nullable_timestamp()),("connection",named("Connection")),("report",utoipa::openapi::schema::OneOfBuilder::new().item(named("DeviceReport")).item(ObjectBuilder::new().schema_type(Type::Null)).into())])),
        ("DeviceState", complete(&[("device_id", uuid()), ("status", named("DeviceStatus"))])),
        ("DeviceGrantPermission", choices(&crate::grants::SCOPES)),
        ("DeviceGrantScope", complete(&[("kind", choices(&["enrolled", "devices", "network"])), ("devices", ArrayBuilder::new().items(uuid()).max_items(Some(64)).description(Some("Solo con kind=devices (de 1 a 64, sin repetir, de esta red y no revocados); vacía en los demás.")).into())])),
        ("DeviceNoteInput", object(&[("note", ObjectBuilder::new().schema_type(Type::String).min_length(Some(1)).max_length(Some(500)).description(Some("Se recorta; 1 a 500 caracteres, 400 invalid_note si no cumple.")).into())], &["note"])),
        ("DeviceNote", complete(&[("device_id", uuid()), ("note", nullable_text()), ("updated_at", nullable_timestamp())])),
        ("DeviceGrantInput", object(&[("scopes", ArrayBuilder::new().items(named("DeviceGrantPermission")).min_items(Some(1)).max_items(Some(7)).into()), ("scope", object(&[("kind", choices(&["enrolled", "devices", "network"])), ("devices", ArrayBuilder::new().items(uuid()).max_items(Some(64)).into())], &["kind"]))], &["scopes", "scope"])),
        ("DeviceGrant", complete(&[("device_id", uuid()), ("scopes", ArrayBuilder::new().items(named("DeviceGrantPermission")).into()), ("scope", named("DeviceGrantScope")), ("granted_by", uuid()), ("granted_by_device", nullable_uuid("Dispositivo que la concedió (ADR-027); null si fue un administrador.")), ("granted_at", timestamp())])),
        ("DelegatedGrant", complete(&[("device_id", uuid()), ("network_id", uuid()), ("scopes", ArrayBuilder::new().items(named("DeviceGrantPermission")).into()), ("scope", named("DeviceGrantScope")), ("granted_at", timestamp())])),
        ("DelegatedGrantEntry", complete(&[("device_id", uuid()), ("scopes", ArrayBuilder::new().items(named("DeviceGrantPermission")).into()), ("scope", named("DeviceGrantScope")), ("granted_by_device", nullable_uuid("Dispositivo que la concedió; null si fue un administrador.")), ("granted_at", timestamp())])),
        ("DelegatedDevice", complete(&[("id", uuid()), ("name", text()), ("role", named("DeviceRole")), ("status", named("DeviceStatus")), ("fingerprint", text()), ("ipv4", nullable_text()), ("ipv6", nullable_text()), ("enrolled_at", timestamp()), ("enrolled_by_device", ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::String, Type::Null])).format(Some(SchemaFormat::Custom("uuid".into()))).description(Some("Delegado cuyo código lo dio de alta; null si fue un usuario o una solicitud.")).into()), ("in_scope", ObjectBuilder::new().schema_type(Type::Boolean).description(Some("true si el alcance de quien pregunta lo incluye.")).into())])),
        ("DelegatedPolicy", complete(&[("id", uuid()), ("src", named("Selector")), ("dst", named("Selector")), ("proto", integer()), ("port_min", integer()), ("port_max", integer()), ("created_by_device", ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::String, Type::Null])).format(Some(SchemaFormat::Custom("uuid".into()))).description(Some("Delegado que la creó; null si fue un administrador.")).into())])),
        ("NewDelegatedJoinCode", object(&[("ttl_secs", ObjectBuilder::new().schema_type(Type::Integer).minimum(Some(60)).maximum(Some(3600)).into())], &["ttl_secs"])),
        ("DelegatedApproval", object(&[("fingerprint", ObjectBuilder::new().schema_type(Type::String).description(Some("Huella completa del dispositivo pendiente, tal como la muestra su equipo.")).into())], &["fingerprint"])),
        ("DeviceId", complete(&[("device_id", uuid())])),
        ("DeviceUpdate", object(&[("role", named("DeviceRole")), ("name", named("DeviceName")), ("use_system_name", ObjectBuilder::new().schema_type(Type::Boolean).description(Some("true: vuelve al último hostname y fija name_source=device; 409 no_system_name si no existe. No se combina con name. false no cambia el origen.")).into()), ("endpoints", endpoints)], &[])),
        ("Id", complete(&[("id", uuid())])),
        ("Selector", object(&[("kind", choices(&["any", "device", "prefix"])), ("device_id", ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::String, Type::Null])).format(Some(SchemaFormat::Custom("uuid".into()))).into()), ("prefix", nullable_text())], &["kind"])),
        ("NewPolicy", object(&[
            ("src", named("Selector")), ("dst", named("Selector")),
            ("proto", ObjectBuilder::new().schema_type(Type::Integer).enum_values(Some([0, 1, 6, 17, 58])).into()),
            ("port_min", ObjectBuilder::new().schema_type(Type::Integer).minimum(Some(0)).maximum(Some(65535)).default(Some(serde_json::json!(0))).into()),
            ("port_max", ObjectBuilder::new().schema_type(Type::Integer).minimum(Some(0)).maximum(Some(65535)).default(Some(serde_json::json!(0))).into()),
        ], &["src", "dst", "proto"])),
        ("Policy", complete(&[("id", uuid()), ("src", named("Selector")), ("dst", named("Selector")), ("proto", integer()), ("port_min", integer()), ("port_max", integer()), ("created_by_device", nullable_uuid("Delegado que la creó; null si fue un administrador (ADR-026)."))])),
        ("AuditEvent", complete(&[("id", integer()), ("at", timestamp()), ("actor_kind", choices(&["user","device","system"])), ("actor_id", text()), ("action", text()), ("target", text()), ("detail", ObjectBuilder::new().schema_type(Type::Object).into())])),
        ("SignedConfig", ObjectBuilder::new().schema_type(Type::String).format(Some(SchemaFormat::Custom("binary".into()))).description(Some("SignedConfig binario del contrato signed-config-v1; verificación con atenea-one-identity." )).into()),
        ("IssuerCertificate", ObjectBuilder::new().schema_type(Type::String).format(Some(SchemaFormat::Custom("binary".into()))).description(Some("IssuerCert binario de exactamente 178 bytes; firma raíz, red, emisor y vigencia comprobados." )).into()),
        ("OpenApiDocument", complete(&[("openapi", text()), ("info", ObjectBuilder::new().into()), ("paths", ObjectBuilder::new().into())])),
        ("Connection", choices(&["online","stale","offline","unknown"])),
        ("Path", choices(&["direct","relay-udp","relay-tls","probing","none"])),
        ("DevicePath", object(&[("peer",uuid()),("path",named("Path")),("last_rx_secs",ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::Integer,Type::Null])).minimum(Some(0)).into()),("rtt_ms",ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::Integer,Type::Null])).minimum(Some(0)).into()),("relay",nullable_text())], &["peer","path"])),
        ("NatMapping", ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::String,Type::Null])).enum_values(Some([serde_json::json!("independent"),serde_json::json!("dependent"),serde_json::json!("unknown"),serde_json::Value::Null])).into()),
        ("Route",complete(&[("id",uuid()),("device_id",uuid()),("prefix",text()),("status",choices(&["pending","approved","rejected"])),("snat",ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::Boolean,Type::Null])).into()),("declared_at",timestamp()),("decided_at",nullable_timestamp())])),
        ("RouteDeclaration",complete(&[("routes",ArrayBuilder::new().items(text()).max_items(Some(8)).into())])),
        ("RouteApproval",complete(&[("snat",boolean())])),
        ("Dns",complete(&[("servers",ArrayBuilder::new().items(text()).max_items(Some(3)).into()),("domains",ArrayBuilder::new().items(text()).max_items(Some(8)).into())])),
        ("DnsState",ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::String,Type::Null])).enum_values(Some([serde_json::json!("applied"),serde_json::json!("unsupported"),serde_json::json!("none"),serde_json::Value::Null])).into()),
        ("RouteReport",object(&[("prefix",text()),("state",choices(&["installed","conflict","pending","unsupported"])),("reason",nullable_text())], &["prefix","state"])),
        ("RouteReports",utoipa::openapi::schema::OneOfBuilder::new().item(ArrayBuilder::new().items(named("RouteReport")).max_items(Some(256))).item(ObjectBuilder::new().schema_type(Type::Null)).into()),
        ("DeviceReportInput", object(&[("hostname", ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::String,Type::Null])).min_length(Some(1)).max_length(Some(64)).description(Some("Nombre del sistema opcional; misma normalización que DeviceName. Inválido: 400 invalid_report. Ausente o null conserva el último hostname; solo actualiza name si name_source=device.")).into()),("services",utoipa::openapi::schema::OneOfBuilder::new().item(ArrayBuilder::new().items(named("DeviceServiceInput")).max_items(Some(64))).item(ObjectBuilder::new().schema_type(Type::Null)).description(Some("Servicios TCP publicados (ADR-024). Ausente o null: no toca lo guardado (agente antiguo o publicación apagada). Presente, incluida []: sustituye la lista anterior y fija services_at. Puertos duplicados, puerto 0, más de 64 o etiqueta inválida: 400 invalid_request; proto distinto de tcp, scheme fuera de http|https o campos desconocidos: 400 invalid_report.")).into()),("versions",utoipa::openapi::schema::OneOfBuilder::new().item(ArrayBuilder::new().items(named("DeviceVersion")).max_items(Some(3))).item(ObjectBuilder::new().schema_type(Type::Null)).description(Some("Versiones instaladas de los componentes de Atenea del dispositivo (ADR-025). Ausente o null: no toca lo guardado (agente anterior a este campo). Presente, incluida []: sustituye la lista anterior y fija versions_at. Más de 3 entradas, un componente repetido, una versión o un commit fuera de las reglas de DeviceVersion o campos desconocidos: 400 invalid_report y no se guarda nada del informe. Un control plane anterior a este campo rechaza el informe entero: el servidor se actualiza antes que los agentes.")).into()),("nat_mapping",named("NatMapping")),("paths",ArrayBuilder::new().items(named("DevicePath")).max_items(Some(256)).into()),("forwarding_ok",ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::Boolean,Type::Null])).into()),("dns",named("DnsState")),("routes",named("RouteReports"))], &["paths"])),
        ("DeviceReport", complete(&[("reported_at",timestamp()),("age_secs",integer()),("nat_mapping",named("NatMapping")),("paths",named("[]DevicePath")),("forwarding_ok",ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::Boolean,Type::Null])).into()),("dns",named("DnsState")),("routes",named("RouteReports"))])),
        ("NetworkSample",complete(&[("at",timestamp()),("total",integer()),("direct",integer()),("relay",integer()),("probing",integer()),("unknown",integer()),("offline",integer())])),
        ("NetworkEvent",object(&[("type",choices(&["hello","changed"])),("seq",integer()),("scope",choices(&["devices","policies","audit","network","metrics","routes","dns"]))], &["type","seq"])),
    ];
    for (name, schema) in definitions {
        c = c.schema(name, schema);
    }
    c.security_scheme("session", SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
        "atenea_one_session", "Sesión OIDC (ADR-042: la versión de transición acepta también la cookie anterior `atenea_session`); HttpOnly, SameSite=Lax, Secure salvo desarrollo explícito. 8 h absolutas y 1 h de inactividad.",
    ))))
    .security_scheme("csrf", SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
        "X-CSRF-Token", "Token de GET /api/v1/session; obligatorio junto a la cookie en toda escritura de sesión.",
    ))))
    .security_scheme("device", SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
        "Authorization", "AtDevice v1 device=<hex16>, ts=<unix s>, nonce=<hex16>, sig=<hex64>. Firma Ed25519 sobre método, PATH_Y_QUERY, ts, nonce y BLAKE2s-256 del cuerpo con dominio atenea-one/api-auth/v1\\0. Ventana 60 s; nonce único durante 120 s.",
    ))))
    .security_scheme("serviceToken", SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)))
}

/// Fuente única del contrato servido por HTTP y exportado con `--openapi`.
pub fn document() -> OpenApi {
    use HttpMethod::{Delete, Get, Patch, Post, Put};
    let mut paths = PathsBuilder::new();
    // Acceso: público, lectura/escritura de sesión o firma de dispositivo.
    // La matriz RBAC exige eliminar organizaciones aunque la tabla REST no enumere esa ruta.
    for (method, path, id, summary, access, status, body, result) in [
        (
            Get,
            "/healthz",
            "health",
            "Comprueba PostgreSQL",
            "public",
            "200",
            "",
            "",
        ),
        (
            Get,
            "/auth/login",
            "oidcLogin",
            "Inicia OIDC Authorization Code con PKCE S256",
            "public",
            "303",
            "",
            "",
        ),
        (
            Get,
            "/auth/callback",
            "oidcCallback",
            "Consume el flujo OIDC y crea una sesión",
            "public",
            "303",
            "",
            "",
        ),
        (
            Post,
            "/auth/logout",
            "logout",
            "Borra la sesión y su cookie",
            "write",
            "204",
            "",
            "",
        ),
        (
            Post,
            "/auth/local/register",
            "registerAccount",
            "Crea una cuenta con correo y contraseña y abre sesión (ADR-028)",
            "public",
            "201",
            "LocalRegister",
            "LocalRegistered",
        ),
        (
            Post,
            "/auth/local/login",
            "loginLocal",
            "Inicia sesión con correo y contraseña",
            "public",
            "204",
            "LocalLogin",
            "",
        ),
        (
            Post,
            "/auth/local/recover",
            "recoverAccount",
            "Cambia la contraseña con un código de recuperación",
            "public",
            "204",
            "LocalRecover",
            "",
        ),
        (
            Get,
            "/auth/local/options",
            "getLocalOptions",
            "Indica si el servidor admite crear cuentas con correo y contraseña",
            "public",
            "200",
            "",
            "LocalOptions",
        ),
        (
            Get,
            "/api/v1/issuer",
            "getIssuer",
            "Clave pública del emisor del servidor, para firmar el certificado de emisor de una red",
            "read",
            "200",
            "",
            "Issuer",
        ),
        (
            Post,
            "/api/v1/networks/{net}/invitations",
            "createInvitation",
            "Crea un enlace de invitación de un solo uso; requiere owner",
            "write",
            "201",
            "NewInvitation",
            "InvitationCreated",
        ),
        (
            Get,
            "/api/v1/networks/{net}/invitations",
            "listInvitations",
            "Lista las invitaciones recientes, sin el token; requiere owner",
            "read",
            "200",
            "",
            "[]Invitation",
        ),
        (
            Delete,
            "/api/v1/networks/{net}/invitations/{id}",
            "revokeInvitation",
            "Anula una invitación sin usar; requiere owner",
            "write",
            "204",
            "",
            "",
        ),
        (
            Post,
            "/api/v1/invitations/accept",
            "acceptInvitation",
            "Canjea una invitación con la cuenta de la sesión",
            "write",
            "200",
            "AcceptInvitation",
            "NetworkAccess",
        ),
        (
            Get,
            "/api/v1/networks/{net}/members",
            "listNetworkMembers",
            "Lista los miembros por invitación de la red; requiere owner",
            "read",
            "200",
            "",
            "[]NetworkMember",
        ),
        (
            Put,
            "/api/v1/networks/{net}/members/{user}",
            "setNetworkMember",
            "Cambia el rol de un miembro por invitación; requiere owner",
            "write",
            "200",
            "NewInvitation",
            "NetworkMemberRole",
        ),
        (
            Delete,
            "/api/v1/networks/{net}/members/{user}",
            "removeNetworkMember",
            "Quita a un miembro por invitación; requiere owner",
            "write",
            "204",
            "",
            "",
        ),
        (
            Delete,
            "/api/v1/networks/{net}/membership",
            "leaveNetwork",
            "El miembro por invitación abandona la red",
            "write",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/v1/shared-networks",
            "listSharedNetworks",
            "Redes a las que la cuenta pertenece por invitación, con su rol",
            "read",
            "200",
            "",
            "[]SharedNetwork",
        ),
        (
            Get,
            "/api/v1/session",
            "getSession",
            "Usuario, token CSRF y membresías",
            "read",
            "200",
            "",
            "Session",
        ),
        (
            Get,
            "/api/v1/orgs",
            "listOrganizations",
            "Lista las organizaciones del usuario",
            "read",
            "200",
            "",
            "[]Organization",
        ),
        (
            Post,
            "/api/v1/orgs",
            "createOrganization",
            "Crea una organización; el creador queda como owner",
            "write",
            "201",
            "Name",
            "OrganizationCreated",
        ),
        (
            Patch,
            "/api/v1/orgs/{org}",
            "renameOrganization",
            "Renombra una organización; requiere owner",
            "write",
            "200",
            "Name",
            "OrganizationCreated",
        ),
        (
            Post,
            "/api/v1/orgs/{org}/members",
            "addMemberByEmail",
            "Añade un usuario registrado por correo; requiere owner",
            "write",
            "200",
            "AddMember",
            "Member",
        ),
        (
            Get,
            "/api/v1/server",
            "getServer",
            "Información del control plane; sesión con al menos una membresía",
            "read",
            "200",
            "",
            "Server",
        ),
        (
            Get,
            "/api/v1/relay-ca",
            "getRelayCa",
            "CA pública del relay (PEM) cuyo SHA-256 anuncia el código de unión; sin autenticación",
            "public",
            "200",
            "",
            "",
        ),
        (
            Delete,
            "/api/v1/orgs/{org}",
            "deleteOrganization",
            "Elimina la organización y sus redes en cascada; requiere owner. 409 personal_org en la organización personal de una cuenta, que no se borra",
            "write",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/v1/orgs/{org}/members",
            "listMembers",
            "Lista miembros; requiere pertenencia",
            "read",
            "200",
            "",
            "[]Member",
        ),
        (
            Put,
            "/api/v1/orgs/{org}/members/{user}",
            "setMember",
            "Añade un usuario registrado o cambia su rol; requiere owner",
            "write",
            "200",
            "SetMember",
            "Member",
        ),
        (
            Delete,
            "/api/v1/orgs/{org}/members/{user}",
            "removeMember",
            "Elimina una membresía; requiere owner y conserva el último owner",
            "write",
            "200",
            "",
            "Empty",
        ),
        (
            Get,
            "/api/v1/orgs/{org}/networks",
            "listNetworks",
            "Lista redes; requiere pertenencia",
            "read",
            "200",
            "",
            "[]Network",
        ),
        (
            Post,
            "/api/v1/orgs/{org}/networks",
            "createNetwork",
            "Crea una red sin CIDR solapados; requiere admin u owner",
            "write",
            "201",
            "NewNetwork",
            "Network",
        ),
        (
            Get,
            "/api/v1/networks/{net}",
            "getNetwork",
            "Obtiene una red; requiere pertenencia",
            "read",
            "200",
            "",
            "Network",
        ),
        (
            Patch,
            "/api/v1/networks/{net}",
            "updateNetwork",
            "Actualiza el nombre o el ajuste de conexiones automáticas de una red; requiere admin u owner",
            "write",
            "200",
            "NetworkUpdate",
            "Network",
        ),
        (
            Delete,
            "/api/v1/networks/{net}",
            "deleteNetwork",
            "Elimina red y dispositivos en cascada; requiere admin u owner",
            "write",
            "204",
            "",
            "",
        ),
        (
            Put,
            "/api/v1/networks/{net}/issuer-cert",
            "setIssuerCertificate",
            "Valida y guarda el certificado del emisor; requiere admin u owner",
            "write",
            "204",
            "IssuerCertificate",
            "",
        ),
        (
            Post,
            "/api/v1/networks/{net}/enrollment-tokens",
            "createEnrollmentToken",
            "Crea un token de 256 bits, visible una sola vez; requiere admin u owner",
            "write",
            "201",
            "NewEnrollmentToken",
            "EnrollmentToken",
        ),
        (
            Put,
            "/api/v1/networks/{net}/join-policy",
            "setJoinPolicy",
            "Fija la política de unión de la red; requiere admin u owner",
            "write",
            "200",
            "JoinPolicyBody",
            "JoinPolicyBody",
        ),
        (
            Get,
            "/api/v1/networks/{net}/join-code",
            "getJoinCode",
            "Código de red sin token y huella de la raíz; requiere admin u owner",
            "read",
            "200",
            "",
            "JoinCode",
        ),
        (
            Get,
            "/api/v1/networks/{net}/devices",
            "listDevices",
            "Inventario con huellas para aprobación fuera de banda",
            "read",
            "200",
            "",
            "[]Device",
        ),
        (
            Post,
            "/api/v1/networks/{net}/devices/{dev}/approve",
            "approveDevice",
            "Aprueba y asigna IPv4/IPv6; requiere admin u owner",
            "write",
            "200",
            "",
            "DeviceState",
        ),
        (
            Post,
            "/api/v1/networks/{net}/devices/{dev}/revoke",
            "revokeDevice",
            "Revoca y libera direcciones; requiere admin u owner",
            "write",
            "200",
            "",
            "DeviceState",
        ),
        (
            Patch,
            "/api/v1/networks/{net}/devices/{dev}",
            "updateDevice",
            "Actualiza nombre o endpoints; requiere admin u owner",
            "write",
            "200",
            "DeviceUpdate",
            "DeviceId",
        ),
        (
            Get,
            "/api/v1/networks/{net}/grants",
            "listDeviceGrants",
            "Lista las concesiones de administración delegada; requiere pertenencia",
            "read",
            "200",
            "",
            "[]DeviceGrant",
        ),
        (
            Put,
            "/api/v1/networks/{net}/devices/{dev}/grant",
            "setDeviceGrant",
            "Concede o sustituye los permisos de un dispositivo aprobado; requiere admin u owner",
            "write",
            "200",
            "DeviceGrantInput",
            "DeviceGrant",
        ),
        (
            Delete,
            "/api/v1/networks/{net}/devices/{dev}/grant",
            "removeDeviceGrant",
            "Retira la concesión de un dispositivo; requiere admin u owner",
            "write",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/v1/networks/{net}/device-notes",
            "listDeviceNotes",
            "Notas existentes de la red, por device_id; requiere admin u owner, un token de servicio recibe 403",
            "read",
            "200",
            "",
            "[]DeviceNote",
        ),
        (
            Get,
            "/api/v1/networks/{net}/devices/{dev}/note",
            "getDeviceNote",
            "Nota del dispositivo (note nulo si no tiene); requiere admin u owner, un token de servicio recibe 403",
            "read",
            "200",
            "",
            "DeviceNote",
        ),
        (
            Put,
            "/api/v1/networks/{net}/devices/{dev}/note",
            "setDeviceNote",
            "Guarda o sustituye la nota del dispositivo; requiere admin u owner; auditada sin el texto (device.note)",
            "write",
            "200",
            "DeviceNoteInput",
            "DeviceNote",
        ),
        (
            Delete,
            "/api/v1/networks/{net}/devices/{dev}/note",
            "removeDeviceNote",
            "Borra la nota del dispositivo (404 si no tiene); requiere admin u owner",
            "write",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/v1/networks/{net}/devices/{dev}/auto-peers",
            "listAutoPeers",
            "Lista los dispositivos con conexión automática con este; requiere pertenencia",
            "read",
            "200",
            "",
            "AutoPeerIds",
        ),
        (
            Delete,
            "/api/v1/networks/{net}/devices/{dev}/auto-peers/{peer}",
            "removeAutoPeer",
            "Excluye la conexión automática entre dos dispositivos; requiere admin u owner",
            "write",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/v1/networks/{net}/connect-approved",
            "previewConnectApproved",
            "Vista previa de conectar todos los aprobados actuales; requiere admin u owner; no escribe",
            "read",
            "200",
            "",
            "ConnectApproved",
        ),
        (
            Post,
            "/api/v1/networks/{net}/connect-approved",
            "connectApproved",
            "Conecta todos los dispositivos aprobados actuales (ADR-034); requiere admin u owner",
            "write",
            "200",
            "ConnectApprovedRequest",
            "ConnectApproved",
        ),
        (
            Get,
            "/api/v1/networks/{net}/policies",
            "listPolicies",
            "Lista ACL; requiere pertenencia",
            "read",
            "200",
            "",
            "[]Policy",
        ),
        (
            Post,
            "/api/v1/networks/{net}/policies",
            "createPolicy",
            "Valida y crea ACL; requiere admin u owner",
            "write",
            "201",
            "NewPolicy",
            "Id",
        ),
        (
            Delete,
            "/api/v1/networks/{net}/policies/{id}",
            "deletePolicy",
            "Elimina una ACL; requiere admin u owner",
            "write",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/v1/networks/{net}/audit",
            "listAudit",
            "Auditoría de red ordenada por id descendente",
            "read",
            "200",
            "",
            "[]AuditEvent",
        ),
        (
            Post,
            "/api/v1/enroll",
            "enrollDevice",
            "Consume un token una sola vez y valida DeviceBundle",
            "public",
            "201",
            "Enrollment",
            "EnrolledDevice",
        ),
        (
            Post,
            "/api/v1/networks/{net}/join-requests",
            "requestJoin",
            "Solicitud de unión sin token; crea un dispositivo pendiente si la red es con_solicitud",
            "public",
            "201",
            "JoinRequest",
            "EnrolledDevice",
        ),
        (
            Get,
            "/api/v1/device/config",
            "getDeviceConfiguration",
            "Emite SignedConfig solo para un dispositivo aprobado",
            "device",
            "200",
            "",
            "SignedConfig",
        ),
        (
            Get,
            "/api/v1/device/peers",
            "getDevicePeers",
            "Nombres y roles de los pares autorizados para un dispositivo aprobado",
            "device",
            "200",
            "",
            "[]DevicePeer",
        ),
        (
            Get,
            "/api/v1/server/info",
            "getServerInfo",
            "Versión del control plane, hora y caducidad del emisor de la propia red",
            "device",
            "200",
            "",
            "ServerInfo",
        ),
        (
            Post,
            "/api/v1/device/leave",
            "leaveDeviceNetwork",
            "Revoca el propio dispositivo (también pendiente); cuerpo vacío, firma y nonce nuevos en cada intento",
            "device",
            "200",
            "",
            "DeviceState",
        ),
        (
            Post,
            "/api/v1/device/routes",
            "declareRoutes",
            "Reemplaza las rutas declaradas; máximo una petición cada 5 s",
            "device",
            "204",
            "RouteDeclaration",
            "",
        ),
        (
            Get,
            "/api/v1/device/admin/grant",
            "getDelegatedGrant",
            "Concesión del propio dispositivo",
            "device",
            "200",
            "",
            "DelegatedGrant",
        ),
        (
            Get,
            "/api/v1/device/admin/devices",
            "listDelegatedDevices",
            "Inventario de la red para un delegado; requiere read:devices",
            "device",
            "200",
            "",
            "[]DelegatedDevice",
        ),
        (
            Get,
            "/api/v1/device/admin/policies",
            "listDelegatedPolicies",
            "Políticas de la red para un delegado; requiere read:policies",
            "device",
            "200",
            "",
            "[]DelegatedPolicy",
        ),
        (
            Post,
            "/api/v1/device/admin/policies",
            "createDelegatedPolicy",
            "Crea una política entre dos dispositivos del alcance; requiere write:policies",
            "device",
            "201",
            "NewPolicy",
            "Id",
        ),
        (
            Delete,
            "/api/v1/device/admin/policies/{id}",
            "deleteDelegatedPolicy",
            "Borra una política delegada con ambos extremos en el alcance; requiere write:policies",
            "device",
            "204",
            "",
            "",
        ),
        (
            Post,
            "/api/v1/device/admin/join-codes",
            "createDelegatedJoinCode",
            "Crea un código de unión de un solo uso, sin aprobación automática; requiere write:join-codes",
            "device",
            "201",
            "NewDelegatedJoinCode",
            "EnrollmentToken",
        ),
        (
            Post,
            "/api/v1/device/admin/devices/{dev}/approve",
            "approveDelegatedDevice",
            "Aprueba por su huella un pendiente del alcance; requiere write:approve-devices",
            "device",
            "200",
            "DelegatedApproval",
            "DeviceState",
        ),
        (
            Post,
            "/api/v1/device/admin/devices/{dev}/revoke",
            "revokeDelegatedDevice",
            "Revoca un dispositivo del alcance; cuerpo vacío; requiere write:revoke-devices",
            "device",
            "200",
            "",
            "DeviceState",
        ),
        (
            Get,
            "/api/v1/device/admin/grants",
            "listDelegatedGrants",
            "Concesiones de los dispositivos del alcance; requiere write:grants",
            "device",
            "200",
            "",
            "[]DelegatedGrantEntry",
        ),
        (
            Put,
            "/api/v1/device/admin/devices/{dev}/grant",
            "setDelegatedGrant",
            "Concede o sustituye permisos de un dispositivo del alcance; requiere write:grants",
            "device",
            "200",
            "DeviceGrantInput",
            "DelegatedGrantEntry",
        ),
        (
            Delete,
            "/api/v1/device/admin/devices/{dev}/grant",
            "removeDelegatedGrant",
            "Retira una concesión que dio este dispositivo; cuerpo vacío; requiere write:grants",
            "device",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/v1/networks/{net}/routes",
            "listRoutes",
            "Lista las declaraciones y sus decisiones",
            "read",
            "200",
            "",
            "[]Route",
        ),
        (
            Post,
            "/api/v1/networks/{net}/routes/{id}/approve",
            "approveRoute",
            "Aprueba una ruta sin solapes; SNAT obligatorio",
            "write",
            "204",
            "RouteApproval",
            "",
        ),
        (
            Post,
            "/api/v1/networks/{net}/routes/{id}/reject",
            "rejectRoute",
            "Rechaza o revoca una ruta",
            "write",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/v1/networks/{net}/dns",
            "getDns",
            "Obtiene DNS dividido de la red",
            "read",
            "200",
            "",
            "Dns",
        ),
        (
            Put,
            "/api/v1/networks/{net}/dns",
            "setDns",
            "Reemplaza servidores y dominios DNS",
            "write",
            "204",
            "Dns",
            "",
        ),
        (
            Post,
            "/api/v1/device/status",
            "reportDeviceStatus",
            "Reemplaza el informe declarado del dispositivo",
            "device",
            "204",
            "DeviceReportInput",
            "",
        ),
        (
            Get,
            "/api/v1/networks/{net}/events",
            "networkEvents",
            "Eventos WebSocket; Origin obligatorio, 8 conexiones por usuario y 64 por proceso",
            "read",
            "101",
            "",
            "NetworkEvent",
        ),
        (
            Get,
            "/api/v1/networks/{net}/metrics",
            "networkMetrics",
            "Muestras reales de los últimos siete días",
            "read",
            "200",
            "",
            "[]NetworkSample",
        ),
        (
            Get,
            "/api/v1/orgs/{org}/service-tokens",
            "listServiceTokens",
            "Lista los tokens de servicio de la organización, sin secretos; solo owner",
            "read",
            "200",
            "",
            "[]ServiceToken",
        ),
        (
            Post,
            "/api/v1/orgs/{org}/service-tokens",
            "createServiceToken",
            "Crea un token de servicio de solo lectura; requiere owner",
            "write",
            "201",
            "NewServiceToken",
            "ServiceTokenCreated",
        ),
        (
            Delete,
            "/api/v1/orgs/{org}/service-tokens/{id}",
            "revokeServiceToken",
            "Revoca un token de servicio; requiere owner",
            "write",
            "204",
            "",
            "",
        ),
        (
            Get,
            "/api/openapi.json",
            "getOpenApi",
            "Obtiene este contrato OpenAPI",
            "public",
            "200",
            "",
            "OpenApiDocument",
        ),
    ] {
        let mut operation = OperationBuilder::new()
            .operation_id(Some(id))
            .summary(Some(summary))
            .tag(if path.starts_with("/auth") || id == "getSession" {
                "auth"
            } else if path.contains("policies") {
                "policies"
            } else if path.contains("devices")
                || path.starts_with("/api/v1/device/admin")
                || id == "enrollDevice"
                || id == "requestJoin"
                || id == "createEnrollmentToken"
            {
                "devices"
            } else if path.contains("networks") || path.contains("invitations") {
                "networks"
            } else if path.contains("orgs") {
                "orgs"
            } else {
                "system"
            });
        if access == "read" || access == "write" {
            let security = if access == "write" {
                SecurityRequirement::new("session", Vec::<String>::new())
                    .add("csrf", Vec::<String>::new())
            } else {
                SecurityRequirement::new("session", Vec::<String>::new())
            };
            operation = operation.security(security);
            if access == "read"
                && !matches!(
                    id,
                    "getSession"
                        | "networkEvents"
                        | "listServiceTokens"
                        | "getJoinCode"
                        | "getIssuer"
                        | "listInvitations"
                        | "listNetworkMembers"
                        | "listSharedNetworks"
                        | "previewConnectApproved"
                )
            {
                operation = operation.security(SecurityRequirement::new(
                    "serviceToken",
                    Vec::<String>::new(),
                ));
            }
        } else if access == "device" {
            operation =
                operation.security(SecurityRequirement::new("device", Vec::<String>::new()));
        }
        for part in path.split('/') {
            if let Some(name) = part
                .strip_prefix('{')
                .and_then(|part| part.strip_suffix('}'))
            {
                operation = operation.parameter(
                    ParameterBuilder::new()
                        .name(name)
                        .parameter_in(ParameterIn::Path)
                        .required(Required::True)
                        .schema(Some(uuid())),
                );
            }
        }
        if matches!(id, "getJoinCode" | "createEnrollmentToken") {
            operation = operation.parameter(
                ParameterBuilder::new()
                    .name("conectividad")
                    .parameter_in(ParameterIn::Query)
                    .required(Required::False)
                    .schema(Some(choices(&["0", "1"])))
                    .description(Some("0: código sin bloque de conectividad (clientes anteriores a la v0.1.9); 1 u omitido: con el bloque si el servidor lo tiene configurado. Cualquier otro valor: 400 invalid_request.")),
            );
        }
        if id == "listDevices" {
            operation = operation.parameter(
                ParameterBuilder::new()
                    .name("revocados")
                    .parameter_in(ParameterIn::Query)
                    .required(Required::False)
                    .schema(Some(choices(&["0", "1"])))
                    .description(Some("0: omite los dispositivos revocados (nunca se borran y crecen sin límite en redes con rotación); 1 u omitido: inventario completo. Cualquier otro valor: 400 invalid_request.")),
            );
        }
        if id == "oidcCallback" {
            for (name, required) in [("state", true), ("code", false), ("error", false)] {
                operation = operation.parameter(
                    ParameterBuilder::new()
                        .name(name)
                        .parameter_in(ParameterIn::Query)
                        .required(if required {
                            Required::True
                        } else {
                            Required::False
                        })
                        .schema(Some(text())),
                );
            }
            operation = operation.parameter(ParameterBuilder::new().name("atenea_oidc").parameter_in(ParameterIn::Cookie)
                .required(Required::True).schema(Some(text())).description(Some("State al azar fijado por login; debe coincidir con state en la query. Caduca a los 10 minutos y se consume una sola vez.")));
        }
        if id == "networkMetrics" {
            operation = operation
                .parameter(
                    ParameterBuilder::new()
                        .name("since")
                        .parameter_in(ParameterIn::Query)
                        .schema(Some(timestamp())),
                )
                .parameter(
                    ParameterBuilder::new()
                        .name("limit")
                        .parameter_in(ParameterIn::Query)
                        .schema(Some(
                            ObjectBuilder::new()
                                .schema_type(Type::Integer)
                                .minimum(Some(1))
                                .maximum(Some(1000))
                                .default(Some(serde_json::json!(360))),
                        )),
                );
        }
        if id == "listAudit" {
            operation = operation
                .parameter(
                    ParameterBuilder::new()
                        .name("limit")
                        .parameter_in(ParameterIn::Query)
                        .schema(Some(
                            ObjectBuilder::new()
                                .schema_type(Type::Integer)
                                .default(Some(serde_json::json!(100)))
                                .description(Some("Se acota al intervalo 1..500.")),
                        )),
                )
                .parameter(
                    ParameterBuilder::new()
                        .name("before")
                        .parameter_in(ParameterIn::Query)
                        .schema(Some(integer()))
                        .description(Some("Cursor exclusivo: devuelve eventos con id menor.")),
                );
        }
        if !body.is_empty() {
            let media = if body == "IssuerCertificate" {
                "application/octet-stream"
            } else {
                "application/json"
            };
            operation = operation.request_body(Some(
                RequestBodyBuilder::new()
                    .required(Some(Required::True))
                    .content(media, Content::new(Some(named(body))))
                    .build(),
            ));
        }
        if id == "approveDevice" {
            operation = operation.request_body(Some(
                RequestBodyBuilder::new()
                    .required(Some(Required::False))
                    .content(
                        "application/json",
                        Content::new(Some(named("DelegatedApproval"))),
                    )
                    .build(),
            ));
        }
        let mut response = ResponseBuilder::new().description("Operación completada");
        if !result.is_empty() {
            response = response.content(
                if result == "SignedConfig" {
                    "application/octet-stream"
                } else {
                    "application/json"
                },
                Content::new(Some(named(result))),
            );
        }
        if id == "getRelayCa" {
            response = response
                .content("application/x-pem-file", Content::new(Some(text())))
                .header("Cache-Control", Header::new(text()));
        }
        if id == "oidcLogin" || id == "oidcCallback" {
            response = response
                .header("Location", Header::new(text()))
                .header("Set-Cookie", Header::new(text()));
        }
        if matches!(id, "logout" | "registerAccount" | "loginLocal") {
            response = response.header("Set-Cookie", Header::new(text()));
        }
        if id == "getDeviceConfiguration" {
            response = response.header("X-Config-Version", Header::new(integer()));
        }
        if matches!(
            id,
            "oidcLogin"
                | "oidcCallback"
                | "logout"
                | "getSession"
                | "getDeviceConfiguration"
                | "getDevicePeers"
                | "getJoinCode"
                | "getServer"
        ) {
            response = response.header(
                "Cache-Control",
                Header::new(
                    ObjectBuilder::new()
                        .schema_type(Type::String)
                        .enum_values(Some(["no-store"])),
                ),
            );
        }
        operation = operation.response(status, response);
        for (code, description) in [
            ("400", "Petición inválida"),
            (
                "401",
                "Sesión, flujo OIDC, token de enrolamiento o firma inválidos/caducados",
            ),
            (
                "403",
                "Permisos insuficientes, CSRF inválido o dispositivo no aprobado",
            ),
            (
                "404",
                "Recurso inexistente o ajeno a la organización del usuario",
            ),
            (
                "409",
                "Conflicto: último owner, duplicado, solapamiento, red llena o exceso de políticas/reglas",
            ),
            ("500", "Error interno sin detalles sensibles"),
        ] {
            if code == "500"
                || code == "400"
                || access != "public"
                || matches!(
                    id,
                    "oidcCallback"
                        | "enrollDevice"
                        | "requestJoin"
                        | "registerAccount"
                        | "loginLocal"
                        | "recoverAccount"
                )
            {
                operation = operation.response(
                    code,
                    ResponseBuilder::new()
                        .description(description)
                        .content("application/json", Content::new(Some(named("Error")))),
                );
            }
        }
        if id == "getRelayCa" {
            operation = operation.response(
                "404",
                ResponseBuilder::new()
                    .description("not_found: el servidor no tiene configurada la CA del relay")
                    .content("application/json", Content::new(Some(named("Error")))),
            );
        }
        if id.contains("Delegated") {
            operation = operation.description(Some("ADR-026. Firma AtDevice de un dispositivo aprobado con concesión en su red. 403 grant_missing sin concesión o sin el permiso; 403 out_of_scope si el destino, un extremo de la política o su autor quedan fuera del alcance (un delegado no crea políticas any ni por prefijo ni borra las de un administrador); 404 not_found si el destino no es de la red. Las lecturas cubren toda la red. Aprobar: 409 fingerprint_mismatch si la huella no coincide, 409 device_not_pending. Códigos: ttl_secs 60..3600 (400 invalid_ttl), como mucho 8 vivos por delegado (409 join_code_limit). Políticas: como mucho 256 creadas por delegado (409 policy_overflow) y las mismas validaciones que createPolicy. 60 peticiones por minuto y dispositivo (429 rate_limited), aparte de la cuota general. Queda auditado con actor_kind=device."));
        }
        if matches!(
            id,
            "enrollDevice"
                | "requestJoin"
                | "reportDeviceStatus"
                | "networkEvents"
                | "declareRoutes"
                | "getDevicePeers"
                | "leaveDeviceNetwork"
                | "addMemberByEmail"
                | "createServiceToken"
                | "getServer"
                | "registerAccount"
                | "loginLocal"
                | "recoverAccount"
                | "getIssuer"
                | "createInvitation"
                | "acceptInvitation"
        ) || id.contains("Delegated")
        {
            operation = operation.response(
                "429",
                ResponseBuilder::new()
                    .description("Límite de peticiones o conexiones excedido")
                    .content("application/json", Content::new(Some(named("Error")))),
            );
        }
        if id == "getDeviceConfiguration" {
            operation = operation.response("503", ResponseBuilder::new().description("issuer_unavailable: certificado ausente, caducado o insuficiente para el lease").content("application/json", Content::new(Some(named("Error")))));
        }
        if id == "oidcLogin" || id == "oidcCallback" {
            operation = operation.response(
                "502",
                ResponseBuilder::new()
                    .description("Proveedor OIDC no disponible")
                    .content("application/json", Content::new(Some(named("Error")))),
            );
        }
        if id == "createPolicy" {
            operation = operation.description(Some("Selectores: any no admite campos extra; device exige device_id de esta red; prefix exige un CIDR canónico contenido en la red o en una ruta aprobada. Una ruta retirada deja su política huérfana sin seleccionar pares. Solo TCP/UDP admite puertos; port_min ≤ port_max. Máximo 256 políticas y 256 reglas efectivas contando inversas sin puertos y eliminando duplicados."));
        }
        if id == "getDeviceConfiguration" {
            operation = operation.description(Some("Respuesta firmada con versión estrictamente creciente. Sin políticas no hay pares. Excluye dispositivos pendientes/revocados. Incluye reglas inversas sin puertos. not_after no supera el certificado del emisor; duración por defecto 300 s."));
        }
        if id == "getDevicePeers" {
            operation = operation.description(Some("Petición AtDevice firmada, solo dispositivos aprobados; mismo límite device_per_minute que config (429 rate_limited). Devuelve exclusivamente los pares de la configuración según las mismas políticas, sin incluir al solicitante ni pendientes/revocados; sin políticas devuelve []. Los nombres son metadatos de visualización no firmados y nunca identifican, autorizan, resuelven DNS ni enrutan. services es siempre un array: solo trae servicios de pares ya visibles por política y con un informe de 120 s o menos; en otro caso []. Publicar un servicio no lo hace alcanzable ni crea políticas. versions (ADR-025) es siempre un array y versions_at una fecha o null (nunca informó): se devuelve la última lista informada por cada par visible por política, sin caducar a los 120 s. Respuesta Cache-Control: no-store; 401 firma inválida, 403 device_not_approved, 409 políticas o prefijos de red inválidos."));
        }
        if id == "updateDevice" {
            operation = operation.description(Some("name fija name_source=admin y conserva hostname. use_system_name=true restaura el último hostname y fija name_source=device; sin hostname: 409 no_system_name. name junto con use_system_name=true: 400 invalid_request. Nombre inválido: 400 invalid_name."));
            operation = operation.response("409", ResponseBuilder::new().description("no_system_name: el dispositivo todavía no ha informado un nombre del sistema").content("application/json", Content::new(Some(named("Error")))));
        }
        if id == "enrollDevice" {
            operation = operation.description(Some("name obligatorio; name_auto opcional y false por defecto. true inicializa name_source=device y hostname con name; false conserva el comportamiento administrativo y hostname=null. Nombre inválido: 400 invalid_name."));
        }
        if id == "requestJoin" {
            operation = operation.description(Some("Sin autenticación. Red inexistente y red con política cerrada responden igual (404 not_found). Mismas validaciones de name y bundle que enrollDevice y mismo límite por IP (enroll_per_minute, 429 rate_limited). Al superar max_pending_join_requests pendientes de esa red: 429 too_many_pending. Las solicitudes pendientes más antiguas que join_request_ttl_secs se eliminan de forma perezosa. El dispositivo queda pending con join_origin=request y requiere aprobación de un administrador comparando huellas."));
        }
        if id == "setJoinPolicy" {
            operation = operation.description(Some("policy: cerrada | con_solicitud; cualquier otro valor: 400 invalid_request. Queda auditado (network.join_policy)."));
        }
        if matches!(
            id,
            "setDeviceGrant" | "removeDeviceGrant" | "listDeviceGrants"
        ) {
            operation = operation.description(Some("ADR-026. Una concesión por dispositivo; PUT la sustituye. scopes: lista cerrada, sin repetir y no vacía (400 invalid_grant). scope.kind: enrolled (los que él dio de alta y él mismo), devices (lista explícita) o network. 404 not_found si el dispositivo no es de la red o no tiene concesión (DELETE); 409 device_not_approved si no está aprobado. Revocar el dispositivo borra su concesión. Queda auditado (device.grant, device.grant_revoke). Un token de servicio solo puede listar."));
        }
        if matches!(
            id,
            "listDelegatedGrants" | "setDelegatedGrant" | "removeDelegatedGrant"
        ) {
            operation = operation.description(Some("ADR-027. Requiere write:grants (403 grant_missing). Un dispositivo concede, sustituye o retira permisos de otro dispositivo de su alcance: nunca los propios (403 grant_self), nunca más permisos de los que tiene ni write:grants (403 grant_exceeds_own), con un alcance contenido en el suyo (devices con una lista dentro del propio; enrolled y network solo con alcance network; 403 grant_exceeds_own), y solo sustituye o retira lo que él dio (403 grant_not_yours). Fuera de su alcance: 403 out_of_scope; destino inexistente o de otra red, o sin concesión al retirar: 404; no aprobado: 409 device_not_approved; más de 64 concesiones dadas: 409 grant_limit. Cambiar o retirar la concesión de quien concede, o revocarlo, retira lo que él dio. Queda auditado (device.grant, device.grant_revoke con actor device). La lista solo incluye dispositivos del alcance y no lleva granted_by."));
        }
        if id == "setDeviceGrant" {
            operation = operation.response(
                "409",
                ResponseBuilder::new()
                    .description("device_not_approved: solo se concede a un dispositivo aprobado")
                    .content("application/json", Content::new(Some(named("Error")))),
            );
        }
        if id == "getJoinCode" {
            operation = operation.description(Some("code no lleva token. Si el servidor tiene configurado el host STUN (ADR-018), lleva además el bloque de conectividad (STUN y, si se configuró, el SHA-256 de la CA del relay) y connectivity lo resume; connectivity es null si el código no lo lleva. ?conectividad=0 devuelve el código sin bloque. 409 invalid_network_name_for_code si el nombre de la red no cumple el formato del código (1..48 bytes, sin recortes ni controles), 409 invalid_public_url_for_code si public_url no cumple (https, ≤ 100 bytes, sin barra final) o 409 code_too_long si con el bloque el texto supera 512 caracteres. Cache-Control: no-store."));
        }
        if id == "createEnrollmentToken" {
            operation = operation.description(Some("code incluye el token (visible una sola vez) y root_anchor_fingerprint la huella de la raíz; code es null si el nombre de la red o public_url no caben en el formato del código, o si con el bloque de conectividad el texto supera 512 caracteres (?conectividad=0 lo emite sin bloque). connectivity resume el bloque que lleva el código y es null si no lo lleva."));
        }
        if id == "getRelayCa" {
            operation = operation.description(Some("Sin autenticación: la CA es pública y solo se usa para validar el TLS del relay. El cliente la descarga al unirse y la acepta únicamente si su SHA-256 (del DER) coincide con relay_ca_sha256 del código de unión. 404 not_found si el servidor no tiene configurada la CA. PEM canónico de un único certificado. Cache-Control: public, max-age=300."));
        }
        if id == "reportDeviceStatus" {
            operation = operation.description(Some("hostname opcional; se recortan espacios, se aceptan 1..64 caracteres Unicode y se rechazan controles C0/C1 y formato bidireccional U+202A–U+202E/U+2066–U+2069 (400 invalid_report). Ausente o null no borra el último hostname. Un hostname válido actualiza name solo cuando name_source=device; nunca sobrescribe un nombre administrativo. services opcional (ver DeviceReportInput): máximo 64, sin puertos duplicados; mismos límites de tamaño, nonce y tasa que el resto del informe. versions opcional (ADR-025, ver DeviceReportInput): como máximo 3 entradas, una por componente; inválido: 400 invalid_report."));
            operation = operation.parameter(
                ParameterBuilder::new()
                    .name("config_v3")
                    .parameter_in(ParameterIn::Query)
                    .required(Required::False)
                    .schema(Some(boolean()))
                    .description(Some("true o false: fija la capacidad v3 guardada del dispositivo (ADR-031); cada cambio se audita (device.config_v3). Ausente: no cambia lo guardado. Va en la consulta, dentro de la firma AtDevice, para que un control plane anterior con JSON estricto no rechace el cuerpo.")),
            );
        }
        if id == "listAutoPeers" {
            operation = operation.description(Some("ADR-031. UUID de los dispositivos con conexión automática con este. No incluye las conexiones que existen solo por políticas manuales."));
        }
        if id == "removeAutoPeer" {
            operation = operation.description(Some("ADR-031. Añade una exclusión entre dos dispositivos de la red: su conexión automática deja de existir. 204 si la pareja tenía conexión automática; 404 not_found si no es automática o no existe. No borra ni modifica políticas manuales. La exclusión permanece tras reconectar uno de los dos dispositivos. Auditoría auto_peer.block con {peer}."));
        }
        if id == "leaveDeviceNetwork" {
            operation = operation.description(Some("Cuerpo vacío (límite 1024 bytes; exceso o contenido no vacío: 400 invalid_request). Reutiliza la firma AtDevice, ventana de 60 s, anti-replay y device_per_minute. Admite pending y approved; revoked responde 200 sin cambios. Actor device, acción device.leave; libera direcciones y rechaza rutas solo del firmante."));
        }
        if id == "getServerInfo" {
            operation = operation.description(Some("Solo dispositivos aprobados; misma firma AtDevice, ventana de 60 s, anti-replay, límite device_per_minute y límite global de cuerpo que /device/peers. No permite elegir red: devuelve solo la del firmante. Certificado ausente: issuer_cert_not_after_unix=null. Version y commit proceden de la compilación del control plane (--version/ATENEA_ONE_BUILD_COMMIT). Coordinator y relay se omiten: no existe canal real de consulta de sus versiones."));
        }
        if id == "listMembers" {
            operation = operation.description(Some("display_name: string|null visible a todos los miembros. email: string|null visible a owner/admin; para member siempre null. 404 not_found si no pertenece a la organización."));
        }
        if matches!(
            id,
            "createServiceToken" | "listServiceTokens" | "revokeServiceToken"
        ) {
            operation = operation.description(Some("Solo owner (ADR-020); un token de servicio no puede gestionar tokens (403). create: CSRF, ttl_secs 3600..=7776000 (400 invalid_ttl), name como los demás nombres (400 invalid_name); el valor `token` se devuelve una sola vez y solo se guarda su SHA-256. 429 rate_limited. revoke: efecto inmediato; 404 si no existe, es de otra organización o ya está revocado."));
        }
        if id == "setMember" || id == "addMemberByEmail" {
            operation = operation.description(Some("Solo owner. 400 invalid_role; 404 not_found si el usuario no existe o la organización es ajena; 403 forbidden si el usuario es el interno de un token de servicio; 409 last_owner al degradar al último owner. Auditoría member.set con {previous_role: string|null, role: string}; previous_role=null al añadir. Responde Member con display_name y email."));
        }
        if id == "addMemberByEmail" {
            operation = operation.description(Some("Solo owner y CSRF. Correo completo exacto sin distinguir mayúsculas; no recorta ni busca por fragmentos. El usuario debe haber iniciado sesión. 400 invalid_role; 404 not_found uniforme para usuario inexistente u organización ajena; 409 conflict si varias identidades tienen ese correo, 409 last_owner al degradar al último owner. Auditoría member.set con {previous_role: string|null, role: string}. Ráfaga 10, reposición 10/minuto por sesión (incluidos intentos fallidos), 429 rate_limited. Riesgo residual: un owner puede averiguar qué correos han iniciado sesión; múltiples sesiones y reinicios renuevan el cupo."));
        }
        if id == "renameOrganization" {
            operation = operation.description(Some("Solo owner y CSRF. name no vacío ni solo espacios; máximo 255 bytes UTF-8 (mismo validador que crear). 400 invalid_name; 403 forbidden o csrf; 404 not_found para organización ajena. No hay unicidad de nombres de organización. Auditoría org.rename con {previous_name, name}."));
        }
        if id == "updateNetwork" {
            operation = operation.description(Some("Solo owner/admin y CSRF. name y auto_connect son opcionales, pero hace falta uno de los dos (400 invalid_request). name reutiliza el validador de creación (400 invalid_name); además debe caber en código de unión (1..48 bytes, sin recortes ni controles: 409 invalid_network_name_for_code) y la URL pública debe ser compatible (409 invalid_public_url_for_code). Unicidad dentro de la organización: 409 conflict. auto_connect solo afecta a las aprobaciones futuras y no altera las conexiones existentes (ADR-031); se audita como network.auto_connect solo si difiere del valor guardado. 403 forbidden o csrf; 404 not_found para red ajena. Auditoría network.rename con {previous_name, name} al renombrar. Los códigos emitidos conservan el nombre anterior informativo y no se invalidan."));
        }
        if matches!(id, "previewConnectApproved" | "connectApproved") {
            operation = operation.description(Some("ADR-034. Solo owner/admin; POST con CSRF. GET no escribe: informa de approved, pairs_total, pairs_new, exceptions_kept (parejas excluidas que se conservan), manual_approved (aprobados con el ajuste desactivado que pasarán a conectarse con todos) y fits ({ok:true}, o {ok:false, code: config_v3_required|policy_overflow, device_id}). POST exige approved igual al número actual de aprobados (409 stale_preview si no); si la red no cabe responde 409 con el code y error.device_id, sin cambios parciales. Es idempotente, no cambia networks.auto_connect ni crea políticas, y respeta las excepciones. Auditoría network.connect_approved con {pairs_new, previous:[{device_id, approval_order, auto_connect_on_approval}]}; no se audita si no cambió nada. 403 forbidden o csrf; 404 not_found para red ajena."));
        }
        if matches!(id, "getNetwork" | "listNetworks" | "createNetwork") {
            operation = operation.description(Some("Network incluye issuer_cert_not_after: string(date-time)|null, calculado del certificado de emisor almacenado; null si no existe. No devuelve el certificado. root_mode: managed (ADR-029: el servidor genera y cifra la raíz y firma y renueva solo el certificado) o own (la raíz es del usuario, ADR-028). auto_connect: true o false; solo afecta a las aprobaciones futuras (ADR-031)."));
        }
        if id == "createNetwork" {
            operation = operation.description(Some("Solo name es obligatorio. Sin root_anchor la red es gestionada: el servidor genera la raíz, la guarda cifrada con su clave de envoltura y firma el primer certificado de emisor (30 días, renovado solo); 409 managed_unavailable si el servidor no tiene clave de envoltura. Con root_anchor (64 hex) la raíz es del usuario. Con ipv6=false la red es solo IPv4 (ipv6_cidr queda null; 400 invalid_cidr si además se da ipv6_cidr). ipv4_pool {start,end} limita el reparto de direcciones a ese rango (409 network_full al agotarlo): debe caber en ipv4_cidr sin usar su dirección de red ni la de difusión, y sin ipv4_cidr la red es el bloque privado más pequeño que lo contiene; 400 invalid_pool si no. Sin ipv4_cidr/ipv6_cidr se asignan solos: el primer /24 libre de 10.64.0.0/10 (409 address_pool_exhausted si no queda) y un /64 ULA. 409 network_limit si algún owner de la organización ya posee el máximo de redes entre todas sus organizaciones; 409 overlapping_network si los CIDR indicados se solapan."));
        }
        if id == "setIssuerCertificate" {
            operation = operation.description(Some("409 managed_network en una red gestionada: el servidor firma y renueva su certificado. En una red de raíz propia valida que parsea, que lo firma su raíz y que es de la clave de emisor del servidor (400 wrong_issuer); 409 serial_rollback con un serial menor que el instalado."));
        }
        if id == "getServer" {
            operation = operation.description(Some("Sesión válida y al menos una membresía, de cualquier rol. 401 invalid_session; 403 forbidden sin membresías. Ráfaga 60 y reposición 60/minuto por sesión, 429 rate_limited. Cache-Control: no-store. control_plane.version=CARGO_PKG_VERSION y commit=ATENEA_ONE_BUILD_COMMIT o unknown; server_time es string(date-time). No incluye coordinator ni relay: no hay canal real para conocer sus versiones."));
        }
        if matches!(id, "registerAccount" | "loginLocal" | "recoverAccount") {
            operation = operation.description(Some("ADR-028. Sin sesión previa; el cuerpo debe ser application/json. El correo es el de la cuenta, sin verificar, en minúsculas; no se guarda como users.email. register: 403 registration_closed si el operador no lo abrió; 400 invalid_login o invalid_password (mínimo 12 caracteres); 409 conflict si el correo ya existe; 429 rate_limited por IP y global. Crea la organización personal, abre sesión (Set-Cookie) y devuelve diez códigos de recuperación una sola vez. login: 401 invalid_credentials igual para correo desconocido y contraseña errónea; 5 fallos seguidos bloquean la cuenta con espera creciente (429 rate_limited). recover: consume un código, cambia la contraseña y cierra todas las sesiones de la cuenta; no inicia sesión."));
        }
        if id == "getIssuer" {
            operation = operation.description(Some("Sesión válida. issuer_pubkey es la clave pública Ed25519 del emisor del servidor, en hexadecimal: el usuario la pone en el certificado de emisor que firma con su raíz (ADR-028 D1). Ráfaga 60 y reposición 60/minuto por sesión, 429 rate_limited."));
        }
        if matches!(
            id,
            "createInvitation"
                | "listInvitations"
                | "revokeInvitation"
                | "acceptInvitation"
                | "listNetworkMembers"
                | "setNetworkMember"
                | "removeNetworkMember"
                | "listSharedNetworks"
        ) {
            operation = operation.description(Some("ADR-028 D6 y D7. Crear, listar y anular invitaciones, y listar, cambiar o quitar miembros por invitación: solo el owner de la organización de la red (403 forbidden a un miembro de la red, 404 a quien no la ve). Una invitación es un enlace de un solo uso que caduca a los 7 días y lleva el rol viewer (lee) o enroller (además genera códigos de unión y aprueba dispositivos escribiendo su huella completa). create: 400 invalid_role; 409 invitation_limit con el máximo de vigentes (10 por defecto); el token se devuelve una sola vez y solo se guarda su SHA-256; 429 rate_limited. accept: sesión de cualquier cuenta; invitación inexistente, caducada, anulada o ya usada: 404; 409 already_member si ya tiene acceso a la red (la invitación no se consume); 429 rate_limited. Quitar a un miembro no revoca los dispositivos que aprobó; la auditoría dice quién aprobó cada uno. listSharedNetworks: solo las redes a las que la cuenta pertenece por invitación."));
        }
        if id == "approveDevice" {
            operation = operation.description(Some("Admin u owner de la organización, o enroller de la red. El cuerpo es opcional para un administrador; un enroller debe enviar {fingerprint} con la huella completa del dispositivo pendiente (400 invalid_request si falta, 409 fingerprint_mismatch si no coincide). Auditoría device.approve con {addresses}; si aprueba un enroller añade by=enroller."));
        }
        paths = paths.path(path, PathItem::new(method, operation));
    }
    OpenApiBuilder::new()
        .info(Info::new("Atenea One control plane", "1.0.0"))
        .paths(paths.build())
        .components(Some(schemas().build()))
        .build()
}

#[cfg(test)]
mod tests {
    #[test]
    fn contract_covers_routes_and_security() {
        let document = serde_json::to_value(super::document()).unwrap();
        assert_eq!(document["paths"].as_object().unwrap().len(), 69);
        let relay_ca = &document["paths"]["/api/v1/relay-ca"]["get"];
        assert!(relay_ca.get("security").is_none());
        assert!(relay_ca["responses"]["200"]["content"]["application/x-pem-file"].is_object());
        assert!(relay_ca["responses"]["404"].is_object());
        for path in [
            "/api/v1/networks/{net}/join-code",
            "/api/v1/networks/{net}/enrollment-tokens",
        ] {
            let method = if path.ends_with("join-code") {
                "get"
            } else {
                "post"
            };
            let params = document["paths"][path][method]["parameters"]
                .as_array()
                .unwrap();
            assert!(
                params
                    .iter()
                    .any(|p| p["name"] == "conectividad" && p["in"] == "query")
            );
        }
        let leave = &document["paths"]["/api/v1/device/leave"]["post"];
        assert!(leave["security"][0].get("device").is_some());
        assert!(leave.get("requestBody").is_none());
        assert_eq!(
            leave["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/DeviceState"
        );
        assert_eq!(
            document["paths"]["/api/v1/session"]["get"]["responses"]["200"]["content"]["application/json"]
                ["schema"]["$ref"],
            "#/components/schemas/Session"
        );
        assert!(
            document["paths"]["/auth/logout"]["post"]["security"][0]
                .get("csrf")
                .is_some()
        );
        assert!(
            document["paths"]["/api/v1/device/config"]["get"]["responses"]["200"]["content"]
                .get("application/octet-stream")
                .is_some()
        );
        assert_eq!(
            document["paths"]["/api/v1/device/status"]["post"]["requestBody"]["content"]["application/json"]
                ["schema"]["$ref"],
            "#/components/schemas/DeviceReportInput"
        );
        assert!(
            document["components"]["schemas"]["Device"]["properties"]
                .get("connection")
                .is_some()
        );
        assert_eq!(
            document["components"]["schemas"]["Enrollment"]["properties"]["name_auto"]["default"],
            false
        );
        assert!(
            document["components"]["schemas"]["DeviceUpdate"]["properties"]
                .get("use_system_name")
                .is_some()
        );
        assert!(
            document["components"]["schemas"]["DeviceReportInput"]["properties"]
                .get("hostname")
                .is_some()
        );
        for field in ["services", "services_at"] {
            assert!(
                document["components"]["schemas"]["Device"]["properties"]
                    .get(field)
                    .is_some()
            );
        }
        assert!(
            document["components"]["schemas"]["DevicePeer"]["properties"]
                .get("services")
                .is_some()
        );
        assert!(
            document["components"]["schemas"]["DeviceReportInput"]["properties"]
                .get("services")
                .is_some()
        );
        // ADR-025: versiones instaladas por dispositivo.
        for field in ["versions", "versions_at"] {
            for schema in ["Device", "DevicePeer"] {
                assert!(
                    document["components"]["schemas"][schema]["properties"]
                        .get(field)
                        .is_some(),
                    "{schema}.{field}"
                );
                assert!(
                    document["components"]["schemas"][schema]["required"]
                        .as_array()
                        .is_some_and(|r| r.iter().any(|f| f == field)),
                    "{schema}.{field} es obligatorio"
                );
            }
        }
        let version = &document["components"]["schemas"]["DeviceVersion"];
        assert_eq!(
            version["properties"]["component"]["enum"],
            serde_json::json!(["agent", "cli", "desktop"])
        );
        assert_eq!(version["properties"]["version"]["maxLength"], 32);
        assert_eq!(
            document["components"]["schemas"]["DeviceReportInput"]["properties"]["versions"]["oneOf"]
                [0]["maxItems"],
            3
        );
        assert!(
            !document["components"]["schemas"]["DeviceReportInput"]["required"]
                .as_array()
                .is_some_and(|r| r.iter().any(|f| f == "versions")),
            "versions es opcional en el informe"
        );
        for field in ["name_source", "hostname"] {
            assert!(
                document["components"]["schemas"]["Device"]["properties"]
                    .get(field)
                    .is_some()
            );
        }
        let peers = &document["paths"]["/api/v1/device/peers"]["get"];
        assert!(peers["security"][0].get("device").is_some());
        assert_eq!(
            peers["responses"]["200"]["content"]["application/json"]["schema"]["items"]["$ref"],
            "#/components/schemas/DevicePeer"
        );
        assert_eq!(
            peers["responses"]["200"]["headers"]["Cache-Control"]["schema"]["enum"][0],
            "no-store"
        );
        assert!(peers["responses"].get("429").is_some());
        for (path, method, csrf) in [
            ("/api/v1/orgs/{org}", "patch", true),
            ("/api/v1/networks/{net}", "patch", true),
            ("/api/v1/orgs/{org}/members", "post", true),
            ("/api/v1/server", "get", false),
        ] {
            let operation = &document["paths"][path][method];
            assert!(operation["security"][0].get("session").is_some());
            assert_eq!(operation["security"][0].get("csrf").is_some(), csrf);
            assert!(operation["responses"]["200"].is_object());
        }
    }

    #[test]
    fn auto_connections_contract() {
        let document = serde_json::to_value(super::document()).unwrap();
        let schemas = &document["components"]["schemas"];
        assert!(
            schemas["Network"]["required"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!("auto_connect"))
        );
        assert_eq!(
            schemas["NewNetwork"]["properties"]["auto_connect"]["type"],
            "boolean"
        );
        assert_eq!(
            schemas["NewNetwork"]["required"],
            serde_json::json!(["name"])
        );
        assert_eq!(
            schemas["NetworkUpdate"]["properties"]["auto_connect"]["type"],
            "boolean"
        );
        assert!(
            schemas["NetworkUpdate"]["required"]
                .as_array()
                .is_none_or(Vec::is_empty)
        );
        assert_eq!(
            document["paths"]["/api/v1/networks/{net}"]["patch"]["requestBody"]["content"]["application/json"]
                ["schema"]["$ref"],
            "#/components/schemas/NetworkUpdate"
        );
        let peers = &document["paths"]["/api/v1/networks/{net}/devices/{dev}/auto-peers"]["get"];
        assert_eq!(
            peers["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/AutoPeerIds"
        );
        assert_eq!(schemas["AutoPeerIds"]["type"], "array");
        let remove =
            &document["paths"]["/api/v1/networks/{net}/devices/{dev}/auto-peers/{peer}"]["delete"];
        assert!(remove["security"][0].get("csrf").is_some());
        assert!(remove["responses"].get("204").is_some());
        assert!(remove["responses"].get("404").is_some());
        let status = &document["paths"]["/api/v1/device/status"]["post"];
        assert!(
            status["parameters"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "config_v3" && p["in"] == "query")
        );
        for schema in ["Enrollment", "JoinRequest"] {
            assert_eq!(schemas[schema]["properties"]["config_v3"]["default"], false);
            assert!(
                !schemas[schema]["required"]
                    .as_array()
                    .unwrap()
                    .contains(&serde_json::json!("config_v3"))
            );
        }
    }
}
