import { invoke } from '../../../bridge';
import { t } from '../../../shared/lib/i18n/i18n';
import { acpSessionState } from './berth';
import type { Harness } from './external';

export type SlashAction = 'reload' | 'diff' | 'mcp' | 'settings';
export type SlashCommand = { name: string; description: string; action?: SlashAction };
export type SlashSource = { harness: Harness; cwd: string } | { acpAgent: string; harness?: Harness | null; cwd?: string | null };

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

function builtIns(harness: Harness): SlashCommand[] {
  return BUILT_INS[harness].map((name) => ({ name, description: t(`chat.slash.builtIn.${BUILT_IN_KEY[name]}`) }));
}

function reloadCommands(): SlashCommand[] {
  return [
    { name: 'reload-plugins', description: t('chat.slash.reload.plugins'), action: 'reload' },
    { name: 'reload-skills', description: t('chat.slash.reload.skills'), action: 'reload' },
  ];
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

async function acpCommands(source: { acpAgent: string; harness?: Harness | null; cwd?: string | null }): Promise<SlashCommand[]> {
  const state = await acpSessionState(source.acpAgent);
  const canReload = state.caps.reload || source.harness === 'antigravity' || source.harness === 'codex' || source.harness === 'grok';
  const priority: SlashCommand[] = [
    ...(canReload ? reloadCommands() : []),
    { name: 'rename', description: t('chat.slash.builtIn.rename') },
    { name: 'clear', description: t('chat.slash.builtIn.clear') },
    { name: 'new', description: t('chat.slash.builtIn.new') },
    { name: 'diff', description: t('chat.slash.builtIn.diff'), action: 'diff' },
    ...(state.mcp.length ? [{ name: 'mcp', description: t('chat.slash.builtIn.mcp'), action: 'mcp' as const }] : []),
    { name: 'settings', description: t('chat.slash.builtIn.config'), action: 'settings' },
    { name: 'config', description: t('chat.slash.builtIn.config'), action: 'settings' },
  ];
  const fallback: SlashCommand[] = [
    ...(state.options.some((option) => option.category === 'Model') ? [{ name: 'model', description: t('chat.slash.builtIn.model') }] : []),
    ...(state.options.some((option) => option.category === 'Mode') ? [{ name: 'mode', description: t('chat.slash.builtIn.mode') }] : []),
    ...(state.options.some((option) => option.category === 'ThoughtLevel') ? [{ name: 'effort', description: t('chat.slash.builtIn.effort') }] : []),
    { name: 'context', description: t('chat.slash.builtIn.context') },
    { name: 'status', description: t('chat.slash.builtIn.status') },
    { name: 'stop', description: t('chat.slash.builtIn.stop') },
  ];
  const extra = source.harness === 'codex' && source.cwd ? await invoke<SlashCommand[]>('slash_commands', { harness: 'codex', cwd: source.cwd }).catch(() => []) : [];
  return dedupeCommands([...priority, ...state.commands, ...extra, ...fallback]);
}

export async function listSlashCommands(source: SlashSource): Promise<SlashCommand[]> {
  if ('acpAgent' in source) return acpCommands(source);
  const found = await invoke<SlashCommand[]>('slash_commands', { harness: source.harness, cwd: source.cwd }).catch(() => []);
  return dedupeCommands([...builtIns(source.harness), ...found]);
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
