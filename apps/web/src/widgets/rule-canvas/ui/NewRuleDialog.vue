<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { newRuleAst, RULE_TEMPLATES, type RuleAst, type RuleHub, type RuleTemplate } from '../../../entities/rule';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VDialog, VInputText, VSelect, VSelectButton } from '../../../shared/ui/kit';
import FormField from './FormField.vue';

type Workspace = { id: string; name: string };

const PERSONAL = 'personal';

const props = defineProps<{ workspaces: readonly Workspace[]; mayTeam: boolean }>();
const emit = defineEmits<{ create: [hub: RuleHub, ast: RuleAst] }>();
const visible = defineModel<boolean>('visible', { required: true });
const { t } = useI18n();

const template = shallowRef<RuleTemplate>('schedule');
const scope = shallowRef(PERSONAL);
const name = shallowRef('');

watch(visible, (open) => {
  if (!open) return;
  template.value = 'schedule';
  scope.value = PERSONAL;
  name.value = '';
});
watch(template, (value) => {
  if (value === 'webhook') scope.value = PERSONAL;
});

const templates = computed(() => RULE_TEMPLATES.map((value) => ({ value, label: t(`rules.create.template.${value}`), testId: `rule-new-template-${value}` })));
const scopes = computed(() => [
  { value: PERSONAL, label: t('rules.personal'), sub: '', disabled: false },
  ...props.workspaces.map((workspace) => {
    const why = template.value === 'webhook' ? t('rules.create.webhookPersonal') : props.mayTeam ? '' : t('rules.create.noTeamRight');
    return { value: `workspace:${workspace.id}`, label: t('rules.create.workspace', { name: workspace.name }), sub: why, disabled: why !== '' };
  }),
]);
const ready = computed(() => name.value.trim() !== '');

function create() {
  if (!ready.value) return;
  const hub: RuleHub = scope.value === PERSONAL ? 'personal' : 'team';
  emit('create', hub, newRuleAst(template.value, name.value.trim(), scope.value, Date.now()));
  visible.value = false;
}
</script>

<template>
  <VDialog v-model:visible="visible" modal :header="t('rules.create.title')" :style="{ width: '480px', maxWidth: '95vw' }" :draggable="false">
    <form class="form" data-testid="rule-new-dialog" @submit.prevent="create">
      <FormField :label="t('rules.create.templateLabel')">
        <VSelectButton v-model="template" :options="templates" :label="t('rules.create.templateLabel')" data-testid="rule-new-template" />
      </FormField>
      <FormField :label="t('rules.edit.rule.scope')" :hint="t('rules.edit.rule.scopeHint')" input-id="rule-new-scope">
        <VSelect v-model="scope" data-field-grow input-id="rule-new-scope" :options="scopes" option-label="label" option-value="value" option-disabled="disabled" data-testid="rule-new-scope">
          <template #option="{ option }">
            <span class="option">
              <span>{{ option.label }}</span>
              <span v-if="option.sub" class="sub">{{ option.sub }}</span>
            </span>
          </template>
        </VSelect>
      </FormField>
      <FormField :label="t('rules.edit.rule.name')" input-id="rule-new-name">
        <VInputText id="rule-new-name" v-model="name" autofocus data-testid="rule-new-name" />
      </FormField>
      <p class="muted">{{ t(`rules.create.how.${template}`) }}</p>
      <p class="muted">{{ t('rules.create.draftNote') }}</p>
      <DialogActions :confirm-label="t('rules.create.confirm')" :disabled="!ready" submit focus="none" cancel-testid="rule-new-cancel" confirm-testid="rule-new-create" @cancel="visible = false" />
    </form>
  </VDialog>
</template>

<style scoped>
.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.option {
  display: flex;
  flex-direction: column;
}

.sub,
.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}
</style>
