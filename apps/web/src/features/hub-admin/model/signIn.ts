import { computed, shallowRef, type ComputedRef } from 'vue';
import { invoke, isDesktop } from '../../../bridge';
import { describeError, hubProviders, signInHub, signOutHub, type HubProvider, type HubView } from '../../../entities/session';

type Caught = { url: string; code: string; code_verifier: string; redirect_uri: string };
type Held = { member: string; provider: string };

const STORE_KEY = 'berth.hubSignIn';

function readHeld(): Held | null {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(STORE_KEY) ?? 'null');
    if (typeof value !== 'object' || value === null) return null;
    const record = value as Record<string, unknown>;
    return typeof record.member === 'string' && typeof record.provider === 'string' ? { member: record.member, provider: record.provider } : null;
  } catch {
    return null;
  }
}

function writeHeld(next: Held | null) {
  held.value = next;
  if (next) localStorage.setItem(STORE_KEY, JSON.stringify(next));
  else localStorage.removeItem(STORE_KEY);
}

function memberOf(view: HubView): string | null {
  if (view.state === 'joined') return view.me.id;
  if (view.state === 'pending') return view.member;
  return null;
}

const held = shallowRef<Held | null>(readHeld());

export function useHubSignIn(member: ComputedRef<string | null>) {
  const address = shallowRef<string | null>(null);
  const providers = shallowRef<HubProvider[]>([]);
  const listError = shallowRef<string | null>(null);
  const waiting = shallowRef<HubProvider | null>(null);
  const signingOut = shallowRef(false);
  const error = shallowRef<string | null>(null);
  let cancelled = false;

  async function load() {
    listError.value = null;
    try {
      if (isDesktop) {
        address.value = await invoke<string | null>('hub_address');
        if (address.value === null) {
          providers.value = [];
          return;
        }
      }
      providers.value = await hubProviders(address.value);
    } catch (failure) {
      providers.value = [];
      if (isDesktop) listError.value = describeError(failure);
    }
  }

  async function signIn(provider: HubProvider, link: boolean) {
    if (waiting.value || !isDesktop) return;
    waiting.value = provider;
    error.value = null;
    cancelled = false;
    try {
      const caught = await invoke<Caught>('hub_sign_in', { provider: provider.id });
      const view = await signInHub({ ...caught, link });
      const who = memberOf(view);
      writeHeld(who ? { member: who, provider: provider.name } : null);
    } catch (failure) {
      if (!cancelled) error.value = describeError(failure);
    } finally {
      waiting.value = null;
    }
  }

  async function cancel() {
    cancelled = true;
    await invoke('hub_sign_in_cancel').catch(() => undefined);
  }

  async function signOut() {
    if (signingOut.value) return;
    signingOut.value = true;
    error.value = null;
    try {
      await signOutHub();
      writeHeld(null);
    } catch (failure) {
      error.value = describeError(failure);
    } finally {
      signingOut.value = false;
    }
  }

  const signedInWith = computed(() => {
    const record = held.value;
    return record && record.member === member.value ? record.provider : null;
  });

  return { providers, listError, waiting, signingOut, error, signedInWith, load, signIn, cancel, signOut };
}
