-- El bloqueo por fallos de contraseña deja de ser de la cuenta entera: cualquiera que conociera un correo podía
-- dejar fuera a su dueño. Ahora el contador es por (cuenta, grupo de IP cliente) y un atacante solo se bloquea
-- a sí mismo. Aditivo: `local_credentials.failed_attempts` y `locked_until` quedan sin uso para que el binario
-- anterior siga funcionando si se revierte.
CREATE TABLE login_failures (
  login text NOT NULL REFERENCES local_credentials (login) ON DELETE CASCADE,
  ip_group text NOT NULL,
  failed_attempts integer NOT NULL DEFAULT 0,
  locked_until timestamptz,
  updated_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (login, ip_group)
);
CREATE INDEX login_failures_updated_at ON login_failures (updated_at);
