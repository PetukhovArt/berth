import type { ProfileQuotaConfig } from '../../../shared/api/providers';

export const emptyQuotaConfig: ProfileQuotaConfig = { source: 'none', url: '' };

export function normalizeQuotaOrigin(raw: string): string | undefined {
  try {
    const url = new URL(raw.trim());
    if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password || url.search || url.hash || url.pathname !== '/') return;
    return url.origin;
  } catch { return; }
}
