<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { VButton, VMessage, VSelect, VTag, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { ChevronRight } from '../../../shared/ui/icons';
import ConfirmPopover from '../../../shared/ui/ConfirmPopover.vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import type { HubMember, HubMemberSession, HubRole } from '../../../entities/session';
import { useChanges } from '../model/changes';

const props = defineProps<{ members: HubMember[]; roles: HubRole[]; me: string }>();

const ORDER = { approved: 0, pending: 1, revoked: 2, unknown: 3 } as const;

const { t, formatDate } = useI18n();
const { busy, errors, run } = useChanges();
const confirm = useTemplateRef<InstanceType<typeof ConfirmPopover>>('confirm');
const revoking = shallowRef<{ member: HubMember; session?: HubMemberSession } | null>(null);
const revision = shallowRef(0);
const open = shallowRef<ReadonlySet<string>>(new Set());

const hasDetails = (member: HubMember) => Boolean(member.identities?.length || member.sessions?.length);

function toggle(member: HubMember) {
  const next = new Set(open.value);
  if (!next.delete(member.id)) next.add(member.id);
  open.value = next;
}

const rows = computed(() => [...props.members].sort((a, b) => ORDER[a.status] - ORDER[b.status]));
const waiting = computed(() => props.members.filter((member) => member.status === 'pending').length);

async function setRole(member: HubMember, role: string) {
  if (role === member.role) return;
  if (!(await run(member.id, { SetRole: { member: member.id, role } }))) revision.value++;
}

function askRevoke(member: HubMember, event: MouseEvent, session?: HubMemberSession) {
  const target = event.currentTarget as HTMLElement;
  revoking.value = session ? { member, session } : { member };
  setTimeout(() => confirm.value?.show(target), 0);
}

async function confirmRevoke() {
  if (!revoking.value) return;
  const { member, session } = revoking.value;
  await run(member.id, session ? { RevokeSession: { session: session.id } } : { Revoke: { member: member.id } });
  confirm.value?.hide();
}
</script>

<template>
  <section class="members" data-testid="hub-admin-members">
    <h3 class="head">
      {{ t('hub.members.title') }}
      <span v-if="waiting" class="waiting" data-testid="hub-admin-members-waiting">{{ t('hub.members.waiting', { count: waiting }) }}</span>
    </h3>
    <p v-if="!rows.length" class="muted" data-testid="hub-admin-members-empty">{{ t('hub.members.empty') }}</p>
    <ul v-else class="list" data-testid="hub-admin-members-list">
      <li v-for="member in rows" :key="member.id" class="row" :data-status="member.status" :data-testid="`hub-admin-member-${member.id}`">
        <VIconButton
          v-if="hasDetails(member)"
          class="toggle"
          :class="{ open: open.has(member.id) }"
          :label="t('hub.members.details', { name: member.name })"
          :aria-expanded="open.has(member.id)"
          :data-testid="`hub-admin-member-details-${member.id}`"
          @click="toggle(member)"
        >
          <template #icon><ChevronRight :size="14" /></template>
        </VIconButton>
        <span v-tooltip="member.name" class="name vr-truncate">{{ member.id === me ? t('hub.members.you', { name: member.name }) : member.name }}</span>
        <VTag :value="t(`hub.members.status.${member.status}`)" :severity="member.status === 'pending' ? 'warn' : 'secondary'" rounded :data-testid="`hub-admin-member-status-${member.id}`" />
        <span v-if="member.status === 'pending' || member.status === 'approved'" v-tooltip="member.id === me ? t('hub.members.self') : undefined" class="controls">
          <VSelect
            :key="`${member.id}:${revision}`"
            :model-value="member.role"
            :options="roles"
            option-label="name"
            option-value="id"
            class="role"
            :placeholder="t('hub.members.approveAs')"
            :aria-label="t('hub.members.role', { name: member.name })"
            :disabled="busy.has(member.id) || member.id === me"
            :data-testid="`hub-admin-member-role-${member.id}`"
            @update:model-value="setRole(member, $event)"
          />
          <VButton
            :label="t('hub.members.revoke')"
            size="small"
            severity="danger"
            text
            :disabled="busy.has(member.id) || member.id === me"
            :data-testid="`hub-admin-member-revoke-${member.id}`"
            @click="askRevoke(member, $event)"
          />
        </span>
        <VMessage v-if="errors.get(member.id)" class="error" severity="error" :data-testid="`hub-admin-member-error-${member.id}`">{{ errors.get(member.id) }}</VMessage>
        <div v-if="open.has(member.id)" class="details" :data-testid="`hub-admin-member-detail-${member.id}`">
          <template v-if="member.identities?.length">
            <h4 class="sub">{{ t('hub.members.identities') }}</h4>
            <ul class="items">
              <li v-for="identity in member.identities" :key="`${identity.issuer}:${identity.subject}`" class="item">
                {{ t('hub.members.identity', { provider: identity.provider, who: identity.email || identity.name || identity.subject, linked: formatDate(identity.linked_at), seen: formatDate(identity.last_seen) }) }}
              </li>
            </ul>
          </template>
          <h4 class="sub">{{ t('hub.members.sessions') }}</h4>
          <p v-if="!member.sessions?.length" class="muted">{{ t('hub.members.noSessions') }}</p>
          <ul v-else class="items">
            <li v-for="session in member.sessions" :key="session.id" class="item" :data-testid="`hub-admin-session-${session.id}`">
              <span class="item-text">{{ t('hub.members.session', { label: session.label, used: formatDate(session.last_used), expires: formatDate(session.expires_at) }) }}</span>
              <VButton
                v-tooltip="t('hub.members.endSessionHint')"
                :label="t('hub.members.endSession')"
                size="small"
                severity="danger"
                text
                :disabled="busy.has(member.id)"
                :data-testid="`hub-admin-session-end-${session.id}`"
                @click="askRevoke(member, $event, session)"
              />
            </li>
          </ul>
        </div>
      </li>
    </ul>
    <ConfirmPopover
      ref="confirm"
      :question="revoking?.session ? t('hub.members.endSessionQuestion', { name: revoking.member.name, label: revoking.session.label }) : t('hub.members.revokeQuestion', { name: revoking?.member.name ?? '' })"
      :confirm-label="t(revoking?.session ? 'hub.members.endSession' : 'hub.members.revokeConfirm')"
      :busy="revoking ? busy.has(revoking.member.id) : false"
      :testid="revoking?.session ? 'hub-admin-session-end-confirm' : 'hub-admin-member-revoke-confirm'"
      @confirm="confirmRevoke"
      @cancel="revoking = null"
    />
  </section>
</template>

<style scoped>
.members {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-width: 0;
}

.head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: var(--vr-space-2);
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.waiting {
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
  color: var(--vr-status-feedback);
}

.muted {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.list {
  display: flex;
  flex-direction: column;
  max-height: 24rem;
  margin: 0;
  padding: 0;
  overflow-y: auto;
  list-style: none;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2) var(--vr-space-3);
  font-size: var(--vr-font-size-sm);
}

.row + .row {
  border-top: 1px solid var(--vr-color-border);
}

.row[data-status='revoked'] {
  color: var(--vr-color-text-muted);
}

.row[data-status='revoked'] .name {
  font-weight: 400;
  text-decoration: line-through;
}

.name {
  flex: 1 1 10rem;
  font-weight: 600;
}

.controls {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.role {
  flex: none;
  width: 12rem;
}

.error {
  flex: 1 0 100%;
}

.toggle :deep(svg) {
  transition: transform var(--vr-motion-base) var(--vr-motion-ease-standard);
}

.toggle.open :deep(svg) {
  transform: rotate(90deg);
}

.details {
  display: flex;
  flex: 1 0 100%;
  flex-direction: column;
  gap: var(--vr-space-1);
  padding-left: var(--vr-space-6);
}

.sub {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.items {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  margin: 0;
  padding: 0;
  list-style: none;
}

.item {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
}

.item-text {
  flex: 1 1 auto;
  min-width: 0;
}

.item > :not(.item-text) {
  flex-shrink: 0;
}
</style>
