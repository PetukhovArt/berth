const CSP = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; frame-src about:";

const RELAY = `
const inner = document.createElement('iframe');
inner.setAttribute('sandbox', 'allow-scripts');
inner.srcdoc = APP_HTML;
addEventListener('message', (event) => {
  if (event.source === parent) inner.contentWindow?.postMessage(event.data, '*');
  else if (event.source === inner.contentWindow) parent.postMessage(event.data, '*');
});
document.body.append(inner);
`;

export function wrapperDoc(html: string): string {
  const app = JSON.stringify(html).replace(/</g, '\\u003c');
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${CSP}"><style>html,body,iframe{margin:0;width:100%;height:100%;border:0;display:block}</style></head><body><script>const APP_HTML = ${app};${RELAY}</script></body></html>`;
}

export type RpcMessage = { jsonrpc: '2.0'; id?: number | string; method?: string; params?: Record<string, unknown> };

export function rpcMessage(data: unknown): RpcMessage | null {
  if (typeof data !== 'object' || data === null) return null;
  const message = data as RpcMessage;
  return message.jsonrpc === '2.0' && typeof message.method === 'string' ? message : null;
}

export function webLink(url: unknown): string | null {
  if (typeof url !== 'string') return null;
  try {
    const parsed = new URL(url);
    return parsed.protocol === 'http:' || parsed.protocol === 'https:' ? parsed.href : null;
  } catch {
    return null;
  }
}
