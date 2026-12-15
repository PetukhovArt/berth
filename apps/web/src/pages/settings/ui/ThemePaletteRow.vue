<script setup lang="ts">
import SettingLabel from '../../../shared/ui/SettingLabel.vue';
import { computed, nextTick, shallowRef, useTemplateRef, watch } from 'vue';
import { Palette, RotateCcw } from '../../../shared/ui/icons';
import { DARK_CLASS, VButton, VDialog, VInputText, VMessage, VSelect, VSelectButton } from '../../../shared/ui/kit';
import { useI18n, type MessageKey } from '../../../shared/lib/i18n/i18n';
import RichContent from '../../../shared/ui/rich-content/RichContent.vue';
import { isDark } from '../../../shared/ui/appearance';
import { COLOR_ROLES, COLOR_ROLE_IDS, activePalette, contrastRatio, hexColor, isBuiltInPalette, paletteVariables, palettes, parseSavedPalette, savePalette, selectPalette, type ColorRole, type SavedPalette, type ThemeVariant } from '../../../shared/ui/themePalette';

const { t } = useI18n();
const groups = ['chat', 'interface', 'status'] as const;
const quickRoles: readonly ColorRole[] = ['chat-bg', 'chat-text', 'accent'];
const contrastPairs = [
  ['assistant-text', 'chat-bg'],
  ['message-text', 'message-bg'],
  ['code-text', 'code-bg'],
  ['link', 'chat-bg'],
] as const;
const preview = useTemplateRef<HTMLElement>('preview');
const shown = shallowRef(false);
const draft = shallowRef<SavedPalette | null>(null);
const baseline = shallowRef<SavedPalette | null>(null);
const name = shallowRef('');
const variant = shallowRef<ThemeVariant>('dark');
const mode = shallowRef<'quick' | 'advanced'>('quick');
const query = shallowRef('');
const updates = shallowRef<Partial<Record<ColorRole, string>>>({});
const defaults = shallowRef<Partial<Record<ColorRole, string>>>({});
type PaletteMessage = Extract<MessageKey, `settings.palette.${string}`>;
const error = shallowRef<PaletteMessage | null>(null);
const notice = shallowRef<PaletteMessage | null>(null);

const paletteKey = (name: string) => name ? `saved:${name}` : 'builtin:default';
const paletteOptions = computed(() => palettes.value.map((theme) => ({ value: paletteKey(theme.name), name: theme.name, label: theme.name || t('settings.palette.default') })));
const variantOptions = computed(() => ['dark', 'light'].map((value) => ({ value, label: t(value === 'dark' ? 'settings.def.theme.dark' : 'settings.def.theme.light') })));
const modeOptions = computed(() => ['quick', 'advanced'].map((value) => ({ value, label: t(value === 'quick' ? 'settings.palette.quick' : 'settings.palette.advanced') })));
const current = computed(() => draft.value?.variants[variant.value] ?? {});
const invalid = computed(() => Object.values(updates.value).some((value) => !hexColor(value)));
const previewStyle = computed(() => ({
  ...Object.fromEntries(COLOR_ROLE_IDS.map((role) => ['--vr-theme-' + role, 'initial'])),
  ...paletteVariables(current.value),
}));
const groupLabel = (group: (typeof groups)[number]) => t(`settings.palette.groups.${group}`);
const labelOf = (role: ColorRole) => t(`settings.palette.roles.${role}`);
const visibleGroups = computed(() => {
  const match = query.value.trim().toLowerCase();
  return groups
    .map((group) => ({
      group,
      roles: COLOR_ROLE_IDS.filter((role) => COLOR_ROLES[role][0] === group && (!match || (labelOf(role) + ' ' + role).toLowerCase().includes(match))),
    }))
    .filter(({ roles }) => roles.length > 0);
});

function rgbHex(value: string, onto: string): string | undefined {
  const color = value.trim();
  if (hexColor(color)) return color;
  if (!color.startsWith('rgb')) return undefined;
  const [r, g, b, alpha = 1] = color.match(/[\d.]+/g)?.map(Number) ?? [];
  if (r === undefined || g === undefined || b === undefined) return undefined;
  const base = hexColor(onto) ? onto : '#808080';
  return '#' + [r, g, b].map((channel, index) => {
    const backdrop = Number.parseInt(base.slice(index * 2 + 1, index * 2 + 3), 16);
    return Math.round(channel * alpha + backdrop * (1 - alpha)).toString(16).padStart(2, '0');
  }).join('');
}

function readDefaults() {
  const node = preview.value;
  if (!node) return;
  const tokens = getComputedStyle(node);
  const surface = tokens.getPropertyValue('--vr-color-surface').trim();
  defaults.value = Object.fromEntries(COLOR_ROLE_IDS.flatMap((role) => {
    const value = rgbHex(tokens.getPropertyValue('--vr-color-' + COLOR_ROLES[role][1]), surface);
    return value ? [[role, value]] : [];
  }));
}

watch([variant, shown, preview], readDefaults, { flush: 'post' });

function valueOf(role: ColorRole): string {
  return current.value[role] ?? (role === 'assistant-text' ? current.value['chat-text'] : undefined) ?? defaults.value[role] ?? '#808080';
}

const ratios = computed(() => contrastPairs.map(([text, background]) => ({ text, value: contrastRatio(valueOf(text), valueOf(background)) })));

function edit() {
  baseline.value = activePalette.value;
  draft.value = activePalette.value;
  name.value = isBuiltInPalette(activePalette.value.name) ? '' : activePalette.value.name;
  variant.value = isDark.value ? 'dark' : 'light';
  mode.value = 'quick';
  query.value = '';
  updates.value = {};
  error.value = null;
  notice.value = null;
  shown.value = true;
  void nextTick(readDefaults);
}

function setVariant(value: unknown) {
  if (value !== 'light' && value !== 'dark') return;
  updates.value = {};
  variant.value = value;
}

function formMode(value: unknown) {
  if (value !== 'quick' && value !== 'advanced') return;
  mode.value = value;
  query.value = '';
}

function setColor(role: ColorRole, value: unknown) {
  if (typeof value !== 'string' || !draft.value) return;
  updates.value = { ...updates.value, [role]: value };
  if (!hexColor(value)) return;
  const colors = { ...current.value, [role]: value.toLowerCase() };
  if (mode.value === 'quick' && role === 'chat-text') {
    delete colors['assistant-text'];
    const next = { ...updates.value };
    delete next['assistant-text'];
    updates.value = next;
  }
  draft.value = { ...draft.value, variants: { ...draft.value.variants, [variant.value]: colors } };
  error.value = null;
}

function resetRole(role: ColorRole) {
  if (!draft.value) return;
  const next = { ...updates.value };
  delete next[role];
  updates.value = next;
  const colors = { ...current.value };
  const initial = baseline.value?.variants[variant.value][role];
  if (initial) colors[role] = initial;
  else delete colors[role];
  draft.value = { ...draft.value, variants: { ...draft.value.variants, [variant.value]: colors } };
}

function resetVariant() {
  if (!draft.value || !baseline.value) return;
  draft.value = { ...draft.value, variants: { ...draft.value.variants, [variant.value]: baseline.value.variants[variant.value] } };
  updates.value = {};
  error.value = null;
}

function select(value: unknown) {
  const option = paletteOptions.value.find(({ value: id }) => id === value);
  if (option) notice.value = selectPalette(option.name) ? null : 'settings.palette.storageError';
}

function save() {
  if (!draft.value || invalid.value) return;
  const theme = parseSavedPalette({ ...draft.value, name: name.value });
  if (!theme || isBuiltInPalette(theme.name)) {
    error.value = 'settings.palette.invalidName';
    return;
  }
  if (!savePalette(theme)) {
    error.value = 'settings.palette.storageError';
    return;
  }
  notice.value = 'settings.palette.saved';
  shown.value = false;
}

async function importPalette(event: Event) {
  const input = event.target;
  if (!(input instanceof HTMLInputElement)) return;
  const file = input.files?.[0];
  input.value = '';
  if (!file) return;
  try {
    if (file.size > 32_768) throw new Error();
    const raw: unknown = JSON.parse(await file.text());
    const next = parseSavedPalette(raw);
    if (!next) throw new Error();
    draft.value = next;
    baseline.value = next;
    name.value = isBuiltInPalette(next.name) ? '' : next.name;
    updates.value = {};
    error.value = null;
    notice.value = 'settings.palette.loaded';
  } catch {
    error.value = 'settings.palette.invalid';
  }
}

function download() {
  if (!draft.value || invalid.value) return;
  const payload = { ...draft.value, name: name.value.trim() || draft.value.name || 'Berth' };
  const url = URL.createObjectURL(new Blob([JSON.stringify(payload, null, 2)], { type: 'application/json' }));
  const link = document.createElement('a');
  link.href = url;
  link.download = (payload.name.replace(/[^\w-]+/g, '-').replace(/^-|-$/g, '') || 'berth-theme') + '.json';
  link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}
</script>

<template>
  <div class="row vr-field" data-testid="settings-theme-palette">
    <div class="meta">
      <SettingLabel :label="t('settings.palette.title')" :details="t('settings.palette.description')" field-id="settings-palette-select" />
      <VMessage v-if="notice && !shown" size="small" :severity="notice === 'settings.palette.storageError' ? 'error' : 'success'">{{ t(notice) }}</VMessage>
    </div>
    <div class="control">
      <VSelect :model-value="paletteKey(activePalette.name)" :options="paletteOptions" option-label="label" option-value="value" input-id="settings-palette-select" :aria-label="t('settings.palette.title')" data-testid="theme-palette-select" @update:model-value="select" />
      <VButton :label="t('settings.palette.edit')" size="small" severity="secondary" data-testid="theme-palette-edit" @click="edit">
        <template #icon><Palette :size="14" /></template>
      </VButton>
    </div>
    <VDialog v-model:visible="shown" modal :header="t('settings.palette.editor')" :style="{ width: 'min(64rem, 96vw)' }" :draggable="false" data-testid="theme-palette-dialog">
      <div class="editor">
        <div class="selectors">
          <VSelectButton :model-value="variant" :options="variantOptions" :label="t('settings.palette.variant')" @update:model-value="setVariant" />
          <VSelectButton :model-value="mode" :options="modeOptions" :label="t('settings.palette.mode')" @update:model-value="formMode" />
        </div>
        <div class="layout">
          <div class="fields">
            <VInputText v-if="mode === 'advanced'" v-model="query" type="search" class="vr-outline-field" size="small" :placeholder="t('settings.palette.find')" :aria-label="t('settings.palette.find')" data-testid="theme-color-search" />
            <template v-for="group in mode === 'quick' ? [{ group: 'chat', roles: quickRoles }] : visibleGroups" :key="group.group">
              <h3 v-if="mode === 'advanced'" class="group-title">{{ groupLabel(group.group) }}</h3>
              <div v-for="role in group.roles" :key="role" class="color-row">
                <label :for="'theme-hex-' + role">{{ labelOf(role) }}</label>
                <VInputText class="swatch" type="color" :model-value="valueOf(role)" :aria-label="labelOf(role)" @update:model-value="setColor(role, $event)" />
                <VInputText :id="'theme-hex-' + role" class="hex vr-outline-field" size="small" maxlength="7" :model-value="updates[role] ?? valueOf(role)" :aria-invalid="updates[role] !== undefined && !hexColor(updates[role])" :data-testid="'theme-color-' + role" @update:model-value="setColor(role, $event)" />
                <VButton text severity="secondary" size="small" :aria-label="t('settings.resetLabel') + ' ' + labelOf(role)" @click="resetRole(role)"><RotateCcw :size="13" /></VButton>
              </div>
            </template>
            <p v-if="mode === 'advanced' && !visibleGroups.length">{{ t('settings.palette.empty') }}</p>
            <VMessage v-if="invalid" severity="warn" size="small">{{ t('settings.palette.invalidColor') }}</VMessage>
          </div>
          <div class="example">
            <h3>{{ t('settings.palette.preview') }}</h3>
            <div ref="preview" class="preview" :class="variant === 'dark' ? DARK_CLASS : 'vr-light'" :style="previewStyle" data-testid="theme-colors-preview">
              <div class="mock-sidebar"><b>{{ t('settings.category.sessions') }}</b><span>berth</span><strong>web-client</strong><span class="mock-status">● <i>●</i> <em>●</em></span></div>
              <div class="mock-chat">
                <p class="mock-user">{{ t('settings.palette.previewUser') }}</p>
                <RichContent class="mock-assistant" :markdown="t('settings.palette.previewAgent') + '\n\n[' + t('settings.palette.previewLink') + '](#preview)\n\n```ts\nconst theme = getActiveTheme();\n```'" />
                <p class="mock-input">{{ t('settings.palette.previewComposer') }}</p>
              </div>
            </div>
            <div class="checks" :aria-label="t('settings.palette.contrast')">
              <span v-for="ratio in ratios" :key="ratio.text" :data-low="ratio.value < 4.5">{{ labelOf(ratio.text) }} {{ ratio.value.toFixed(1) }}:1<span v-if="ratio.value < 4.5"> · {{ t('settings.palette.low') }}</span></span>
            </div>
          </div>
        </div>
        <VMessage v-if="error" severity="error" size="small" data-testid="theme-palette-error">{{ t(error) }}</VMessage>
        <VMessage v-if="notice && !error" severity="info" size="small">{{ t(notice) }}</VMessage>
        <div class="footer">
          <VInputText v-model="name" class="name" maxlength="40" :placeholder="t('settings.palette.name')" :aria-label="t('settings.palette.name')" data-testid="theme-palette-name" @keydown.enter="save" />
          <VButton :label="t('settings.palette.save')" :disabled="!name.trim() || invalid" size="small" data-testid="theme-palette-save" @click="save" />
        </div>
        <div class="footer">
          <VButton :label="t('settings.palette.restore')" text severity="secondary" size="small" @click="resetVariant" />
          <label class="import"><span>{{ t('settings.palette.import') }}</span><VInputText type="file" accept=".json,application/json" :aria-label="t('settings.palette.import')" @change="importPalette" /></label>
          <VButton :label="t('settings.palette.export')" :disabled="invalid" text severity="secondary" size="small" @click="download" />
        </div>
      </div>
    </VDialog>
  </div>
</template>

<style scoped>
.row { padding-block: var(--vr-space-2); align-items: center; border-bottom: 1px solid var(--vr-color-border); }
.label { color: var(--vr-color-text); font-weight: 600; }
.description { margin: var(--vr-space-1) 0 0; color: var(--vr-color-text-muted); }
.control, .selectors, .footer { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-2); }
.control > :first-child, .name { flex: 1 1 8rem; min-width: 0; }
.editor { display: grid; gap: var(--vr-space-3); }
.layout { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: var(--vr-space-3); }
.fields { display: flex; flex-direction: column; min-width: 0; max-height: 47vh; gap: var(--vr-space-1); overflow-y: auto; padding: var(--vr-space-1); }
.color-row { display: grid; grid-template-columns: minmax(0, 1fr) 2rem 5.2rem 2rem; align-items: center; gap: var(--vr-space-1); min-height: 2rem; }
.color-row label { font-size: var(--vr-font-size-xs); }
.swatch { width: 100%; padding: 2px; min-height: 1.7rem; }
.hex { font-family: var(--vr-font-mono); width: 100%; font-size: var(--vr-font-size-xs); }
.group-title, .example h3 { margin: 0 0 var(--vr-space-1); color: var(--vr-color-text-muted); font-weight: 600; font-size: var(--vr-font-size-xs); }
.preview { display: grid; grid-template-columns: minmax(4.5rem, 24%) minmax(0, 1fr); min-height: 11rem; overflow: hidden; border: 1px solid var(--vr-theme-border, var(--vr-color-border-strong)); border-radius: var(--vr-radius-md); color: var(--vr-theme-chat-text, var(--vr-color-text)); background: var(--vr-theme-chat-bg, var(--vr-color-surface)); font-size: var(--vr-font-size-xs); }
.mock-sidebar { display: flex; flex-direction: column; gap: var(--vr-space-1); padding: var(--vr-space-2); color: var(--vr-theme-sidebar-text, var(--vr-color-text)); background: var(--vr-theme-sidebar, var(--vr-color-surface)); border-right: 1px solid var(--vr-theme-border, var(--vr-color-border)); overflow-wrap: anywhere; }
.mock-sidebar strong { padding-inline: var(--vr-space-1); border-radius: var(--vr-radius-chip); background: var(--vr-theme-selected, var(--vr-color-nav-active)); }
.mock-status { color: var(--vr-theme-success, var(--vr-color-success)); }
.mock-status i { color: var(--vr-theme-warning, var(--vr-color-conflict)); }
.mock-status em { color: var(--vr-theme-error, var(--vr-color-danger)); }
.mock-chat { display: grid; min-width: 0; align-content: start; padding: var(--vr-space-2); gap: var(--vr-space-2); }
.mock-chat p { margin: 0; }
.mock-user { justify-self: end; padding: var(--vr-space-1) var(--vr-space-2); border-radius: var(--vr-radius-md); background: var(--vr-theme-message-bg, var(--vr-color-surface-muted)); color: var(--vr-theme-message-text, var(--vr-theme-chat-text, var(--vr-color-text))); }
.mock-assistant { --rc-chat-text: var(--vr-theme-assistant-text, var(--vr-theme-chat-text)); --rc-chat-link: var(--vr-theme-link); --rc-chat-code-bg: var(--vr-theme-code-bg); --rc-chat-code-text: var(--vr-theme-code-text); }
.mock-input { padding: var(--vr-space-1) var(--vr-space-2); border: 1px solid var(--vr-theme-accent, var(--vr-color-focus)); border-radius: var(--vr-radius-md); color: var(--vr-theme-muted-text, var(--vr-color-text-muted)); background: var(--vr-theme-composer, var(--vr-color-surface)); }
.checks { display: flex; flex-wrap: wrap; gap: var(--vr-space-1); padding-top: var(--vr-space-2); font-size: var(--vr-font-size-2xs); color: var(--vr-color-text-muted); }
.checks > span { border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-chip); padding-inline: var(--vr-space-1); }
.checks [data-low='true'] { color: var(--vr-color-conflict); }
.import { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-1); font-size: var(--vr-font-size-xs); }
.import :deep(input) { max-width: 13rem; }
:root[data-vr-viewport='phone'] .layout { grid-template-columns: minmax(0, 1fr); }
:root[data-vr-viewport='phone'] .fields { max-height: 36vh; }
</style>
