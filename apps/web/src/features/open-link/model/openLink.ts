import { openUrl } from '../../../shared/api/connectors/api';
import { canOpenExternal, fsOpenExternal } from '../../../shared/api/fs';
import { useSettings } from '../../../shared/config/settings/store';
import { berthViewable } from '../../../shared/lib/markdownFiles';
import { useSessionDock } from '../../../entities/session';
import type { LinkTarget } from './parseLinkHref';

const WINDOWS_DRIVE = /^[a-z]:[/\\]/i;

type OpenLinkOptions = { from?: string; prefer?: 'berth' | 'system' };

export function cleanLinkText(target: LinkTarget): string {
  if (target.kind === 'web') return target.url;
  const path = WINDOWS_DRIVE.test(target.path) ? target.path.replace(/\//g, '\\') : target.path;
  const position = target.line === undefined ? '' : `:${target.line}${target.column === undefined ? '' : `:${target.column}`}`;
  return `${path}${position}`;
}

function opensInBerth(target: Extract<LinkTarget, { kind: 'local' }>, prefer?: OpenLinkOptions['prefer']): boolean {
  if (!berthViewable(target.path)) return false;
  if (prefer === 'berth' || !canOpenExternal) return true;
  return prefer !== 'system' && useSettings().values.value['app.openLinks'] === 'berth';
}

export async function openLink(target: LinkTarget, options: OpenLinkOptions = {}): Promise<void> {
  if (target.kind === 'web') {
    await openUrl(target.url);
    return;
  }
  if (opensInBerth(target, options.prefer)) {
    useSessionDock().openFile(target.path, { hash: target.hash, from: options.from });
    return;
  }
  await fsOpenExternal(target.path, target.line, target.column);
}
