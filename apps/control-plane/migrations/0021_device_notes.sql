-- Notas de texto de los administradores sobre un dispositivo. Tabla aparte para que no salgan en la lista general de dispositivos.
CREATE TABLE device_notes (
  device_id uuid PRIMARY KEY REFERENCES devices ON DELETE CASCADE,
  network_id uuid NOT NULL REFERENCES networks ON DELETE CASCADE,
  note text NOT NULL CHECK (char_length(note) BETWEEN 1 AND 500),
  updated_by uuid NOT NULL REFERENCES users,
  updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX device_notes_network ON device_notes (network_id);
