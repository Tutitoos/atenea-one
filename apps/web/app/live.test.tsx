// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import { act, renderHook } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, expect, it, vi } from 'vitest';
import { reconnectDelay, useNetworkEvents } from './live';
class Socket {
 static all:Socket[]=[];onopen:(()=>void)|null=null;onmessage:((e:{data:string})=>void)|null=null;onclose:(()=>void)|null=null;onerror:(()=>void)|null=null;
 constructor(){Socket.all.push(this);}close(){this.onclose?.();}
}
afterEach(()=>{vi.useRealTimers();vi.unstubAllGlobals();Socket.all=[];});
it('reconecta con retroceso exponencial y jitter, invalida por ámbito y agrupado, y limpia timers',()=>{
 vi.useFakeTimers();vi.stubGlobal('WebSocket',Socket);vi.spyOn(Math,'random').mockReturnValue(0.5);
 const cache=new QueryClient();const invalidate=vi.spyOn(cache,'invalidateQueries');const wrapper=({children}:{children:React.ReactNode})=><QueryClientProvider client={cache}>{children}</QueryClientProvider>;
 const {result,unmount}=renderHook(()=>useNetworkEvents('red'),{wrapper});expect(result.current).toBe(false);
 act(()=>Socket.all[0].onopen?.());expect(result.current).toBe(true);
 act(()=>vi.advanceTimersByTime(500));expect(invalidate).toHaveBeenCalledTimes(1);expect(invalidate).toHaveBeenLastCalledWith({queryKey:['network','red']});
 // Los informes de agentes (`devices`) llegan sin parar: una sola recarga cada 10 s, solo de dispositivos.
 for(let i=0;i<5;i++)act(()=>Socket.all[0].onmessage?.({data:`{"type":"changed","scope":"devices","seq":${i+2}}`}));
 act(()=>vi.advanceTimersByTime(9_999));expect(invalidate).toHaveBeenCalledTimes(1);
 act(()=>vi.advanceTimersByTime(1));expect(invalidate).toHaveBeenCalledTimes(2);expect(invalidate).toHaveBeenLastCalledWith({queryKey:['network','red','devices']});
 // Un cambio hecho por una persona adelanta la recarga pendiente y solo toca su parte.
 act(()=>Socket.all[0].onmessage?.({data:'{"type":"changed","scope":"devices","seq":9}'}));
 act(()=>Socket.all[0].onmessage?.({data:'{"type":"changed","scope":"routes","seq":10}'}));
 act(()=>vi.advanceTimersByTime(500));
 expect(invalidate).toHaveBeenCalledTimes(4);expect(invalidate).toHaveBeenCalledWith({queryKey:['network','red','routes']});
 act(()=>Socket.all[0].close());expect(result.current).toBe(false);act(()=>vi.advanceTimersByTime(999));expect(Socket.all).toHaveLength(1);act(()=>vi.advanceTimersByTime(1));expect(Socket.all).toHaveLength(2);
 act(()=>Socket.all[1].close());act(()=>vi.advanceTimersByTime(1999));expect(Socket.all).toHaveLength(2);act(()=>vi.advanceTimersByTime(1));expect(Socket.all).toHaveLength(3);
 unmount();act(()=>vi.advanceTimersByTime(60_000));expect(Socket.all).toHaveLength(3);vi.restoreAllMocks();
});
it('un cambio de ámbito network también recarga las listas de redes de las organizaciones',()=>{
 vi.useFakeTimers();vi.stubGlobal('WebSocket',Socket);
 const cache=new QueryClient();const invalidate=vi.spyOn(cache,'invalidateQueries');const wrapper=({children}:{children:React.ReactNode})=><QueryClientProvider client={cache}>{children}</QueryClientProvider>;
 renderHook(()=>useNetworkEvents('red'),{wrapper});
 act(()=>Socket.all[0].onopen?.());act(()=>vi.advanceTimersByTime(500));invalidate.mockClear();
 act(()=>Socket.all[0].onmessage?.({data:'{"type":"changed","scope":"network","seq":2}'}));act(()=>vi.advanceTimersByTime(500));
 const predicate=invalidate.mock.calls.find(([filters])=>filters?.queryKey?.[0]==='org')?.[0]?.predicate;
 expect(predicate).toBeDefined();
 expect(predicate?.({queryKey:['org','o1','networks']} as never)).toBe(true);
 expect(predicate?.({queryKey:['org','o1','members']} as never)).toBe(false);
 expect(invalidate).toHaveBeenCalledWith({queryKey:['network','red','detail']});
});
it('acota el retraso y varía el jitter',()=>{expect(reconnectDelay(0,0)).toBe(750);expect(reconnectDelay(0,1)).toBe(1250);expect(reconnectDelay(50,0.5)).toBe(30_000);});
