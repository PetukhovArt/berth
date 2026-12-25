import { canOpenExternal } from '../../../shared/api/fs';
import { berthViewable } from '../../../shared/lib/markdownFiles';
import type { MenuLink } from './types';

export type LinkActionKey = 'copy' | 'berth' | 'browser' | 'editor' | 'system';

const HTML_FILE = /\.html?$/i;
const TEXT_NAMES = new Set(['dockerfile', 'makefile']);
const TEXT_EXTENSIONS = new Set([
  'md', 'markdown', 'mdx', 'mmd', 'mermaid', 'txt', 'log', 'json', 'jsonc', 'yaml', 'yml', 'toml', 'ini', 'cfg', 'conf', 'env', 'csv', 'tsv', 'xml',
  'ts', 'tsx', 'js', 'jsx', 'mjs', 'cjs', 'vue', 'svelte', 'css', 'scss', 'less', 'rs', 'go', 'py', 'rb', 'java', 'kt', 'c', 'h', 'cpp', 'hpp', 'cs',
  'sql', 'graphql', 'proto', 'gradle', 'lock', 'gitignore',
]);

function isTextFile(path: string): boolean {
  const name = path.slice(Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')) + 1).toLowerCase();
  const dot = name.lastIndexOf('.');
  if (dot > 0) return TEXT_EXTENSIONS.has(name.slice(dot + 1));
  const bare = name.replace(/^\./, '');
  return TEXT_NAMES.has(bare) || TEXT_EXTENSIONS.has(bare);
}

function externalAction(target: MenuLink): LinkActionKey {
  if (target.kind === 'web' || HTML_FILE.test(target.path)) return 'browser';
  return isTextFile(target.path) ? 'editor' : 'system';
}

export function linkActionKeys(target: MenuLink, desktop = canOpenExternal): LinkActionKey[] {
  const keys: LinkActionKey[] = ['copy'];
  if (target.kind === 'local' && berthViewable(target.path)) keys.push('berth');
  if (desktop) keys.push(externalAction(target));
  return keys;
}
