// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, result, type Model } from '@atenea-one/api-client';
import { Button, Card, CopyButton, Field, Select } from './ui';
import { shellQuote, tokenSchema, errorText } from './domain';
import { CopyCode, JoinCommand } from './join-network';

/** `canAutoApprove`: un enroller (ADR-028 D6) solo aprueba escribiendo la huella; el servidor le rechaza `auto_approve` con 403, así que ni se le ofrece. */
export function Enrollment({ net, canAutoApprove }: { net: string; canAutoApprove: boolean }) {
  const [token, setToken] = useState<Model<'EnrollmentToken'> | null>(null);
  const [role, setRole] = useState('Dispositivo');
  const [ttl, setTtl] = useState('3600');
  const [auto, setAuto] = useState(false);
  const [legacy, setLegacy] = useState(false);
  const [issuedLegacy, setIssuedLegacy] = useState(false);
  // Misma consulta (y misma caché) que la tarjeta «Código de la red»: de ahí sale el STUN del servidor para el comando de un CLI anterior.
  const join = useQuery({ queryKey: ['network', net, 'join-code'], enabled: legacy, retry: false,
    queryFn: () => result(api.GET('/api/v1/networks/{net}/join-code', { params: { path: { net } } })) });
  const [error, setError] = useState('');
  const [ttlError, setTtlError] = useState('');
  const [pending, setPending] = useState(false);
  const commands = token ? 'atenea-one device-init --dir ./dispositivo\n' +
    `atenea-one enroll --url ${shellQuote(token.join.url)} --token ${shellQuote(token.join.token)}` +
    " --dir ./dispositivo --name 'mi-dispositivo'" : '';
  return <Card title="Token de inscripción" className="incorporar-token">
    <p>El token se muestra una sola vez y solo se conserva en memoria. Compártelo por un canal seguro.
      Al ocultarlo o salir de esta pestaña no se puede recuperar.</p>
    {token ? <div>
      <h3>Guarda ahora el documento join</h3>
      <p>Caduca: {new Date(token.expires_at).toLocaleString('es')}</p>
      {token.code ? <>
        <p>Este código contiene el token y se muestra una sola vez. Guárdalo ahora y compártelo solo por un canal seguro.</p>
        <CopyCode code={token.code} label="Código con token"/>
        <JoinCommand code={token.code} connectivity={token.connectivity} legacy={issuedLegacy} stun={join.data?.connectivity?.stun_host} url={token.join.url}/>
      </> : <p>El nombre de la red o la URL pública no caben en el formato del código. Puedes usar el flujo anterior con el documento join.</p>}
      <p>Huella de la raíz: <code>{token.root_anchor_fingerprint}</code>
        {token.root_anchor_fingerprint && <CopyButton value={token.root_anchor_fingerprint} label="Copiar huella de la raíz"/>}</p>
      <p>Compara la huella por otro canal de confianza.</p>
      <pre>{JSON.stringify(token.join, null, 2)}</pre>
      <CopyButton value={JSON.stringify(token.join, null, 2)} label="Copiar join"/>
      <p>Ejecuta en el dispositivo (el token también aparecerá en el historial de tu shell; usa un entorno protegido):</p>
      <pre>{commands}</pre><CopyButton value={commands} label="Copiar comandos de instalación"/>
      <p>Conserva network_id y root_anchor de join como ancla de confianza para configurar el agente. Verifica la huella antes de aprobar.</p>
      <Button onClick={() => setToken(null)}>Ya lo guardé: ocultar definitivamente</Button>
    </div> : <form className="incorporar-form" noValidate onSubmit={async event => {
      event.preventDefault(); setError(''); setTtlError('');
      const parsed = tokenSchema.safeParse({ ttl_secs: Number(ttl), auto_approve: canAutoApprove && auto });
      if (!parsed.success) { setTtlError('Usa un número entero entre 60 y 86400 segundos.'); return; }
      setPending(true);
      try {
        setToken(await result(api.POST('/api/v1/networks/{net}/enrollment-tokens', {
          params: legacy ? { path: { net }, query: { conectividad: '0' } } : { path: { net } },
          body: { ...parsed.data, role: role === 'Servidor' ? 'server' : 'device' },
        })));
        setIssuedLegacy(legacy);
      } catch (cause) { setError(errorText(cause, 'No se pudo crear el token.')); }
      finally { setPending(false); }
    }}>
      <Field label="Tipo" help="Dispositivo: equipo de usuario. Servidor: equipo que puede anunciar subredes y ofrecer servicios a la red.">{props =>
        <Select {...props} value={role} onChange={setRole}
          options={['Dispositivo', 'Servidor'].map(value => ({ value, label: value }))}/>}
      </Field>
      <Field label="Validez (segundos, 60–86400)" help="Una hora son 3600 segundos. El token deja de permitir inscripciones al caducar."
        error={ttlError}>{props => <input {...props} type="number" min="60" max="86400" step="1"
          value={ttl} onChange={event => setTtl(event.target.value)}/>}</Field>
      {canAutoApprove && <Field label="Aprobar automáticamente (omite la revisión de huella)"
        help="Advertencia: quien tenga el token entrará sin aprobación manual. Actívalo solo si puedes verificar a quién se lo entregas.">{props =>
        <input {...props} type="checkbox" checked={auto} onChange={event => setAuto(event.target.checked)}/>}
      </Field>}
      <Field label="Para un equipo con un CLI anterior a la 0.1.9 (código sin conectividad)"
        help="Los CLI anteriores rechazan el código con conectividad. Con esto el código no lleva STUN ni CA: habrá que pasar --stun-host y, si hace falta, --relay-ca.">{props =>
        <input {...props} type="checkbox" checked={legacy} onChange={event => setLegacy(event.target.checked)}/>}
      </Field>
      <Button type="submit" variant="primary" loading={pending}>Crear token</Button>
      {error && <p role="alert">{error}</p>}
    </form>}
  </Card>;
}
