// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { expect, it, vi } from 'vitest';
import { ApiError, createApi } from './index';
it('obtiene CSRF en memoria y envía cookies same-origin al escribir',async()=>{
 const seen:Request[]=[];const fetcher=vi.fn(async(request:Request)=>{seen.push(request);return request.url.endsWith('/session')?Response.json({csrf_token:'csrf-sintetico',user:{id:'u',email:null,display_name:null},memberships:[]}):Response.json({id:'org',name:'Organización'});});
 const client=createApi('http://localhost',fetcher as typeof fetch);await client.POST('/api/v1/orgs',{body:{name:'Organización'}});await client.POST('/api/v1/orgs',{body:{name:'Otra'}});
 expect(seen).toHaveLength(3);expect(seen[0].url).toContain('/session');expect(seen[1].headers.get('X-CSRF-Token')).toBe('csrf-sintetico');expect(seen[1].credentials).toBe('same-origin');
});
it('expone el error tipado y caducidad sin ocultar rechazo backend',async()=>{const client=createApi('http://localhost',vi.fn(async()=>Response.json({error:{code:'unauthorized',message:'Caducada'}},{status:401})));await expect(client.GET('/api/v1/session')).rejects.toMatchObject({status:401,detail:{error:{code:'unauthorized'}}});try{await client.GET('/api/v1/session');}catch(e){expect(e).toBeInstanceOf(ApiError);expect((e as Error).message).toContain('caducado');}});
it('traduce autorización y aislamiento sin filtrar recursos',async()=>{for(const status of [403,404]){const client=createApi('http://localhost',vi.fn(async()=>Response.json({error:{code:'denied',message:'Detalle'}},{status})));await expect(client.GET('/api/v1/session')).rejects.toMatchObject({status});}});
it('convierte en ApiError una respuesta de error que no es JSON del contrato',async()=>{
 for(const [status,body] of [[502,'<html>Bad Gateway</html>'],[413,''],[500,'{"mensaje":"otro formato"}'],[500,'"texto"'],[500,'null']] as const){
  const client=createApi('http://localhost',vi.fn(async()=>new Response(body,{status})));
  const error=await client.GET('/api/v1/session').then(()=>undefined,(cause:unknown)=>cause);
  expect(error).toBeInstanceOf(ApiError);
  expect(error).toMatchObject({status,detail:{error:{code:`http_${status}`}}});
  expect((error as Error).message).toContain(`HTTP ${status}`);
 }
 const caducada=createApi('http://localhost',vi.fn(async()=>new Response('<html>login</html>',{status:401})));
 await expect(caducada.GET('/api/v1/session')).rejects.toMatchObject({status:401,message:'Tu sesión ha caducado. Inicia sesión de nuevo.'});
});
it('si la sesión cambia, renueva el CSRF y repite una vez la escritura con su cuerpo',async()=>{
 let valid='csrf-uno';const writes:{csrf:string|null;body:string}[]=[];
 const fetcher=vi.fn(async(request:Request)=>{
  if(request.url.endsWith('/session'))return Response.json({csrf_token:valid,user:{id:'u',email:null,display_name:null},memberships:[]});
  const csrf=request.headers.get('X-CSRF-Token');writes.push({csrf,body:await request.text()});
  return csrf===valid?Response.json({id:'org',name:'Organización'}):Response.json({error:{code:'csrf',message:'CSRF'}},{status:403});
 });
 const client=createApi('http://localhost',fetcher as typeof fetch);
 await client.POST('/api/v1/orgs',{body:{name:'Primera'}});
 valid='csrf-dos';
 await expect(client.POST('/api/v1/orgs',{body:{name:'Segunda'}})).resolves.toMatchObject({data:{id:'org'}});
 expect(writes.map((w)=>w.csrf)).toEqual(['csrf-uno','csrf-uno','csrf-dos']);
 expect(writes[2].body).toBe(writes[1].body);expect(writes[2].body).toContain('Segunda');
 const sinReintento=createApi('http://localhost',vi.fn(async(request:Request)=>request.url.endsWith('/session')?Response.json({csrf_token:'viejo',user:{id:'u',email:null,display_name:null},memberships:[]}):Response.json({error:{code:'csrf',message:'CSRF'}},{status:403})) as typeof fetch);
 await expect(sinReintento.POST('/api/v1/orgs',{body:{name:'X'}})).rejects.toMatchObject({status:403});
});
it('un 403 que no es de CSRF no repite la escritura',async()=>{
 let writes=0;
 const client=createApi('http://localhost',vi.fn(async(request:Request)=>{if(request.url.endsWith('/session'))return Response.json({csrf_token:'c',user:{id:'u',email:null,display_name:null},memberships:[]});writes++;return Response.json({error:{code:'forbidden',message:'No'}},{status:403});}) as typeof fetch);
 await expect(client.POST('/api/v1/orgs',{body:{name:'X'}})).rejects.toMatchObject({status:403});
 expect(writes).toBe(1);
});
it('traduce el fallo de red de fetch a un texto en español',async()=>{
 const client=createApi('http://localhost',vi.fn(async()=>{throw new TypeError('Failed to fetch');}) as typeof fetch);
 await expect(client.GET('/api/v1/session')).rejects.toThrow('No se pudo conectar con el servidor');
});
