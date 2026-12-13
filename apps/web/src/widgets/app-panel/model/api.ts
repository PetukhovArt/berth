import { BerthCallError, call } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';

export type ListedApp = { app_ref: string; scope: string; name: string; title: string | null; permissions: string[]; error: string | null };

export type OpenedApp = { app_ref: string; scope: string; name: string; manifest: { title: string; permissions?: string[] }; html: string; fell_back: string | null; behind: boolean };

async function hubJson<T>(request: Parameters<typeof call>[0]): Promise<T> {
  const reply = await call(request);
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return JSON.parse(reply.Hub.json) as T;
}

export const listApps = (workspace: string | null) => hubJson<ListedApp[]>({ ListApps: { workspace } });

export const readApp = (name: string, workspace: string | null) => hubJson<OpenedApp>({ ReadApp: { name, workspace } });

export const appCall = (appRef: string, tool: string, args: unknown) => hubJson<unknown>({ AppCall: { app_ref: appRef, tool, args_json: JSON.stringify(args ?? {}) } });

export type AppChanged = { up_to_date?: boolean; conflicts?: string };

export const changeApp = (change: { fork: { name: string } } | { rebase: { name: string } } | { delete: { scope: string; name: string } }) => hubJson<AppChanged>({ ChangeApp: { change_json: JSON.stringify(change), agent: null } });
