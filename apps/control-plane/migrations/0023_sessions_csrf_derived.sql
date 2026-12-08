-- El token CSRF de una sesión se deriva ahora de su cookie y deja de guardarse: se borra el que estaba en claro y
-- las dos columnas quedan sin uso (nuevas filas: `csrf_hash` nulo y `csrf_token` vacío). Se conservan para no
-- reescribir la tabla; una reversión del binario obliga a iniciar sesión de nuevo.
ALTER TABLE sessions ALTER COLUMN csrf_hash DROP NOT NULL;
ALTER TABLE sessions ALTER COLUMN csrf_token SET DEFAULT '';
UPDATE sessions SET csrf_token = '', csrf_hash = NULL;
