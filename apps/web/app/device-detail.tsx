// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { api, ApiError, result, type Model } from '@atenea/api-client';
import { ActionForm, ConfirmDialog, CopyButton, Dialog, RunButton, ShortId, Status } from './ui';
import { endpointsSchema, nameSchema, noteSchema } from './domain';
import { Author, Delegation } from './device-grants';

const components = [['agent', 'Versión del agente'], ['cli', 'Versión de la CLI'], ['desktop', 'Versión de la aplicación']] as const;

/** ADR-025: `versions_at` nulo = nunca informó; con fecha, lo que falta no está instalado. Dato declarado por el agente, no verificado. */
function versionText(device: Model<'Device'>, component: typeof components[number][0]) {
  if (!device.versions_at) return 'Sin informar';
  const found = device.versions.find(item => item.component === component);
  if (!found) return 'No instalada';
  return found.commit === 'unknown' ? found.version : `${found.version} (${found.commit.slice(0, 7)})`;
}

/** Mismo plazo que `/device/peers` (ADR-024): pasado ese tiempo los pares ya no ven la lista, aunque el inventario la conserve. */
const SERVICES_FRESH_SECS = 120;

/** ADR-024 fase 6: `services_at` nulo = nunca informó (o publicación apagada); informado y vacío = no publica. Dato declarado, no abre ni autoriza nada. */
function Services({ device }: { device: Model<'Device'> }) {
  if (!device.services_at) return <p>Sin servicios informados (el agente no publica o nunca informó).</p>;
  const age = Math.max(0, Math.round((Date.now() - Date.parse(device.services_at)) / 1000));
  return <>
    {device.services.length ? <ul className="devices-services" aria-label={`Servicios publicados por ${device.name}`}>
      {device.services.map(service => <li key={service.port}>
        Puerto <code>{service.port}</code> · {service.scheme}{service.label && ` · ${service.label}`}</li>)}
    </ul> : <p>No publica servicios.</p>}
    {age > SERVICES_FRESH_SECS && <p className="warning" role="status">
      Último informe de servicios hace más de {SERVICES_FRESH_SECS} s: los demás dispositivos ya no ven esta lista.</p>}
    <small>Declarados por el agente el <time dateTime={device.services_at}>{new Date(device.services_at).toLocaleString('es')}</time>;
      publicar un servicio no lo hace alcanzable ni crea políticas, y no está verificado independientemente.</small>
  </>;
}

/** ADR-031: conexiones automáticas del dispositivo. Solo las automáticas: las políticas manuales siguen en «Políticas». */
function AutoConnections({ device, devices, net, canEdit, refresh }: {
  device: Model<'Device'>; devices: Model<'Device'>[]; net: string; canEdit: boolean; refresh: () => Promise<unknown>;
}) {
  const query = useQuery({ queryKey: ['network', net, 'devices', device.id, 'auto-peers'],
    queryFn: () => result(api.GET('/api/v1/networks/{net}/devices/{dev}/auto-peers', { params: { path: { net, dev: device.id } } })) });
  const remove = async (peer: string) => {
    try {
      await api.DELETE('/api/v1/networks/{net}/devices/{dev}/auto-peers/{peer}', { params: { path: { net, dev: device.id, peer } } });
    } catch (error) {
      if (!(error instanceof ApiError && error.status === 404)) throw error;
      await query.refetch();
      throw new Error('Esa conexión ya no es automática. La lista se ha actualizado.', { cause: error });
    }
    await refresh();
  };
  return <>
    <h4>Conexiones automáticas</h4>
    <Status query={query}/>
    {query.data && (query.data.length ? <>
      {canEdit && <p>No modifica las políticas manuales; otra política puede seguir permitiendo el acceso.</p>}
      <ul aria-label={`Conexiones automáticas de ${device.name}`}>{query.data.map(peer => {
        const other = devices.find(item => item.id === peer);
        return <li key={peer}>{other?.name ?? <ShortId value={peer}/>}{' '}
          {canEdit && <ConfirmDialog trigger={`Quitar conexión con ${other?.name ?? peer}`} title="Quitar conexión automática"
            description={`Excluye la conexión automática entre ${device.name} y ${other?.name ?? peer}. No modifica las políticas manuales; otra política puede seguir permitiendo el acceso. La exclusión permanece tras reconectar uno de los dos dispositivos.`}
            label="Quitar conexión" confirm={() => remove(peer)}/>}
        </li>;
      })}</ul>
    </> : <p>Ningún otro dispositivo se conecta automáticamente con este.</p>)}
  </>;
}

/** Nota privada de los administradores: solo se consulta con `canEdit` y nunca sale en la lista general de dispositivos. */
function DeviceNote({ device, net }: { device: Model<'Device'>; net: string }) {
  const params = { path: { net, dev: device.id } };
  const cache = useQueryClient();
  const query = useQuery({ queryKey: ['network', net, 'devices', device.id, 'note'],
    queryFn: () => result(api.GET('/api/v1/networks/{net}/devices/{dev}/note', { params })) });
  // La lista de notas (marca «Con nota» y búsqueda) es otra consulta: si no se invalida, queda vieja hasta recargar.
  const changed = async () => { await query.refetch(); await cache.invalidateQueries({ queryKey: ['network', net, 'device-notes'] }); };
  const note = query.data?.note;
  return <>
    <h4>Nota del administrador</h4>
    <Status query={query}/>
    {query.data && (note ? <p className="devices-note">{note}</p> : <p>Sin nota.</p>)}
    {query.data && <div className="actions">
      <Dialog trigger={note ? 'Editar nota' : 'Añadir nota'} title={`Nota de ${device.name}`}
        description="Solo la ven los administradores. No forma parte de la configuración de la red; máximo 500 caracteres.">
        <ActionForm label="Guardar nota" fields={[{ name: 'note', label: 'Nota', value: note ?? '' }]} submit={async values => {
          const parsed = noteSchema.safeParse(values.note);
          if (!parsed.success) throw new Error(parsed.error.issues[0].message);
          await api.PUT('/api/v1/networks/{net}/devices/{dev}/note', { params, body: { note: parsed.data } });
          await changed();
        }}/>
      </Dialog>
      {note && <ConfirmDialog trigger="Borrar nota" title={`Borrar la nota de ${device.name}`}
        description="La nota se borra para todos los administradores."
        label="Confirmar borrado de la nota" confirm={async () => {
          await api.DELETE('/api/v1/networks/{net}/devices/{dev}/note', { params });
          await changed();
        }}/>}
    </div>}
  </>;
}

export function DeviceDetail({ device, devices, net, elapsed, routes, canEdit, refresh, grants, autoConnections, deviceNotes }: {
  device: Model<'Device'>; devices: Model<'Device'>[]; net: string; elapsed: number;
  routes: Model<'Route'>[]; canEdit: boolean; refresh: () => Promise<unknown>;
  grants?: Model<'DeviceGrant'>[]; autoConnections?: boolean; deviceNotes?: boolean;
}) {
  const report = device.report;
  const params = { path: { net, dev: device.id } };
  return <section className="devices-detail" aria-label={`Detalle de ${device.name}`}>
    <h3>{device.name}</h3>
    <dl className="devices-metadata">
      <div><dt>ID</dt><dd><ShortId value={device.id}/></dd></div>
      <div><dt>Hostname</dt><dd>{device.hostname ?? 'Sin nombre del sistema comunicado'}</dd></div>
      <div><dt>Origen del nombre</dt><dd>{device.name_source === 'admin' ? 'administrativo' : 'del sistema'}</dd></div>
      <div><dt>Endpoints</dt><dd>{device.endpoints.join(', ') || 'Sin endpoints'}</dd></div>
      <div><dt>Dado de alta por</dt><dd><Author id={device.enrolled_by_device} devices={devices}/></dd></div>
      {components.map(([component, label]) => <div key={component}><dt>{label}</dt><dd>{versionText(device, component)}</dd></div>)}
    </dl>
    {device.versions_at && <small>Versiones declaradas por el agente el <time dateTime={device.versions_at}>{new Date(device.versions_at).toLocaleString('es')}</time>; no verificadas independientemente.</small>}
    <h4>Servicios publicados</h4>
    <Services device={device}/>
    <Delegation device={device} devices={devices} net={net} grants={grants} canEdit={canEdit} refresh={refresh}/>
    {autoConnections && device.status === 'approved' && <AutoConnections device={device} devices={devices} net={net} canEdit={canEdit} refresh={refresh}/>}
    {deviceNotes && canEdit && <DeviceNote device={device} net={net}/>}
    <p className="devices-fingerprint"><strong>Huella completa: </strong><code>{device.fingerprint}</code>
      <CopyButton value={device.fingerprint} label={`Copiar huella del detalle de ${device.name}`}/></p>
    {report ? <>
      <h4>Rutas, DNS y forwarding declarados</h4>
      <p>Forwarding: {report.forwarding_ok == null ? 'desconocido' : report.forwarding_ok ? 'correcto' : 'desactivado'}</p>
      <p>DNS: {report.dns ?? 'desconocido'}</p>
      {report.forwarding_ok === false && routes.some(route => route.device_id === device.id && route.status === 'approved') &&
        <p className="warning" role="status">Este router tiene rutas aprobadas pero declara forwarding desactivado; no puede reenviar tráfico de la LAN.</p>}
      {report.routes?.map(route => <p key={route.prefix}><code>{route.prefix}</code>: {' '}
        {{ installed: 'instalada', conflict: 'conflicto', pending: 'pendiente', unsupported: 'no soportada' }[route.state]}
        {route.reason && ` · ${route.reason}`}</p>)}
      {!report.routes?.length && <p>Sin rutas informadas</p>}
      <small>Declarado por el agente hace {report.age_secs + elapsed} s; no verificado independientemente.</small>
      <h4>Caminos declarados / antigüedad</h4>
      {report.paths.map(path => <div key={path.peer}>
        {devices.find(peer => peer.id === path.peer)?.name ?? 'Par'} <ShortId value={path.peer}/>: {path.path}
        {' · último RX '}{path.last_rx_secs == null ? 'desconocido' : `${path.last_rx_secs + report.age_secs + elapsed} s`}
        {path.rtt_ms != null && ` · RTT ${path.rtt_ms} ms`}
      </div>)}
      {!report.paths.length && <p>Sin caminos informados</p>}
      <small>Informe hace {report.age_secs + elapsed} s</small>
    </> : <p>Sin informe del agente</p>}
    {canEdit ? <div className="actions devices-actions">
      <Dialog trigger="Editar" title={`Editar ${device.name}`}
        description="Los endpoints son direcciones públicas declaradas por el administrador; máximo cuatro.">
        <ActionForm label="Guardar dispositivo" fields={[
          { name: 'name', label: 'Nombre', value: device.name,
            help: 'Si cambias el nombre, será administrativo y dejará de seguir el nombre del sistema.' },
          { name: 'endpoints', label: 'Endpoints separados por coma', value: device.endpoints.join(', '), required: false },
        ]} submit={async values => {
          const body: Model<'DeviceUpdate'> = {};
          if (values.name !== device.name) body.name = nameSchema.parse(values.name);
          const endpoints = endpointsSchema.parse(values.endpoints.trim()
            ? values.endpoints.split(',').map(value => value.trim()) : []);
          if (JSON.stringify(endpoints) !== JSON.stringify(device.endpoints)) body.endpoints = endpoints;
          if (!Object.keys(body).length) return;
          await api.PATCH('/api/v1/networks/{net}/devices/{dev}', { params, body });
          await refresh();
        }}/>
      </Dialog>
      <Dialog trigger="Cambiar tipo" title={`Cambiar tipo de ${device.name}`}
        description="El tipo solo afecta a la presentación, no concede permisos ni forma parte de la configuración firmada.">
        <p>{device.role === 'server' ? 'Servidor → Dispositivo' : 'Dispositivo → Servidor'}</p>
        <RunButton run={async () => {
          await api.PATCH('/api/v1/networks/{net}/devices/{dev}', {
            params, body: { role: device.role === 'server' ? 'device' : 'server' },
          });
          await refresh();
        }}>Confirmar cambio de tipo</RunButton>
      </Dialog>
      {device.name_source === 'admin' && (device.hostname ?
        <ConfirmDialog trigger="Volver al nombre del sistema" title={`Usar el nombre del sistema de ${device.name}`}
          description={`El nombre volverá a ser «${device.hostname}» y seguirá los cambios comunicados por el sistema.`}
          label="Confirmar nombre del sistema" confirm={async () => {
            await api.PATCH('/api/v1/networks/{net}/devices/{dev}', { params, body: { use_system_name: true } });
            await refresh();
          }}/>
        : <p>Para volver al nombre del sistema, el agente debe comunicar primero su hostname.</p>)}
      {device.status === 'approved' && <ConfirmDialog trigger="Revocar" title={`Revocar ${device.name}`}
        description="El dispositivo dejará de recibir configuración y se liberarán sus direcciones. No se puede deshacer."
        label="Confirmar revocación" confirm={async () => {
          await api.POST('/api/v1/networks/{net}/devices/{dev}/revoke', { params });
          await refresh();
        }}/>}
    </div> : <p>Solo lectura</p>}
  </section>;
}
