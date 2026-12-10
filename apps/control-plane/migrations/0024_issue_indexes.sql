-- Dos consultas de la emisión de configuración (`GET /device/config` y `/device/peers`) corren con la fila de la red
-- bloqueada y no tenían índice: recorrían la tabla entera en cada petición de cada dispositivo.
-- `policies::rules` lee las políticas de la red (antes: todas las del servidor). Sirve también al ON DELETE CASCADE.
CREATE INDEX IF NOT EXISTS access_policies_network ON access_policies (network_id, id);
-- `issue` comprueba si ya auditó `config.issue` en la última hora (antes: todo el historial de la red, que no se purga).
CREATE INDEX IF NOT EXISTS audit_config_issue ON audit_events (network_id, target, at) WHERE action = 'config.issue';
-- CREATE INDEX normal bloquea las escrituras de ambas tablas mientras se crea (SQLx lo ejecuta en transacción):
-- migrar antes de sustituir el binario y reservar una ventana si `audit_events` es grande.
