import { readonly, shallowRef } from 'vue';
import { Channel as TauriChannel, convertFileSrc as tauriConvertFileSrc, invoke as tauriInvoke } from '@tauri-apps/api/core';
import { listen as tauriListen } from '@tauri-apps/api/event';
import { getCurrentWindow, UserAttentionType } from '@tauri-apps/api/window';

export const isDesktop = '__TAURI_INTERNALS__' in window;
const isRemote = !isDesktop && document.querySelector('meta[name="berth-remote"]') !== null;
export const hasBackend = isDesktop || isRemote;

export type BridgeChannel<T> = { onmessage: (message: T) => void };

type Frame = { ready?: true; id?: number; ok?: unknown; err?: string; channel?: number; message?: unknown };
type Pending = { resolve: (value: unknown) => void; reject: (reason: unknown) => void };

const WS_PATH = '/__berth/ws';
const AUTH_REJECTED = 4401;
const DEVICE_REVOKED = 4403;
const hostCode = (code: string) => `${String.fromCharCode(0x1e)}${JSON.stringify({ code, params: {} })}${String.fromCharCode(0x1f)}`;
type RemoteConnection = 'connecting' | 'connected' | 'offline' | 'authRejected' | 'deviceRevoked';
const connection = shallowRef<RemoteConnection | null>(null);
export const remoteConnection = readonly(connection);

class RemoteChannel<T> implements BridgeChannel<T> {
  constructor(
    readonly id: number,
    public onmessage: (message: T) => void,
  ) {}

  toJSON() {
    return { __channel: this.id };
  }
}

const channels = new Map<number, RemoteChannel<unknown>>();
const pending = new Map<number, Pending>();
type Subscription = { cmd: string; args: Record<string, unknown>; fileId?: Promise<number> };
const subscriptions = new Map<string, Subscription>();
const awaitingConnection: Array<{ resolve: (ws: WebSocket) => void; reject: (reason: unknown) => void }> = [];
let nextId = 1;
let socket: Promise<WebSocket> | null = null;
let retry: ReturnType<typeof setTimeout> | undefined;
let retryDelay = 1000;

function receive(frame: Frame, onReady: () => void) {
  if (frame.ready) return onReady();
  if (typeof frame.channel === 'number') {
    channels.get(frame.channel)?.onmessage(frame.message);
    return;
  }
  if (typeof frame.id !== 'number') return;
  const call = pending.get(frame.id);
  if (!call) return;
  pending.delete(frame.id);
  if (frame.err !== undefined) call.reject(frame.err);
  else call.resolve(frame.ok ?? null);
}

type Route = { kind: string; url: string; entry: string };

const ROUTES_PATH = '/__berth/routes';
const HEALTH_PATH = '__berth/health';
const STORAGE_KEY = 'berth.remote.routes';
const PROBE_TIMEOUT_MS = 3000;
const RECHECK_MS = 15000;

function stored(): Route[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '[]');
    return Array.isArray(parsed) ? (parsed as Route[]) : [];
  } catch {
    return [];
  }
}

async function fetchRoutes(): Promise<Route[]> {
  try {
    const response = await fetch(ROUTES_PATH, { credentials: 'same-origin', cache: 'no-store' });
    if (!response.ok) return stored();
    const routes = (await response.json()) as Route[];
    localStorage.setItem(STORAGE_KEY, JSON.stringify(routes));
    return routes;
  } catch {
    return stored();
  }
}

async function answers(route: Route): Promise<boolean> {
  try {
    await fetch(`${route.url}${HEALTH_PATH}`, { mode: 'no-cors', cache: 'no-store', signal: AbortSignal.timeout(PROBE_TIMEOUT_MS) });
    return true;
  } catch {
    return false;
  }
}

function isCurrent(route: Route): boolean {
  return new URL(route.url).origin === location.origin;
}

function watchRoutes() {
  let stopped = false;
  const check = async () => {
    for (const route of await fetchRoutes()) {
      if (stopped || isCurrent(route)) return;
      if (await answers(route)) {
        if (!stopped && !hasDraft()) location.assign(route.entry);
        return;
      }
    }
  };
  void check();
  const timer = setInterval(() => void check(), RECHECK_MS);
  return () => {
    stopped = true;
    clearInterval(timer);
  };
}

function hasDraft() {
  return Array.from(document.querySelectorAll('textarea')).some(field => field.value.length > 0)
    || !!document.querySelector('[data-testid="chat-pending-attachments"], [data-testid="chat-pending-send"]');
}

async function recoverRoute() {
  if (connection.value !== 'offline' || hasDraft()) return;
  for (const route of stored()) {
    if (!isCurrent(route) && await answers(route)) {
      if (connection.value === 'offline' && !hasDraft()) location.assign(route.entry);
      return;
    }
  }
}

function connect(): Promise<WebSocket> {
  clearTimeout(retry);
  connection.value = 'connecting';
  return new Promise((resolve, reject) => {
    const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
    const ws = new WebSocket(`${scheme}://${location.host}${WS_PATH}`);
    let stopRoutes: (() => void) | undefined;
    const timeout = setTimeout(() => ws.close(), 15000);
    ws.onmessage = (event: MessageEvent<string>) => {
      receive(JSON.parse(event.data) as Frame, () => {
        clearTimeout(timeout);
        retryDelay = 1000;
        connection.value = 'connected';
        stopRoutes = watchRoutes();
        for (const subscription of subscriptions.values()) {
          const { cmd, args } = subscription;
          const restored = send<number>(ws, cmd, args);
          if (cmd === 'fs_watch') subscription.fileId = restored;
          void restored.catch(() => undefined);
        }
        for (const ready of awaitingConnection.splice(0)) ready.resolve(ws);
        resolve(ws);
      });
    };
    ws.onclose = (event) => {
      clearTimeout(timeout);
      stopRoutes?.();
      socket = null;
      const state = event.code === AUTH_REJECTED ? 'authRejected' : event.code === DEVICE_REVOKED ? 'deviceRevoked' : 'offline';
      connection.value = state;
      const error = hostCode(state === 'offline' ? 'remoteConnectionClosed' : 'remoteConnectionRefused');
      for (const call of pending.values()) call.reject(error);
      pending.clear();
      if (!stopRoutes) reject(error);
      if (state !== 'offline' || !isRemote) {
        for (const ready of awaitingConnection.splice(0)) ready.reject(error);
        return;
      }
      if (!stopRoutes && navigator.onLine) void recoverRoute();
      retry = setTimeout(reconnectIfOffline, retryDelay);
      retryDelay = Math.min(15000, retryDelay * 2);
    };
  });
}

export function retryRemoteConnection(): void {
  if (!isRemote || socket) return;
  retryDelay = 1000;
  socket = connect();
  void socket.catch(() => undefined);
}

function reconnectIfOffline() {
  if (connection.value !== 'offline' || !navigator.onLine || socket) return;
  socket = connect();
  void socket.catch(() => undefined);
}

if (isRemote) {
  window.addEventListener('online', reconnectIfOffline);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') reconnectIfOffline();
  });
}

function send<T>(ws: WebSocket, cmd: string, args: Record<string, unknown>): Promise<T> {
  const id = nextId++;
  return new Promise<T>((resolve, reject) => {
    if (ws.readyState !== WebSocket.OPEN) return reject(hostCode('remoteConnectionClosed'));
    ws.send(JSON.stringify({ id, cmd, args }));
    pending.set(id, { resolve: resolve as (value: unknown) => void, reject });
  });
}

async function remoteInvoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  if (cmd === 'berth_detach') subscriptions.delete(attachmentKey(args));
  if (cmd === 'fs_unwatch') {
    const key = `file:${args.id}`;
    const watch = subscriptions.get(key);
    subscriptions.delete(key);
    if (watch?.fileId) args = { id: await watch.fileId };
  }
  const key = subscriptionKey(cmd, args);
  if (connection.value === 'authRejected' || connection.value === 'deviceRevoked') throw hostCode('remoteConnectionRefused');
  if (connection.value === null) socket = connect();
  const waitForConnection = () => new Promise<WebSocket>((resolve, reject) => awaitingConnection.push({ resolve, reject }));
  if (!key) {
    if (!socket) throw hostCode('remoteConnectionClosed');
    return send(await socket, cmd, args);
  }
  const ws = await (socket?.catch((error: unknown) => {
    if (error !== hostCode('remoteConnectionClosed') || !isRemote) throw error;
    return waitForConnection();
  }) ?? waitForConnection());
  const subscription: Subscription = { cmd, args };
  subscriptions.set(key, subscription);
  try {
    if (cmd === 'fs_watch' && args.onEvent instanceof RemoteChannel) {
      subscription.fileId = send<number>(ws, cmd, args);
      await subscription.fileId;
      return args.onEvent.id;
    }
    return await send(ws, cmd, args);
  } catch (error) {
    if (subscriptions.get(key) === subscription && (cmd === 'fs_watch' || ws.readyState === WebSocket.OPEN)) subscriptions.delete(key);
    throw error;
  }
}

function subscriptionKey(cmd: string, args: Record<string, unknown>) {
  if (!(args.onEvent instanceof RemoteChannel)) return;
  if (cmd === 'fs_watch') return `file:${args.onEvent.id}`;
  if (cmd === 'berth_attach') return attachmentKey(args);
  if (cmd === 'settings_watch') return `settings:${args.file}`;
  if (cmd === 'berth_watch' || cmd === 'connectors_watch' || cmd === 'agent_session_watch') return cmd;
}

function attachmentKey(args: Record<string, unknown>) {
  return `terminal:${JSON.stringify(args.session)}`;
}

export const convertFileSrc = (path: string, protocol: string): string => tauriConvertFileSrc(path, protocol);

export function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const call = isDesktop ? tauriInvoke<T>(cmd, args) : remoteInvoke(cmd, args);
  return call.then((value) => decodeHost(value) as T, (error: unknown) => Promise.reject(decodeHost(error)));
}

let decodeHost = (value: unknown): unknown => value;

export function setHostDecoder(next: (value: unknown) => unknown): void {
  decodeHost = next;
}

export function createChannel<T>(onMessage: (message: T) => void = () => undefined): BridgeChannel<T> {
  if (isDesktop) return new TauriChannel<T>(onMessage);
  const channel = new RemoteChannel<T>(nextId++, onMessage);
  channels.set(channel.id, channel as RemoteChannel<unknown>);
  return channel;
}

export function createHostChannel<T>(onMessage: (message: T) => void): BridgeChannel<T> {
  return createChannel<T>((message) => onMessage(decodeHost(message) as T));
}

export function closeChannel<T>(channel: BridgeChannel<T>) {
  channel.onmessage = () => undefined;
  if (channel instanceof RemoteChannel) channels.delete(channel.id);
}

export async function openUrl(url: string): Promise<void> {
  if (isDesktop) {
    try {
      await tauriInvoke<void>('plugin:opener|open_url', { url });
      return;
    } catch {
      window.open(url, '_blank', 'noopener');
      return;
    }
  }
  window.open(url, '_blank', 'noopener');
}

export type HostEvent<T> = { payload: T };

export async function listen<T>(event: string, handler: (event: HostEvent<T>) => void): Promise<() => void> {
  if (!isDesktop) return () => undefined;
  return tauriListen<T>(event, (received) => handler({ payload: decodeHost(received.payload) as T }));
}

export const hostWindow = {
  requestAttention: async (): Promise<void> => {
    if (isDesktop) await getCurrentWindow().requestUserAttention(UserAttentionType.Informational);
  },
  minimize: async (): Promise<void> => {
    if (isDesktop) await getCurrentWindow().minimize();
  },
  toggleMaximize: async (): Promise<void> => {
    if (isDesktop) await getCurrentWindow().toggleMaximize();
  },
  close: async (): Promise<void> => {
    if (isDesktop) await getCurrentWindow().close();
  },
  raise: async (): Promise<void> => {
    if (!isDesktop) return;
    const window = getCurrentWindow();
    await window.unminimize();
    await window.show();
    await window.setFocus();
  },
  isMaximized: async (): Promise<boolean> => (isDesktop ? getCurrentWindow().isMaximized() : false),
  onResized: async (handler: () => void): Promise<() => void> => (isDesktop ? getCurrentWindow().onResized(handler) : () => undefined),
  setBackground: async (rgb: [number, number, number]): Promise<void> => {
    if (isDesktop) await getCurrentWindow().setBackgroundColor(rgb);
  },
};

export function remoteFetch(path: string, init?: RequestInit): Promise<Response> {
  return fetch(path, { credentials: 'same-origin', ...init });
}
