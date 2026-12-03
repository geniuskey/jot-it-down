import { contextBridge, ipcRenderer, type IpcRendererEvent } from 'electron';

// 화면에 내보내는 최소한의 통로. 응답은 { ok, value | error } 그대로 넘기고 화면 쪽에서 푼다.
function subscribe(channel: string, cb: (payload: unknown) => void) {
  const listener = (_e: IpcRendererEvent, payload: unknown) => cb(payload);
  ipcRenderer.on(channel, listener);
  return () => {
    ipcRenderer.removeListener(channel, listener);
  };
}

contextBridge.exposeInMainWorld('jot', {
  rpc: (method: string, args: unknown) => ipcRenderer.invoke('rpc', method, args ?? {}),
  shell: (action: string, args: unknown) => ipcRenderer.invoke('shell', action, args ?? {}),
  onEvent: (cb: (payload: unknown) => void) => subscribe('core-event', cb),
  onSignal: (cb: (payload: unknown) => void) => subscribe('window-signal', cb),
});
