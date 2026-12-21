import { exec, execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { delimiter, isAbsolute, join, relative, resolve } from 'node:path';
import { promisify } from 'node:util';
import ts from 'typescript';

const git = (...args) => execFileSync('git', args, { encoding: 'utf8', maxBuffer: 1 << 26 });
const lines = (text) => text.split(/\r?\n/).filter(Boolean);
const root = git('rev-parse', '--show-toplevel').trim();
const RULES_ONLY = '--rules';
const rulesOnly = process.argv.includes(RULES_ONLY);
const args = process.argv
  .slice(2)
  .filter((arg) => arg !== RULES_ONLY)
  .map((file) => relative(root, resolve(file)).replaceAll('\\', '/'))
  .filter((file) => !file.startsWith('../') && !isAbsolute(file));
process.chdir(root);
process.env.PATH = [join(root, 'node_modules', '.bin'), join(homedir(), '.cargo', 'bin'), process.env.PATH].join(delimiter);

const inApps = (file) => /^(apps|packages|docker)\//.test(file) || file === 'scripts/checks.mjs';
const staged = args.length === 0;
const files = (staged ? lines(git('diff', '--cached', '--name-only', '--diff-filter=ACMR')) : args.filter((file) => existsSync(file))).filter(inApps);
if (files.length === 0) process.exit(0);
const tracked = new Set(staged ? [] : lines(git('ls-files', '--', ...files)));
const added = (staged ? lines(git('diff', '--cached', '--name-only', '--diff-filter=A')) : files.filter((file) => !tracked.has(file))).filter(inApps);
const read = (file) => (staged ? git('show', `:${file}`) : readFileSync(file, 'utf8'));

const K = ts.SyntaxKind;
const ENDS_EXPRESSION = new Set([K.Identifier, K.NumericLiteral, K.BigIntLiteral, K.StringLiteral, K.NoSubstitutionTemplateLiteral, K.TemplateTail, K.RegularExpressionLiteral, K.CloseParenToken, K.CloseBracketToken, K.CloseBraceToken, K.PlusPlusToken, K.MinusMinusToken, K.ThisKeyword, K.SuperKeyword, K.TrueKeyword, K.FalseKeyword, K.NullKeyword]);

const scriptComments = (text, offset = 0) => {
  const scanner = ts.createScanner(ts.ScriptTarget.Latest, false, ts.LanguageVariant.Standard, text);
  const found = [];
  const templates = [];
  let depth = 0;
  let previous;
  for (let kind = scanner.scan(); kind !== K.EndOfFileToken; kind = scanner.scan()) {
    if (kind === K.SingleLineCommentTrivia || kind === K.MultiLineCommentTrivia) found.push([offset + scanner.getTokenStart(), scanner.getTokenText()]);
    if (kind >= K.FirstTriviaToken && kind <= K.LastTriviaToken) continue;
    if (kind === K.OpenBraceToken) depth++;
    if (kind === K.CloseBraceToken && templates.at(-1) === depth) {
      templates.pop();
      kind = scanner.reScanTemplateToken(false);
    } else if (kind === K.CloseBraceToken) depth--;
    if ((kind === K.SlashToken || kind === K.SlashEqualsToken) && !ENDS_EXPRESSION.has(previous)) kind = scanner.reScanSlashToken();
    if (kind === K.TemplateHead || kind === K.TemplateMiddle) templates.push(depth);
    previous = kind;
  }
  return found;
};

const CSS_COMMENT = /"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|(?<c>\/\*[\s\S]*?\*\/)/g;
const RUST_COMMENT = /r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.[^']*|[^\\'])'|(?<c>\/\/[^\n]*|\/\*[\s\S]*?\*\/)/g;
const HTML_COMMENT = /(?<c><!--[\s\S]*?-->)/g;
const BLOCK = /(<(script|style)\b[^>]*>)([\s\S]*?)<\/\2>/g;

const matches = (pattern, text, offset = 0) => [...text.matchAll(pattern)].filter((m) => m.groups.c).map((m) => [offset + m.index, m[0]]);
const blocks = (text, tag) => [...text.matchAll(BLOCK)].filter((m) => m[2] === tag).map((m) => [m.index + m[1].length, m[3]]);

const commentsOf = (file, text) => {
  if (/\.[cm]?[jt]s$/.test(file)) return scriptComments(text);
  if (file.endsWith('.rs')) return matches(RUST_COMMENT, text);
  if (file.endsWith('.css')) return matches(CSS_COMMENT, text);
  if (!/\.(vue|html)$/.test(file)) return [];
  return [
    ...matches(HTML_COMMENT, text.replace(BLOCK, (block) => ' '.repeat(block.length))),
    ...blocks(text, 'script').flatMap(([offset, body]) => scriptComments(body, offset)),
    ...blocks(text, 'style').flatMap(([offset, body]) => matches(CSS_COMMENT, body, offset)),
  ];
};

const NAMED = 'aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen';
const COLOR = new RegExp(String.raw`#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(|(?<![\w.#-])(?:${NAMED.replaceAll(' ', '|')})(?![\w-])`, 'i');
const DECLARATION = /[\w-]+\s*:([^;{}]+)/g;

const rawColors = (file, text) => {
  const css = file.endsWith('.css') ? [[0, text]] : /\.(vue|html)$/.test(file) ? blocks(text, 'style') : [];
  return css.flatMap(([offset, body]) => [...body.matchAll(DECLARATION)].filter((m) => COLOR.test(m[1])).map((m) => [offset + m.index, m[0].trim()]));
};

const TYPE_CSS = /([\w-]*(?:font-size|line-height)|(?<![\w-])font)\s*:([^;{}"'\n]+)/g;
const TYPE_SCRIPT = /(?:\bfontSize|\blineHeight|['"](?:font-size|line-height)['"])\s*:\s*['"`]([^'"`]+)/g;
const ABSOLUTE_LENGTH = /(?<![\w.-])\d*\.?\d+(?:px|pt|rem)\b/;
const rawType = (file, text) =>
  /^(apps\/web|packages\/ui-kit)\/.*\.(vue|css|[cm]?[jt]s)$/.test(file)
    ? [...text.matchAll(TYPE_CSS), ...text.matchAll(TYPE_SCRIPT)].filter((m) => ABSOLUTE_LENGTH.test(m.at(-1).replace(/max\([^)]*\)/g, ''))).map((m) => [m.index, m[0].trim()])
    : [];

const MOTION_CSS = /(?<![\w-])(transition|animation)(-duration|-delay)?\s*:([^;{}]+)/g;
const MOTION_SCRIPT = /(?<![\w-])\w*[dD]uration\s*:\s*(?:\d|['"`]\s*\d*\.?\d+m?s\b)|\bbehavior\s*:\s*['"`]?smooth\b/g;
const LITERAL_TIME = /(?<![\w.-])\d*\.?\d+m?s\b/;
const CSS_VAR = /var\([^()]*(?:\([^()]*\)[^()]*)*\)/g;
const LOOP_INDICATOR = /^\s*(?:spin|pulse)\s/;
const MOTION_GATED = new Set(['apps/web/src/shared/ui/motion/statusAnimation.css']);
const rawDuration = (file, text) =>
  /^(apps\/web|packages\/ui-kit)\/.*\.(vue|css|[cm]?[jt]s)$/.test(file) && !MOTION_GATED.has(file)
    ? [
        ...[...text.matchAll(MOTION_CSS)].filter(([, name, part, value]) => !(name === 'animation' && !part && LOOP_INDICATOR.test(value)) && LITERAL_TIME.test(value.replace(CSS_VAR, ''))),
        ...text.matchAll(MOTION_SCRIPT),
      ].map((m) => [m.index, m[0].trim()])
    : [];

const RAW_LOCALE = /\.toLocale(?:Date|Time)?String\(|\bnew\s+Intl\.(?:DateTimeFormat|NumberFormat|RelativeTimeFormat)\(/g;
const rawLocale = (file, text) =>
  /^(apps\/web|packages\/ui-kit)\/.*\.(vue|[cm]?[jt]s)$/.test(file) && !file.startsWith('apps/web/src/shared/lib/i18n/') ? [...text.matchAll(RAW_LOCALE)].map((m) => [m.index, m[0]]) : [];
const RUST_TEST = /#\[(?:cfg\(test\)|test|[\w:]*::test(?:\([^)\]]*\))?)\]/g;
const SCRIPT_TEST = /\bfrom\s+['"](?:vitest|@playwright\/test|node:test|@vue\/test-utils)['"]/g;
const testsOf = (file, text) => {
  if (file.endsWith('.rs')) return [...text.matchAll(RUST_TEST)].map((m) => [m.index, m[0]]);
  if (/\.(vue|[cm]?[jt]sx?)$/.test(file)) return [...text.matchAll(SCRIPT_TEST)].map((m) => [m.index, m[0]]);
  return [];
};

const RAW_ELEMENT = /<(?:button|input|textarea|select|dialog|progress)(?=[\s/>])/g;
const NATIVE_TITLE = /<(?!iframe\b)[a-z][\w-]*(?:\s[^<>]*?)?\s:?title=/g;
const DEEP_PRIME = /:deep\(\s*\.p-/g;
const PRIME_IMPORT = /from\s+['"](?:primevue|@primevue|@primeuix)\b/g;
const rawElements = (file, text) =>
  file.startsWith('apps/web/src/') && !file.startsWith('apps/web/src/shared/ui/') && file.endsWith('.vue')
    ? [...text.replace(BLOCK, (block) => ' '.repeat(block.length)).replace(HTML_COMMENT, (c) => ' '.repeat(c.length)).matchAll(RAW_ELEMENT)].map((m) => [m.index, m[0]])
    : [];

const bypassesKit = (file, text) => {
  if (!file.startsWith('apps/web/')) return [];
  const found = [...text.matchAll(PRIME_IMPORT), ...text.matchAll(DEEP_PRIME)].map((m) => [m.index, m[0]]);
  if (!file.endsWith('.vue')) return found;
  const template = text.replace(BLOCK, (block) => ' '.repeat(block.length)).replace(HTML_COMMENT, (c) => ' '.repeat(c.length));
  return [...found, ...[...template.matchAll(NATIVE_TITLE)].map((m) => [m.index + m[0].lastIndexOf('title='), 'title='])];
};

const HOST_RUST = /^apps\/desktop\/src-tauri\/src\/(?!bin\/).*\.rs$/;
const PER_LANGUAGE_TEXTS = new Set(['tray.rs', 'merge_watch.rs', 'remote.rs', 'platform/linux.rs'].map((file) => `apps/desktop/src-tauri/src/${file}`));
const CYRILLIC = /\p{Script=Cyrillic}/u;
const PROSE_ERROR = /\b(?:Err\(|map_err\(\s*\|[^|]*\|)\s*(?:format!\()?\s*"[A-Za-z]+ [a-z]/g;
const blankComments = (text) => text.replace(RUST_COMMENT, (raw, _hashes, c) => (c ? ' '.repeat(raw.length) : raw));
const rawHostText = (file, text) =>
  HOST_RUST.test(file)
    ? [
        ...(PER_LANGUAGE_TEXTS.has(file) ? [] : [...text.matchAll(RUST_COMMENT)].filter((m) => !m.groups.c && CYRILLIC.test(m[0]))),
        ...blankComments(text).matchAll(PROSE_ERROR),
      ].map((m) => [m.index, m[0]])
    : [];

const lineOf = (text, offset) => text.slice(0, offset).split('\n').length;
const scan = (filter, find) =>
  files.filter(filter).flatMap((file) => {
    const text = read(file);
    return find(file, text).map(([offset, found]) => `${file}:${lineOf(text, offset)}: ${lines(found)[0].trim().slice(0, 100)}`);
  });

const sh = promisify(exec);
const DIFF_VERIFY = join(homedir(), '.claude', 'hooks', 'diff-verify.mjs');
const run = async (command, env = {}) => {
  try {
    await sh(command, { maxBuffer: 1 << 26, env: { ...process.env, ...env } });
    return [];
  } catch (error) {
    return lines(`${error.stdout ?? ''}${error.stderr ?? ''}`).slice(-40);
  }
};
const quoted = (list) => list.map((file) => `"${file}"`).join(' ');
const lintable = files.filter((file) => /\.(vue|[cm]?[jt]s)$/.test(file));
async function lintFiles(command) {
  const errors = [];
  let batch = [];
  for (const file of lintable) {
    if (process.platform === 'win32' && quoted(batch).length + file.length > 7500) {
      errors.push(...await run(command + ' ' + quoted(batch)));
      batch = [];
    }
    batch.push(file);
  }
  if (batch.length) errors.push(...await run(command + ' ' + quoted(batch)));
  return errors;
}
const rust = files.filter((file) => file.endsWith('.rs'));
const tauriTouched = files.some((file) => /^apps\/desktop\/src-tauri\/.*(\.rs|Cargo\.toml)$/.test(file));

const checks = [
  ['comments', 'удали комментарий: смысл выражай именем, типом или правилом линтера; разрешён только /// <reference>', async () => scan(() => true, (file, text) => commentsOf(file, text).filter(([, raw]) => !/^\/\/\/\s*<reference\s/.test(raw)))],
  ['raw-colors', 'цвет бери из токенов packages/ui-tokens через var(--…); сырые цвета живут только там', async () => scan((file) => /^(apps\/web|packages\/ui-kit)\//.test(file), rawColors)],
  ['new-files', 'не добавляй .md, *.test.*, *.spec.* и __tests__/: правда живёт в коде, тестов в проекте нет', async () => added.filter((file) => /\.md$|\.(test|spec)\.|(^|\/)__tests__\//i.test(file))],
  ['tests', 'не пиши тесты в apps/, packages/ и docker/: тесты живут только в crates/', async () => scan(() => true, testsOf)],
  ['raw-elements', 'бери контролы из kit через apps/web/src/shared/ui/kit (VButton, VRowButton, VInputText, VTextarea, VSelect, VDialog, VProgressBar): сырые button, input, textarea, select, dialog и progress живут только в shared/ui', async () => scan(() => true, rawElements)],
  ['kit-bypass', 'приложение только компонует компоненты kit: подсказка через v-tooltip (vTooltip из shared/ui/kit), а не нативный title=; PrimeVue импортирует только packages/ui-kit; вид компонента меняй в kit, а не через :deep(.p-…)', async () => scan(() => true, bypassesKit)],
  ['raw-type', 'размер текста бери из var(--vr-font-size-…)/var(--vr-font-leading-…), em/% или безразмерный line-height: сырые px не масштабируются', async () => scan(() => true, rawType)],
  ['raw-duration', 'длительность движения бери из var(--vr-motion-…), в JS спрашивай isMotionEnabled(): сырые s/ms и smooth не выключаются настройкой ui.animations; исключения: statusAnimation.css и бесконечные spin/pulse', async () => scan(() => true, rawDuration)],
  ['raw-locale', 'даты, время и числа форматируй через formatDate/formatTime/formatNumber/formatRelative из apps/web/src/shared/lib/i18n: toLocale*String и new Intl.* берут язык ОС, а не ui.language', async () => scan(() => true, rawLocale)],
  ['raw-host-text', 'текст для пользователя из Rust отдавай кодом через host_text!(...), перевод живёт в apps/web в host.<code>: сырая строка не следует ui.language; исключения: tray.rs, merge_watch.rs, remote.rs, platform/linux.rs и bin/', async () => scan(() => true, rawHostText)],
  ['stratum', 'исправь нарушение слоёв: stratum-lint explain <rule> подскажет как, правило не глуши', async () => (lintable.some((file) => file.startsWith('apps/web/')) ? lintFiles('stratum-lint lint --format agent --files') : [])],
  ['oxlint', 'исправь предупреждения oxlint, не отключай правило', () => lintFiles('oxlint --deny-warnings')],
  ['knip', 'удали неиспользуемый export, файл или зависимость', () => run('knip')],
  ['types', 'исправь ошибки типов', async () => (existsSync(DIFF_VERIFY) ? run(`node "${DIFF_VERIFY}"`, { VERIFY_SKIP_LINT: '1', VERIFY_SKIP_TESTS: '1' }) : [...(await run('pnpm -r --filter "...[HEAD]" --filter "!berth-apps" --if-present typecheck')), ...(files.some((file) => file.startsWith('scripts/')) ? await run('tsc -p .') : [])])],
  ['rustfmt', 'отформатируй: cargo fmt -p berth-desktop', async () => (await Promise.all(Array.from({ length: Math.ceil(rust.length / 50) }, (_, i) => run(`rustfmt --check --edition 2021 ${quoted(rust.slice(i * 50, i * 50 + 50))}`)))).flat()],
  ['clippy', 'исправь замечания clippy, не глуши их через allow', async () => (tauriTouched ? run('cargo clippy -p berth-desktop --all-targets -j 4 -- -D warnings') : [])],
];

const RULES = new Set(['comments', 'raw-colors', 'new-files', 'tests', 'raw-elements', 'kit-bypass', 'raw-type', 'raw-duration', 'raw-locale', 'raw-host-text']);
const results = await Promise.all(checks.filter(([name]) => !rulesOnly || RULES.has(name)).map(async ([name, fix, check]) => [name, fix, await check()]));
for (const [name, fix, found] of results) {
  console.log(found.length ? `✗ ${name}: ${found.length} — ${fix}` : `✓ ${name}`);
  for (const line of found) console.log(`    ${line}`);
}
const failed = results.filter(([, , found]) => found.length).map(([name]) => name);
if (failed.length) {
  console.log(`\nпроверки не прошли: ${failed.join(', ')}. Исправь и повтори коммит.`);
  process.exit(1);
}
