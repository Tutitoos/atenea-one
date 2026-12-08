// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import createClient from 'openapi-fetch';
import type { paths, components } from './schema.js';
export type { paths, components } from './schema.js';
export type Model<K extends keyof components['schemas']> = components['schemas'][K];
export class ApiError extends Error {
  constructor(public status: number, public detail: Model<'Error'>) {
    super(status === 401 ? 'Tu sesión ha caducado. Inicia sesión de nuevo.' : status === 403 ? 'No tienes permiso para esta acción.' : status === 404 ? 'El recurso no existe o no tienes acceso.' : detail.error.message);
  }
}
function isErrorBody(body: unknown): body is Model<'Error'> {
  const error = (body as { error?: { code?: unknown; message?: unknown } } | null)?.error;
  return typeof error?.code === 'string' && typeof error.message === 'string';
}
async function errorBody(response: Response): Promise<Model<'Error'> | undefined> {
  const body: unknown = await response.clone().json().catch(() => undefined);
  return isErrorBody(body) ? body : undefined;
}
export function createApi(baseUrl = '', rawFetcher: typeof fetch = fetch) {
  // `fetch` rechaza con un TypeError («Failed to fetch», «NetworkError…») cuando no hay red o el servidor no contesta:
  // se traduce a un texto que el usuario entienda. Un aborto deliberado (DOMException) pasa tal cual.
  const fetcher: typeof fetch = async (...args) => {
    try { return await rawFetcher(...args); }
    catch (error) {
      if (error instanceof TypeError) throw new Error('No se pudo conectar con el servidor. Comprueba tu conexión e inténtalo de nuevo.', { cause: error });
      throw error;
    }
  };
  let csrf: string | undefined;
  // Copia de cada escritura, para repetirla una vez si el servidor rechaza un CSRF que ya no vale.
  const retries = new WeakMap<Request, Request>();
  const client = createClient<paths>({ baseUrl, credentials: 'same-origin', fetch: fetcher });
  client.use({
    async onRequest({ request }) {
      if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method)) {
        if (!csrf) {
          const { data } = await client.GET('/api/v1/session');
          csrf = data?.csrf_token;
        }
        if (!csrf) throw new Error('No se pudo obtener la sesión.');
        request.headers.set('X-CSRF-Token', csrf);
        retries.set(request, request.clone());
      }
      return request;
    },
    async onResponse({ request, response: first, schemaPath }) {
      let response = first;
      if (response.status === 403 && retries.has(request) && (await errorBody(response))?.error.code === 'csrf') {
        // El CSRF se deriva de la cookie de sesión: si esta cambió (otra pestaña, otro inicio de sesión), el valor
        // guardado ya no vale. El servidor lo rechaza antes de ejecutar nada, así que repetir la escritura es seguro.
        csrf = undefined;
        const { data } = await client.GET('/api/v1/session');
        const retry = retries.get(request);
        if (data?.csrf_token && retry) {
          retry.headers.set('X-CSRF-Token', data.csrf_token);
          response = await fetcher(retry);
        }
      }
      retries.delete(request);
      if (response.status === 401) csrf = undefined;
      if (!response.ok) {
        // Un proxy o un corte puede responder con HTML o texto (502, 413...): sin cuerpo de error del contrato se
        // sintetiza uno, en vez de dejar escapar el SyntaxError de `.json()`.
        const detail = (await errorBody(response)) ?? {
          error: { code: `http_${response.status}`, message: `El servidor respondió con un error inesperado (HTTP ${response.status}).` },
        };
        throw new ApiError(response.status, detail);
      }
      if (schemaPath === '/api/v1/session') {
        const session = await response.clone().json() as Model<'Session'>;
        csrf = session.csrf_token;
      }
      return response;
    },
  });
  return client;
}
export const api = createApi();
export async function result<T>(request: Promise<{ data?: T }>): Promise<T> {
  const { data } = await request;
  if (data === undefined) throw new Error('Respuesta vacía inesperada.');
  return data;
}
