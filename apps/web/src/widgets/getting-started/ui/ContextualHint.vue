<script setup lang="ts">
import { Info, X } from '../../../shared/ui/icons';
import { useIsPhone, VButton, VIconButton } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { openGettingStarted } from '../model/guide';
import { dismissHint, useContextualHint } from '../model/hints';

const { t } = useI18n();
const phone = useIsPhone();
const hint = useContextualHint();

function preventFocusSteal(event: MouseEvent) {
  event.preventDefault();
}
</script>

<template>
  <Transition name="hint">
    <aside
      v-if="hint"
      :key="hint.id"
      class="hint"
      :class="{ phone }"
      role="status"
      aria-live="polite"
      :data-hint="hint.id"
      data-testid="contextual-hint"
    >
      <div class="top">
        <Info :size="15" class="glyph" aria-hidden="true" />
        <span class="title">{{ hint.title }}</span>
        <kbd v-if="hint.shortcut" class="key vr-key-hint">{{ hint.shortcut }}</kbd>
        <VIconButton
          class="dismiss"
          :label="t('workbench.hints.dismiss')"
          data-testid="contextual-hint-dismiss"
          @mousedown="preventFocusSteal"
          @click="dismissHint(hint.id)"
        >
          <template #icon><X :size="14" /></template>
        </VIconButton>
      </div>
      <p class="body">{{ hint.body }}</p>
      <div class="actions">
        <VButton
          class="guide"
          text
          severity="secondary"
          size="small"
          :label="t('workbench.gettingStarted.title')"
          data-testid="contextual-hint-guide"
          @click="openGettingStarted($event.currentTarget)"
        />
      </div>
    </aside>
  </Transition>
</template>

<style scoped>
.hint {
  position: absolute;
  inset-block-start: calc(2 * var(--vr-size-row) + var(--vr-space-3));
  inset-inline-end: var(--vr-space-4);
  z-index: 18;
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  width: min(23rem, calc(100% - 2 * var(--vr-space-4)));
  box-sizing: border-box;
  padding: var(--vr-space-3);
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-xs);
  line-height: 1.45;
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  box-shadow: var(--vr-shadow-popover);
}

.hint.phone {
  inset-block-start: calc(var(--vr-size-row) + var(--vr-space-2));
  inset-inline-end: var(--vr-space-3);
  width: calc(100% - 2 * var(--vr-space-3));
}

.hint.phone .dismiss {
  min-width: var(--vr-size-touch);
  min-height: var(--vr-size-touch);
}

.hint.phone .guide {
  min-height: var(--vr-size-touch);
}

.top {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}

.glyph {
  flex: none;
  color: var(--vr-color-accent);
}

.title {
  flex: 1;
  min-width: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  color: var(--vr-color-text);
}

.key {
  flex: none;
  padding: 1px 5px;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
}

.dismiss {
  flex: none;
}

.body {
  margin: 0;
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.actions {
  display: flex;
  justify-content: flex-end;
}

.guide {
  font-size: var(--vr-font-size-xs);
}

.hint-enter-active {
  transition:
    opacity var(--vr-motion-overlay-in) var(--vr-motion-ease-standard),
    transform var(--vr-motion-overlay-in) var(--vr-motion-ease-standard);
}

.hint-leave-active {
  pointer-events: none;
  transition:
    opacity var(--vr-motion-overlay-out) var(--vr-motion-ease-accelerate),
    transform var(--vr-motion-overlay-out) var(--vr-motion-ease-accelerate);
}

.hint-enter-from,
.hint-leave-to {
  opacity: 0;
  transform: translateY(-4px) scale(0.98);
}
</style>
