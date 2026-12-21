import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { build } from 'vite';
import vue from '@vitejs/plugin-vue';
import { execSync } from 'node:child_process';

execSync('pnpm --filter @ui/tokens build', { stdio: 'ignore' });

const read = path => readFileSync(path, 'utf8');
const root = 'apps/web/src/';
const files = readdirSync(root, { recursive: true }).map(p => p.replaceAll('\\', '/'))
  .filter(p => p.endsWith('.vue')).sort().map(p => ({ path: root + p, layer: p.split('/')[0],
    name: p.split('/').pop().slice(0, -4), source: read(root + p) }));
const kit = 'packages/ui-kit/src/';
const controls = [...read(kit + 'index.ts').matchAll(/^export .*?\b(V[A-Z]\w+|vTooltip)\b.*?(?:from '([^']+)')?;$/gm)]
  .map(([line, name, from]) => ({ name, layer: 'kit', path: from?.startsWith('./')
    ? kit + from.slice(2) + (from.endsWith('.vue') ? '' : '.ts') : kit + 'index.ts', line }));
const layouts = new Set(['SidePane', 'BackBar', 'ConnectorPage', 'DockArea', 'PhoneHeader', 'MobileNav', 'TitleBar', 'InspectorSection', 'SessionViews']);
const level = (layer, name) => layouts.has(name) ? 'Layouts' : layer === 'kit' ? 'Primitives'
  : layer === 'shared' || layer === 'entities' ? 'Composite' : layer === 'pages' || layer === 'app' ? 'Screens' : 'Widgets';
const block = (source, re) => {
  const match = source?.match(re);
  return match ? { text: match[1], start: source.slice(0, match.index + match[0].indexOf(match[1])).split('\n').length } : null;
};
const catalog = [...controls, ...files].map(({ path, name, layer, line, source }) => {
  const pattern = new RegExp(name === 'vTooltip' ? 'v-tooltip\\b' : '<' + name + '\\b');
  const uses = files.filter(f => pattern.test(f.source)).map(f => f.path.slice(root.length));
  const template = line ?? source.match(/<template>([\s\S]*)<\/template>/)?.[1].trim();
  const children = [...new Set(Array.from(template?.matchAll(/<([A-Z]\w*)\b/g) ?? [], m => m[1]))]
    .filter(tag => [...files, ...controls].some(c => c.name === tag));
  const start = template && source ? source.slice(0, source.indexOf(template)).split('\n').length : 1;
  const style = block(source, /<style[^>]*>([\s\S]*?)<\/style>/);
  const script = block(source, /<script[^>]*>([\s\S]*?)<\/script>/);
  return { path, name, layer, level: level(layer, name), uses, template, children, start,
    style: style?.text, styleStart: style?.start, script: script?.text, scriptStart: script?.start };
});
const tokenCss = read('packages/ui-tokens/generated/light.css');
const tokens = [...new Set(Array.from(tokenCss.matchAll(/(--vr-[\w-]+)\s*:/g), m => m[1]))];
const usage = Object.fromEntries(tokens.map(token => [token,
  files.reduce((sum, f) => sum + (f.source.split('var(' + token + ')').length - 1), 0)]));
const iconSizes = {};
for (const f of files) for (const m of f.source.matchAll(/:size="(\d+)"/g)) iconSizes[m[1]] = (iconSizes[m[1]] ?? 0) + 1;
const { output } = await build({
  root: 'apps/web', configFile: false,
  plugins: [vue(), {
    name: 'catalog',
    resolveId(id, importer) {
      if (id === 'virtual:catalog') return '\0catalog';
      if (id === '../model/section' && importer?.includes('MobileNav.vue')) return '\0phone-demo';
    },
    load(id) {
      if (id === '\0catalog') return 'export default ' + JSON.stringify(catalog)
        + ';export const tokens=' + JSON.stringify({ names: tokens, usage, iconSizes });
      if (id === '\0phone-demo') return "import {ref} from 'vue'; export const phoneSection=ref('inbox'); export const openPhoneSection=value=>phoneSection.value=value";
    },
  }],
  build: { write: false, assetsInlineLimit: 10000000, cssCodeSplit: false, modulePreload: false,
    rollupOptions: { input: 'apps/web/gallery/main.js', output: { format: 'es', codeSplitting: false } } },
}).then(result => Array.isArray(result) ? result[0] : result);
const icon = 'data:image/svg+xml;base64,' + Buffer.from(read('apps/web/public/favicon.svg')).toString('base64');
const js = output.find(f => f.type === 'chunk').code.replaceAll('/favicon.svg', icon).replace(/<\/script/gi, '<\\/script');
const css = output.find(f => f.fileName.endsWith('.css')).source;
writeFileSync('berth-ui.html', read('apps/web/gallery/shell.html').replace('STYLES', () => css).replace('BUNDLE', () => js));
console.log(catalog.length, 'entries', controls.map(e => e.name).join(' '));
