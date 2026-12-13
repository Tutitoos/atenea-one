// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { Fragment, useState } from 'react';
import { api, ApiError, type Model } from '@atenea-one/api-client';
import {
  Button, Card, ConfirmDialog, CopyButton, Dialog, EmptyState, Field, RunButton, Select, StatusBadge,
} from './ui';
import { connection, errorText } from './domain';
import { DeviceDetail } from './device-detail';

const states = { pending: 'Pendiente', approved: 'Aprobado', revoked: 'Revocado' };
const connectionLabels = { online: 'En línea', stale: 'Informe antiguo', offline: 'Sin conexión', unknown: 'Desconocida' };
const tones = { online: 'ok', stale: 'warn', offline: 'bad', unknown: 'neutral' } as const;
const columns = [
  ['name', 'Nombre'], ['status', 'Estado'], ['connection', 'Conexión'], ['ip', 'IP'], ['activity', 'Última actividad'],
] as const;
type SortColumn = typeof columns[number][0];

// Un enroller (ADR-028 D6) aprueba escribiendo la huella completa, como un delegado: no basta pulsar.
function ApproveByFingerprint({ device, net, refresh }: { device: Model<'Device'>; net: string; refresh: () => Promise<unknown> }) {
  const [value, setValue] = useState('');
  const [message, setMessage] = useState('');
  return <Dialog trigger="Aprobar" title={`Aprobar ${device.name}`}
    description="Escribe la huella completa que muestra el propio dispositivo, no la que ves aquí.">
    <form className="action-form" onSubmit={event => {
      event.preventDefault(); setMessage('');
      void (async () => {
        try {
          await api.POST('/api/v1/networks/{net}/devices/{dev}/approve', {
            params: { path: { net, dev: device.id } }, body: { fingerprint: value.trim() },
          });
          await refresh();
        } catch (error) {
          setMessage(error instanceof ApiError && error.detail.error.code === 'fingerprint_mismatch' ?
            'La huella no coincide con la del dispositivo pendiente.' : errorText(error, 'No se pudo aprobar.'));
        }
      })();
    }}>
      <Field label="Huella completa">{props => <input {...props} type="text" required autoComplete="off"
        value={value} onChange={event => setValue(event.target.value)}/>}</Field>
      <Button type="submit" variant="primary">Confirmar aprobación</Button><p role="status">{message}</p>
    </form>
  </Dialog>;
}

export function Devices({ devices, accessRole, net, elapsed, refresh, routes = [], status = 'all', grants, enroll = false, autoConnections = false, deviceNotes = false, notes }: {
  devices: Model<'Device'>[]; accessRole: Model<'Role'>; net: string; elapsed: number;
  refresh: () => Promise<unknown>; routes?: Model<'Route'>[]; status?: string;
  grants?: Model<'DeviceGrant'>[]; enroll?: boolean; autoConnections?: boolean; deviceNotes?: boolean;
  /** Notas de los administradores (solo se pasan a quien puede leerlas): marcan el inventario y entran en la búsqueda. */
  notes?: Model<'DeviceNote'>[];
}) {
  const [search, setSearch] = useState('');
  const [stateFilter, setStateFilter] = useState(status);
  const [typeFilter, setTypeFilter] = useState('all');
  const [connectionFilter, setConnectionFilter] = useState('all');
  const [sort, setSort] = useState<{ column: SortColumn; descending: boolean }>({ column: 'name', descending: false });
  const [expanded, setExpanded] = useState<string[]>([]);
  const canEdit = accessRole !== 'member';
  const pending = devices.filter(device => device.status === 'pending');
  const noteOf = (id: string) => notes?.find(item => item.device_id === id)?.note ?? null;
  const query = search.trim().toLocaleLowerCase('es');
  const rows = devices.filter(device =>
    (stateFilter === 'all' || device.status === stateFilter) &&
    (typeFilter === 'all' || device.role === typeFilter) &&
    (connectionFilter === 'all' || connection(device.report, elapsed) === connectionFilter) &&
    [device.name, device.ipv4, device.ipv6, device.fingerprint, noteOf(device.id)].some(value => value?.toLocaleLowerCase('es').includes(query)),
  );
  const sortValue = (device: Model<'Device'>) => {
    switch (sort.column) {
      case 'name': return device.name;
      case 'status': return states[device.status];
      case 'connection': return connectionLabels[connection(device.report, elapsed)];
      case 'ip': return device.ipv4 ?? device.ipv6 ?? '';
      case 'activity': return device.report?.reported_at ?? '';
    }
  };
  rows.sort((a, b) => sortValue(a).localeCompare(sortValue(b), 'es', { numeric: true }) * (sort.descending ? -1 : 1));
  return <div className="devices-page">
    {pending.length > 0 && <Card title={`Solicitudes pendientes (${pending.length})`} className="devices-pending">
      <ul>{pending.map(device => {
        const params = { path: { net, dev: device.id } };
        return <li key={device.id}>
          <div><h3>{device.name}</h3><p><span>{device.join_origin === 'request' ? 'Solicitud de unión' : 'Token de incorporación'}</span>
            {' · '}<time dateTime={device.enrolled_at}>{new Date(device.enrolled_at).toLocaleString('es')}</time></p>
            <p className="devices-fingerprint"><code>{device.fingerprint}</code>
              <CopyButton value={device.fingerprint} label={`Copiar huella de ${device.name}`}/></p></div>
          {canEdit ? <div className="actions">
            <Dialog trigger="Aprobar" title={`Aprobar ${device.name}`}
              description="Compara esta huella por otro canal antes de confirmar.">
              <code className="devices-fingerprint">{device.fingerprint}</code>
              <RunButton variant="primary" run={async () => {
                await api.POST('/api/v1/networks/{net}/devices/{dev}/approve', { params });
                await refresh();
              }}>Confirmar aprobación</RunButton>
            </Dialog>
            <ConfirmDialog trigger="Rechazar" title={`Rechazar ${device.name}`}
              description="No se podrá volver a aprobar esta solicitud. El dispositivo deberá iniciar una nueva incorporación."
              label="Confirmar rechazo" confirm={async () => {
                await api.POST('/api/v1/networks/{net}/devices/{dev}/revoke', { params });
                await refresh();
              }}/>
          </div> : enroll ? <div className="actions"><ApproveByFingerprint device={device} net={net} refresh={refresh}/></div> : <p>Solo lectura</p>}
        </li>;
      })}</ul>
    </Card>}
    <Card title="Inventario">
      <div className="devices-filters">
        <Field label="Buscar dispositivos" help="Por nombre, IP, huella completa o nota.">{props =>
          <input {...props} type="search" value={search} onChange={event => setSearch(event.target.value)}/>}</Field>
        <Field label="Estado">{props => <Select {...props} value={stateFilter} onChange={setStateFilter}
          options={[{ value: 'all', label: 'Todos los estados' },
            ...Object.entries(states).map(([value, label]) => ({ value, label }))]}/>}</Field>
        <Field label="Tipo">{props => <Select {...props} value={typeFilter} onChange={setTypeFilter}
          options={[{ value: 'all', label: 'Todos los tipos' }, { value: 'device', label: 'Dispositivo' },
            { value: 'server', label: 'Servidor' }]}/>}</Field>
        <Field label="Conexión">{props => <Select {...props} value={connectionFilter} onChange={setConnectionFilter}
          options={[{ value: 'all', label: 'Todas' },
            ...Object.entries(connectionLabels).map(([value, label]) => ({ value, label }))]}/>}</Field>
      </div>
      {!devices.length ? <EmptyState message="No hay dispositivos."
        action={canEdit ? 'Crea un token en Incorporar para añadir el primero.' : 'Pide a un administrador que incorpore un dispositivo.'}/>
        : !rows.length ? <EmptyState message="Ningún resultado para el filtro." action={
          <Button onClick={() => { setSearch(''); setStateFilter('all'); setTypeFilter('all'); setConnectionFilter('all'); }}>Limpiar filtros</Button>
        }/> : <>
          {devices.every(device => device.status === 'pending') &&
            <p>Hay solicitudes pendientes de revisión.</p>}
          <div className="table-scroll"><table className="devices-table">
            <caption>Inventario · los caminos son declaraciones de los agentes</caption>
            <thead><tr>{columns.map(([column, label]) =>
              <th scope="col" key={column} aria-sort={sort.column === column ? sort.descending ? 'descending' : 'ascending' : 'none'}>
                <Button variant="link" aria-label={`Ordenar por ${label}`} onClick={() => setSort({
                  column, descending: sort.column === column && !sort.descending,
                })}>{label}{sort.column === column ? sort.descending ? ' ↓' : ' ↑' : ''}</Button>
              </th>)}</tr></thead>
            <tbody>{rows.map(device => {
              const isExpanded = expanded.includes(device.id);
              const state = connection(device.report, elapsed);
              return <Fragment key={device.id}><tr>
                <td><Button variant="link" aria-label={`Ver detalle de ${device.name}`}
                  aria-expanded={isExpanded} aria-controls={isExpanded ? `device-${device.id}` : undefined} onClick={() =>
                    setExpanded(current => isExpanded ? current.filter(id => id !== device.id) : [...current, device.id])}>
                  {device.name}</Button><br/><StatusBadge>{device.role === 'server' ? 'Servidor' : 'Dispositivo'}</StatusBadge>
                  {noteOf(device.id) && <> <StatusBadge>Con nota</StatusBadge></>}</td>
                <td><StatusBadge tone={device.status === 'approved' ? 'ok' : device.status === 'pending' ? 'warn' : 'bad'}>
                  {states[device.status]}</StatusBadge></td>
                <td><StatusBadge tone={tones[state]}>{connectionLabels[state]}</StatusBadge></td>
                <td>{device.ipv4 && <div>{device.ipv4}</div>}{device.ipv6 && <div>{device.ipv6}</div>}
                  {!device.ipv4 && !device.ipv6 && '—'}</td>
                <td>{device.report ? `Hace ${device.report.age_secs + elapsed} s` : 'Sin informe'}</td>
              </tr>
              {isExpanded && <tr id={`device-${device.id}`}><td colSpan={5}>
                <DeviceDetail device={device} devices={devices} net={net} elapsed={elapsed} routes={routes}
                  canEdit={canEdit} refresh={refresh} grants={grants} autoConnections={autoConnections} deviceNotes={deviceNotes}/>
              </td></tr>}
              </Fragment>;
            })}</tbody>
          </table></div>
        </>}
    </Card>
  </div>;
}
