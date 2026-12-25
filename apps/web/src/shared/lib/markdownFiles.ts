import { fsListMarkdown } from '../api/fs';

export type MarkdownEntry = { path: string; rel: string; name: string };

export const FILE_PANEL_PREFIX = 'file:';
export const HTML_PANEL_PREFIX = 'html:';

export function normalizePath(path: string): string {
  return path.replace(/\\/g, '/');
}

export function berthViewable(path: string): 'markdown' | 'html' | null {
  if (/\.(?:md|markdown|mdx|mmd|mermaid)$/i.test(path)) return 'markdown';
  if (/\.(?:html|htm)$/i.test(path)) return 'html';
  return null;
}

export function filePanelId(path: string): string {
  return `${FILE_PANEL_PREFIX}${normalizePath(path)}`;
}

export function htmlPanelId(path: string): string {
  return `${HTML_PANEL_PREFIX}${normalizePath(path)}`;
}

export function isMarkdownPanel(id: string): boolean {
  return id.startsWith(FILE_PANEL_PREFIX);
}

export function isHtmlPanel(id: string): boolean {
  return id.startsWith(HTML_PANEL_PREFIX);
}

export function isFilePanel(id: string): boolean {
  return isMarkdownPanel(id) || isHtmlPanel(id);
}

export function filePanelPath(id: string): string {
  return isHtmlPanel(id) ? id.slice(HTML_PANEL_PREFIX.length) : id.slice(FILE_PANEL_PREFIX.length);
}

export function fileNameOf(path: string): string {
  return normalizePath(path).split('/').pop() ?? path;
}

export async function listWorktreeMarkdown(root: string): Promise<MarkdownEntry[]> {
  const base = normalizePath(root).replace(/\/+$/, '');
  const paths = await fsListMarkdown(root);
  return paths.map((path) => {
    const rel = path.startsWith(`${base}/`) ? path.slice(base.length + 1) : path;
    return { path, rel, name: fileNameOf(path) };
  });
}
