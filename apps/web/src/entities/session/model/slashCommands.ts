import { invoke } from '../../../bridge';
import { t } from '../../../shared/lib/i18n/i18n';
import type { AcpSessionState } from './berth';
import type { Harness } from './external';

export type SlashAction = 'reload' | 'diff' | 'mcp' | 'settings' | 'config' | 'skills' | 'plugins' | 'resume' | 'model' | 'effort' | 'mode' | 'usage' | 'focus';
export type SlashCommand = { name: string; description: string; action?: SlashAction; source?: string };
type HarnessSource = { harness: Harness; cwd: string };
export type SlashSource = HarnessSource | { acpAgent: string; commands: SlashCommand[]; harness?: Harness | null; cwd?: string | null };

const BUILT_INS = {
  claude: ['add-dir', 'agents', 'clear', 'compact', 'config', 'context', 'cost', 'doctor', 'export', 'help', 'hooks', 'init', 'mcp', 'memory', 'model', 'permissions', 'plugin', 'reload-plugins', 'reload-skills', 'resume', 'review', 'rewind', 'security-review', 'status', 'usage'],
  codex: ['approvals', 'compact', 'diff', 'init', 'mcp', 'mention', 'model', 'new', 'review', 'status'],
  grok: [],
  antigravity: [],
} as const satisfies Record<Harness, readonly string[]>;

type BuiltIn = (typeof BUILT_INS)[Harness][number];

const BUILT_IN_KEY = {
  'add-dir': 'addDir',
  agents: 'agents',
  approvals: 'approvals',
  clear: 'clear',
  compact: 'compact',
  config: 'config',
  context: 'context',
  cost: 'cost',
  diff: 'diff',
  doctor: 'doctor',
  export: 'export',
  help: 'help',
  hooks: 'hooks',
  init: 'init',
  mcp: 'mcp',
  memory: 'memory',
  mention: 'mention',
  model: 'model',
  new: 'new',
  permissions: 'permissions',
  plugin: 'plugin',
  'reload-plugins': 'reloadPlugins',
  'reload-skills': 'reloadSkills',
  resume: 'resume',
  review: 'review',
  rewind: 'rewind',
  'security-review': 'securityReview',
  status: 'status',
  usage: 'usage',
} as const satisfies Record<BuiltIn, string>;

const VALID_ACTIONS: ReadonlySet<string> = new Set(['reload', 'diff', 'mcp', 'settings', 'config', 'skills', 'plugins', 'resume', 'usage', 'focus']);

const clientCommands = (harness?: Harness | null): SlashCommand[] => [
  { name: 'focus', description: t('chat.slash.focus.description'), action: 'focus', source: 'shared' },
  ...(harness === 'codex' ? [{ name: 'goal', description: t('chat.slash.builtIn.goal') }] : []),
];

function builtIns(harness: Harness): SlashCommand[] {
  return BUILT_INS[harness].map((name) => ({ name, description: t(`chat.slash.builtIn.${BUILT_IN_KEY[name]}`) }));
}

function dedupeCommands(commands: readonly SlashCommand[]): SlashCommand[] {
  const seen = new Set<string>();
  return commands.filter((command) => {
    const key = command.name.toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function acpSlashCommands(commands: AcpSessionState['commands'], harness: Harness | null): SlashCommand[] {
  const mapped: SlashCommand[] = commands.map((command) => ({
    name: command.name,
    description: command.description,
    action: command.action && VALID_ACTIONS.has(command.action) ? (command.action as SlashAction) : undefined,
    source: command.source ?? undefined,
  }));
  return dedupeCommands([...clientCommands(harness), ...mapped]);
}

export async function listSlashCommands(source: HarnessSource): Promise<SlashCommand[]> {
  const found = await invoke<SlashCommand[]>('slash_commands', { harness: source.harness, cwd: source.cwd }).catch(() => []);
  return dedupeCommands([...clientCommands(source.harness), ...builtIns(source.harness), ...found]);
}

export function matchSlashCommands(commands: readonly SlashCommand[], query: string): SlashCommand[] {
  const needle = query.toLowerCase();
  if (!needle) return [...commands].sort((a, b) => a.name.localeCompare(b.name));
  const rank = (name: string) => {
    const lower = name.toLowerCase();
    if (lower.startsWith(needle)) return 0;
    if (lower.split(':').some((part) => part.startsWith(needle))) return 1;
    if (lower.includes(needle)) return 2;
    return 3;
  };
  return commands
    .map((command) => ({ command, rank: rank(command.name) }))
    .filter((entry) => entry.rank < 3)
    .sort((a, b) => a.rank - b.rank || a.command.name.length - b.command.name.length || a.command.name.localeCompare(b.command.name))
    .map((entry) => entry.command);
}
