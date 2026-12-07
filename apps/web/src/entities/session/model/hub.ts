import { computed, getCurrentScope, onScopeDispose, shallowRef, type ComputedRef } from 'vue';
import CATALOG from '../../../../../../crates/berth-hub/permissions.json';
import { t } from '../../../shared/lib/i18n/i18n';
import { BerthCallError, call, describeError, onHubChanged } from './berth';

type Permission = keyof typeof CATALOG;

type RoleRef = { id: string; name: string };
type HubMe = { id: string; name: string; role: RoleRef; permissions: string[] };
export type HubRole = { id: string; name: string; builtin: boolean; permissions: string[]; members: number };
type HubMemberStatus = 'pending' | 'approved' | 'revoked' | 'unknown';
type HubIdentity = { issuer: string; subject: string; provider: string; email?: string | null; name?: string | null; linked_at: number; last_seen: number };
export type HubMemberSession = { id: string; label: string; issuer: string; created_at: number; last_used: number; expires_at: number };
export type HubMember = { id: string; name: string; status: HubMemberStatus; role: string | null; identities?: HubIdentity[]; sessions?: HubMemberSession[] };
export type HubAuditEntry = { seq: number; at: number; actor: string; actor_name: string; action: string; target: string; detail: unknown };
export type HubAdmin = { catalog: string[]; roles: HubRole[]; members: HubMember[]; audit: HubAuditEntry[] };
type HubPeer = { protocol: number; version: string };
export type HubIncompatible = { ours: HubPeer; hub: HubPeer; update: 'berth' | 'hub' };
export type HubView =
  | { state: 'off' }
  | { state: 'local' }
  | { state: 'legacy' }
  | ({ state: 'incompatible' } & HubIncompatible)
  | { state: 'pending'; member: string }
  | { state: 'joined'; me: HubMe; admin: HubAdmin | null };
export type HubProvider = { id: string; name: string; insecure_http?: boolean };
export type HubSignIn = { url: string; code: string; code_verifier: string; redirect_uri: string; link: boolean };

export type HubChange =
  | { SaveRole: { id: string | null; name: string; permissions: string[] } }
  | { DeleteRole: { id: string } }
  | { SetRole: { member: string; role: string } }
  | { Revoke: { member: string } }
  | { RevokeSession: { session: string } };

type Verdict = { ok: true } | { ok: false; reason: string };
type HubState = 'loading' | 'off' | 'local' | 'legacy' | 'incompatible' | 'pending' | 'unreachable' | 'member' | 'admin';

const view = shallowRef<HubView | null>(null);
const failure = shallowRef<string | null>(null);
const refreshing = shallowRef(false);
let generation = 0;

function isPeer(value: unknown): value is HubPeer {
  if (typeof value !== 'object' || value === null) return false;
  const peer = value as Record<string, unknown>;
  return typeof peer.protocol === 'number' && typeof peer.version === 'string';
}

function parseView(json: string): HubView {
  const value: unknown = JSON.parse(json);
  const record = typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : {};
  const known =
    record.state === 'off' ||
    record.state === 'local' ||
    record.state === 'legacy' ||
    (record.state === 'incompatible' && isPeer(record.ours) && isPeer(record.hub) && (record.update === 'berth' || record.update === 'hub')) ||
    (record.state === 'pending' && typeof record.member === 'string') ||
    (record.state === 'joined' && typeof record.me === 'object' && record.me !== null);
  if (!known) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: json }));
  return value as HubView;
}

function unwrap(reply: Awaited<ReturnType<typeof call>>): HubView {
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return parseView(reply.Hub.json);
}

export async function refreshHub(): Promise<void> {
  const mine = ++generation;
  refreshing.value = true;
  try {
    const next = unwrap(await call({ GetHub: {} }));
    if (mine !== generation) return;
    view.value = next;
    failure.value = null;
  } catch (error) {
    if (mine === generation) failure.value = describeError(error);
  } finally {
    if (mine === generation) refreshing.value = false;
  }
}

async function settle(request: Parameters<typeof call>[0]): Promise<HubView> {
  const next = unwrap(await call(request));
  generation++;
  refreshing.value = false;
  view.value = next;
  failure.value = null;
  return next;
}

export async function changeHub(change: HubChange): Promise<void> {
  await settle({ ChangeHub: { change: JSON.stringify(change) } });
}

export function signInHub(signIn: HubSignIn): Promise<HubView> {
  return settle({ SignInHub: signIn });
}

export function signOutHub(): Promise<HubView> {
  return settle({ SignOutHub: {} });
}

export async function hubProviders(url: string | null): Promise<HubProvider[]> {
  const reply = await call({ GetHubProviders: { url } });
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  const value: unknown = JSON.parse(reply.Hub.json);
  if (!Array.isArray(value)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: reply.Hub.json }));
  return value.filter((item): item is HubProvider => typeof item === 'object' && item !== null && typeof item.id === 'string' && typeof item.name === 'string');
}

let users = 0;
let stopListening: (() => void) | null = null;

function release() {
  users--;
  if (users > 0) return;
  stopListening?.();
  stopListening = null;
}

function retain() {
  if (users++ === 0) {
    stopListening = onHubChanged(() => void refreshHub());
    void refreshHub();
  }
  if (getCurrentScope()) onScopeDispose(release);
}

const isKnown = (key: string): key is Permission => Object.hasOwn(CATALOG, key);

export function permissionLabel(key: string): string {
  return isKnown(key) ? t(`hub.permission.${key}`) : key;
}

export function permissionHint(key: string): string {
  return isKnown(key) ? t(`hub.permissionHint.${key}`) : '';
}

const joined = (value: HubView | null) => (value?.state === 'joined' ? value : null);

function verdict(value: HubView | null, permission: Permission): Verdict {
  const me = joined(value)?.me;
  if (!me || me.permissions.includes(permission)) return { ok: true };
  return { ok: false, reason: t('hub.refused', { role: me.role.name, permission: permissionLabel(permission) }) };
}

export function useMay(permission: Permission): ComputedRef<Verdict> {
  retain();
  return computed(() => verdict(view.value, permission));
}

export function useHubAdmin() {
  retain();
  return {
    me: computed(() => joined(view.value)?.me ?? null),
    admin: computed(() => joined(view.value)?.admin ?? null),
    pending: computed(() => (view.value?.state === 'pending' ? view.value.member : null)),
    incompatible: computed<HubIncompatible | null>(() => (view.value?.state === 'incompatible' ? view.value : null)),
    state: computed<HubState>(() => {
      if (failure.value !== null) return 'unreachable';
      const value = view.value;
      if (value === null) return 'loading';
      if (value.state === 'joined') return value.admin ? 'admin' : 'member';
      return value.state;
    }),
    failure,
    refreshing,
  };
}
