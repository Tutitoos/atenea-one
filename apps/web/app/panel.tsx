// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { useEffect } from 'react';
import { Link, useLocation, useSearchParams } from 'react-router';
import { useQuery, useQueryClient, type UseQueryResult } from '@tanstack/react-query';
import { api, ApiError, result, type Model } from '@atenea-one/api-client';
import { Field, PageHeader, QueryAnnouncements, RunButton, Select, Status, StatusBadge, UpdatedIndicator } from './ui';
import { CreateOrganization, Organizations } from './organizations';
import { Breadcrumbs } from './breadcrumbs';
import { sections } from './sections';
import { useClock, useNetworkEvents } from './live';
import { ranges, secondsSince } from './domain';
import { useServerInfo } from './server-status';
import { LocalAccess } from './accounts';
import { AcceptInvitation, SharedNetworks, useInvitationToken } from './sharing';

// Valor de `?org=` para las redes que la cuenta ve por invitación; no es una organización real.
const SHARED = 'compartidas';
const sharedOrganization: Model<'Organization'> = { id: SHARED, name: 'Compartidas conmigo', personal: false, role: 'member' };

export function Login({ expired = false }: { expired?: boolean }) {
  return <main className="login"><div className="card"><p className="eyebrow">ATENEA ONE</p>
    <h1>Tu red, bajo tu control.</h1><p>{expired ?
      'Tu sesión ha caducado o no has iniciado sesión. Tus cambios sin guardar no se enviarán.' :
      'Identifícate con el proveedor de tu organización para operar la red privada.'}</p>
    <a className="button primary" href="/auth/login">Iniciar sesión con OIDC</a>
    <hr/><LocalAccess/>
    {typeof sessionStorage !== 'undefined' && sessionStorage.getItem('atenea-one-invitacion') && <p className="muted" role="note">
      Tienes una invitación pendiente: inicia sesión o crea una cuenta y podrás aceptarla.</p>}
    <p className="muted">Las claves privadas permanecen fuera del panel.</p></div></main>;
}
// Cualquier ruta distinta de `/` llega aquí por el comodín del enrutador: no es el panel.
export default function Panel() {
  return useLocation().pathname === '/' ? <Dashboard/> : <NotFound/>;
}
function NotFound() {
  return <main><h1>Página no encontrada</h1><p>La dirección que has abierto no existe.</p><p><Link to="/">Ir al panel</Link></p></main>;
}
function Dashboard() {
  const [params, setParams] = useSearchParams();
  const cache = useQueryClient();
  const session = useQuery({ queryKey: ['session'], queryFn: () => result(api.GET('/api/v1/session')), refetchInterval: 30_000 });
  const server = useServerInfo();
  const orgs = useQuery({ queryKey: ['organizations'], queryFn: () => result(api.GET('/api/v1/orgs')), enabled: !!session.data });
  const selected = orgs.data?.find(org => org.id === params.get('org'));
  const net = params.get('net') ?? '';
  const section = sections.find(item => item.id === params.get('view')) ?? sections[0];
  const navigate = (org: string, network = '', view = sections[0].id) =>
    setParams({ org, ...(network ? { net: network, view } : {}) });
  const shared = params.get('org') === SHARED;
  const sharedNets = useQuery({ queryKey: ['shared-networks'], enabled: !!session.data, retry: false,
    queryFn: () => result(api.GET('/api/v1/shared-networks')) });
  const invitation = useInvitationToken();
  const orgId = selected?.id ?? SHARED;
  const sharedRole = sharedNets.data?.find(network => network.id === net)?.role;
  const networks = useQuery({ queryKey: ['org', selected?.id, 'networks'], enabled: !!selected,
    queryFn: () => result(api.GET('/api/v1/orgs/{org}/networks', { params: { path: { org: selected!.id } } })) });
  const selectedNetwork = useQuery({
    queryKey: ['network', net, 'detail'], enabled: !!session.data && !!net,
    queryFn: () => result(api.GET('/api/v1/networks/{net}', { params: { path: { net } } })),
  });
  const devices = useQuery({ queryKey: ['network', net, 'devices'], enabled: !!session.data && !!net,
    queryFn: () => result(api.GET('/api/v1/networks/{net}/devices', { params: { path: { net }, query: { revocados: '0' } } })) });
  const pending = devices.data?.filter(device => device.status === 'pending').length ?? 0;
  // Enlace directo desde escritorio: sin org se deduce de la red (la misma consulta de detalle, sin duplicarla); el
  // resto de parámetros (sección, filtros) se conserva.
  const owner = params.get('org') ? undefined : selectedNetwork.data;
  useEffect(() => {
    if (owner && !sharedNets.isPending) setParams(prev => {
      const next = new URLSearchParams(prev);
      next.set('org', sharedNets.data?.some(network => network.id === net) ? SHARED : owner.org_id);
      return next;
    }, { replace: true });
  }, [owner, sharedNets.isPending, sharedNets.data, net, setParams]);
  // Una cuenta nueva solo tiene su organización personal: se abre sin pedir que la elija. Un invitado sin organizaciones
  // abre «Compartidas conmigo», que es lo único que tiene.
  useEffect(() => {
    if (params.get('org') || net) return;
    if (orgs.data?.length === 1) setParams({ org: orgs.data[0].id }, { replace: true });
    else if (orgs.data?.length === 0 && sharedNets.data?.length) setParams({ org: SHARED }, { replace: true });
  }, [orgs.data, sharedNets.data, params, net, setParams]);
  if (session.error instanceof ApiError && session.error.status === 401) return <Login expired/>;
  if (!session.data) return <main><h1>Atenea One</h1><Status query={session}/>
    {session.isError && <RunButton run={() => session.refetch()}>Reintentar</RunButton>}</main>;
  return <div className="shell"><a className="skip" href="#contenido">Saltar al contenido</a>
    <QueryAnnouncements/>
    <aside className="sidebar"><header><a href="/" className="brand">△ Atenea One</a>
      <p className="eyebrow">PLANO DE CONTROL</p></header>
      <Field label="Organización">{props => <Select {...props} value={selected?.id ?? (shared ? SHARED : '')} onChange={navigate}
        placeholder="Selecciona organización"
        options={[...(orgs.data ?? []).map(org => ({ value: org.id, label: `${org.name} · ${org.role}` })),
          ...(sharedNets.data?.length ? [{ value: SHARED, label: 'Compartidas conmigo' }] : [])]}/>}</Field>
      <Status query={orgs}/>
      {/* La clave cierra el diálogo al abrirse la organización recién creada. */}
      <CreateOrganization key={selected?.id ?? 'ninguna'}/>
      {(selected || shared) && <><Field label="Red">{props => <Select {...props} value={net}
        onChange={network => navigate(orgId, network)} options={[{ value: '', label: 'Todas las redes' },
          ...(net && !(shared ? sharedNets.data : networks.data)?.some(network => network.id === net) ?
            [{ value: net, label: selectedNetwork.data?.name ?? (selectedNetwork.isError ? 'Red no disponible' : 'Cargando nombre de red…') }] : []),
          ...((shared ? sharedNets.data : networks.data) ?? []).map(network => ({ value: network.id, label: network.name }))]}/>}</Field>
      <Status query={shared ? sharedNets : networks}/></>}
      {net && (selected || shared) && <nav aria-label="Secciones de red">{[...new Set(sections.map(item => item.group))].map(group =>
        <div className="nav-group" key={group}><p className="eyebrow">{group}</p>
          {sections.filter(item => item.group === group && (item.id !== 'Compartir' || selected?.role === 'owner')).map(item => <Link key={item.id}
            aria-current={section.id === item.id ? 'page' : undefined}
            to={`/?org=${orgId}&net=${net}&view=${encodeURIComponent(item.id)}`}>
            {item.id === 'Observabilidad' ? 'Vista conjunta' : item.label}{item.id === 'Dispositivos' && pending > 0 && <StatusBadge tone="warn">
              <span aria-hidden="true">{pending}</span>
              <span className="sr-only">{` ${pending} solicitud${pending === 1 ? '' : 'es'} pendiente${pending === 1 ? '' : 's'}`}</span>
            </StatusBadge>}
          </Link>)}
        </div>)}</nav>}
      <footer><p className="muted">{session.data.user.display_name ?? session.data.user.email ?? 'Usuario autenticado'}</p>
        <p className="muted">{server.data?.control_plane ? `Control plane ${server.data.control_plane.version}` :
          'Este servidor aún no informa de su versión'}</p>
        <RunButton run={async () => { await api.POST('/auth/logout'); cache.clear(); window.location.assign('/'); }}>Cerrar sesión</RunButton>
      </footer>
    </aside>
    <main id="contenido">{invitation.token && <AcceptInvitation token={invitation.token} dismiss={invitation.clear}
      done={access => { invitation.clear(); setParams({ org: SHARED, net: access.network_id, view: sections[0].id }); }}/>}
      {net && (selected || shared) ? <Network key={net} net={net} section={section} network={selectedNetwork} devices={devices}
        organization={selected ?? sharedOrganization} memberships={session.data.memberships} sharedRole={sharedRole}/> : <>
      {selected && <Breadcrumbs organization={selected}/>}
      {shared ? <SharedNetworks choose={network => navigate(SHARED, network)}/> :
        <Organizations key={selected?.id} org={selected} choose={network => navigate(selected!.id, network)}/>}
    </>}</main>
  </div>;
}
// Cada vista fija el título de la pestaña (red · sección): con varias abiertas se distinguen, el historial y los
// marcadores dicen dónde estaba el usuario y un lector de pantalla anuncia el cambio. Al salir devuelve el anterior.
function useDocumentTitle(title: string) {
  useEffect(() => {
    const previous = document.title;
    document.title = title;
    return () => { document.title = previous; };
  }, [title]);
}
// La red y sus dispositivos los consulta quien muestra la insignia de pendientes (Dashboard): una sola petición por vista.
function Network({ net, section, network, devices, organization, memberships, sharedRole }: {
  net: string; section: typeof sections[number]; organization: Model<'Organization'>; memberships: Model<'Membership'>[];
  network: UseQueryResult<Model<'Network'>>; devices: UseQueryResult<Model<'Device'>[]>;
  sharedRole?: Model<'NewInvitation'>['role'];
}) {
  const cache = useQueryClient();
  const connected = useNetworkEvents(net);
  const now = useClock(5000);
  const routes = useQuery({ queryKey: ['network', net, 'routes'],
    queryFn: () => result(api.GET('/api/v1/networks/{net}/routes', { params: { path: { net } } })) });
  const role = memberships.find(membership => membership.org_id === network.data?.org_id)?.role ?? 'member';
  const Component = section.Component;
  useDocumentTitle(`${network.data?.name ?? 'Red'} · ${section.label} · Atenea One`);
  return <><Breadcrumbs organization={organization} network={{ id: net, name: network.data?.name ?? 'Red' }} section={section.label}/>
    <PageHeader title={`${network.data?.name ?? 'Red'} · ${section.label}`}
      description={network.data && ranges(network.data)}
      actions={<UpdatedIndicator updatedAt={devices.dataUpdatedAt}/>}/>
    <Status query={network}/>
    <p className={connected ? 'muted' : 'warning'} role="status">{connected ? 'Eventos en vivo conectados.' :
      'Desconectado: los datos pueden estar desactualizados. Sondeo REST de respaldo cada 30 s.'}</p>
    <p className="muted">Los informes son declaraciones autenticadas de los agentes, no verificaciones independientes.</p>
    <Component net={net} network={network} devices={devices} routes={routes} role={role} canEdit={role !== 'member'}
      enroll={role !== 'member' || sharedRole === 'enroller'}
      elapsed={secondsSince(devices.dataUpdatedAt, now)} refresh={() => cache.invalidateQueries({ queryKey: ['network', net] })}/>
  </>;
}
