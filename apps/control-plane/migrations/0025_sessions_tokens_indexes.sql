-- Consultas por columnas sin índice (las claves foráneas de PostgreSQL no lo crean) que recorrían la tabla entera:
-- · sessions(user_id): el tope de sesiones por usuario al iniciar sesión, el cierre de todas las sesiones de una cuenta y
--   el ON DELETE CASCADE al borrar un usuario.
CREATE INDEX IF NOT EXISTS sessions_user ON sessions (user_id, created_at DESC);
-- · enrollment_tokens(network_id): el ON DELETE CASCADE al borrar una red.
CREATE INDEX IF NOT EXISTS enrollment_tokens_network ON enrollment_tokens (network_id);
-- · enrollment_tokens(created_by_device): el cupo de códigos vivos de un delegado, la revocación de sus códigos y el
--   ON DELETE SET NULL al borrar el dispositivo (este último necesita el índice completo, no uno parcial).
CREATE INDEX IF NOT EXISTS enrollment_tokens_device ON enrollment_tokens (created_by_device);
-- CREATE INDEX normal bloquea las escrituras mientras se crea; las tres tablas son pequeñas, pero migrar antes de
-- sustituir el binario, como con 0024.
