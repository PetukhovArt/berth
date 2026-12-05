import { shallowRef } from 'vue';
import { isLegacyChatKind } from '../../../shared/api/providers';
import { applyDefinition, PERSONAL_SCOPE, type AgentDefinition, type DefinitionDraft } from '../../../entities/session';

const KEY = 'berth.agent.presets';
const MOVED_KEY = 'berth.agent.presets.moved';
const NOTICE_KEY = 'berth.agent.presets.notice';

interface AgentPreset {
  name: string;
  kind: string;
  model: string;
  effort: string;
  before: string;
  after: string;
}

const legacyKind = (kind: string): string => (isLegacyChatKind(kind) ? `acp:${kind}` : kind);

function read(): AgentPreset[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((item): item is Record<string, unknown> => !!item && typeof item === 'object' && typeof (item as { name?: unknown }).name === 'string')
      .map((item) => ({
        name: String(item.name),
        kind: legacyKind(String(item.kind ?? 'claude')),
        model: String(item.model ?? ''),
        effort: String(item.effort ?? ''),
        before: String(item.before ?? ''),
        after: String(item.after ?? ''),
      }));
  } catch {
    return [];
  }
}

function slugOf(name: string): string {
  const slug = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  if (slug) return slug;
  let hash = 0;
  for (const char of name) hash = (hash * 31 + (char.codePointAt(0) ?? 0)) >>> 0;
  return `preset-${hash.toString(36)}`;
}

function draftOf(preset: AgentPreset): DefinitionDraft {
  const before = preset.before.trim();
  const after = preset.after.trim();
  return {
    v: 1,
    name: slugOf(preset.name),
    title: preset.name,
    scope: PERSONAL_SCOPE,
    harness: preset.kind,
    ...(preset.model.trim() ? { model: preset.model.trim() } : {}),
    ...(preset.effort.trim() ? { effort: preset.effort.trim() } : {}),
    ...(before || after ? { instructions: { ...(before ? { before } : {}), ...(after ? { after } : {}) } } : {}),
  };
}

const storedNotice = Number(localStorage.getItem(NOTICE_KEY) ?? '0');
export const movedPresets = shallowRef(Number.isFinite(storedNotice) ? storedNotice : 0);

export function dismissMovedPresets(): void {
  movedPresets.value = 0;
  localStorage.removeItem(NOTICE_KEY);
}

let moving: Promise<boolean> | null = null;

async function move(listed: readonly AgentDefinition[]): Promise<boolean> {
  const presets = read().filter((preset) => preset.kind !== 'terminal');
  const taken = new Set(listed.filter((definition) => definition.scope === PERSONAL_SCOPE).map((definition) => definition.name));
  let moved = 0;
  for (const preset of presets) {
    const draft = draftOf(preset);
    if (taken.has(draft.name)) continue;
    await applyDefinition(draft);
    taken.add(draft.name);
    moved += 1;
  }
  localStorage.setItem(MOVED_KEY, '1');
  if (moved) {
    movedPresets.value = moved;
    localStorage.setItem(NOTICE_KEY, String(moved));
  }
  return moved > 0;
}

export function movePresetsOnce(listed: readonly AgentDefinition[]): Promise<boolean> {
  if (localStorage.getItem(MOVED_KEY)) return Promise.resolve(false);
  moving ??= move(listed).finally(() => {
    moving = null;
  });
  return moving;
}

export function withPromptFrame(frame: { before: string; after: string }, prompt: string): string | null {
  const text = [frame.before, prompt, frame.after]
    .map((part) => part.trim())
    .filter(Boolean)
    .join('\n\n');
  return text || null;
}
