import { computed, shallowRef } from 'vue';
import { listOtherMachines, type Isolation, type Machine } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';

const THIS_MACHINE = '';
export const ANY_WITH_LABELS = '*';
const CONTAINER_LABEL = 'isolation:container';

export function useWhere() {
  const machines = shallowRef<Machine[]>([]);
  void listOtherMachines()
    .then((list) => (machines.value = list))
    .catch(() => undefined);
  const chosen = shallowRef(THIS_MACHINE);
  const labels = shallowRef('');
  const isolation = shallowRef<Isolation>('host');
  const shown = computed(() => machines.value.length > 0);
  const options = computed(() => [
    { label: t('agents.newSession.where.thisMachine'), value: THIS_MACHINE },
    ...machines.value.map((machine) => ({ label: machine.name, value: machine.name })),
    { label: t('agents.newSession.where.anyWithLabels'), value: ANY_WITH_LABELS },
  ]);
  const isolations = computed(() => [
    { label: t('agents.newSession.where.host'), value: 'host' },
    { label: t('agents.newSession.where.container'), value: 'container' },
  ]);
  const remote = computed(() => shown.value && chosen.value !== THIS_MACHINE);
  const machine = computed(() => machines.value.find((item) => item.name === chosen.value) ?? null);
  const notice = computed(() => {
    const named = machine.value;
    if (!remote.value || !named) return null;
    if (isolation.value === 'container' && !named.labels.includes(CONTAINER_LABEL)) return { severity: 'error' as const, text: t('agents.newSession.where.noContainer', { machine: named.name }) };
    if (!named.live) return { severity: 'warn' as const, text: t('agents.newSession.where.offline', { machine: named.name }) };
    return null;
  });
  const target = () =>
    machine.value
      ? { machine: machine.value.name }
      : {
          label: labels.value
            .split(/[\s,]+/)
            .map((label) => label.trim())
            .filter(Boolean),
        };
  return { shown, options, isolations, chosen, labels, isolation, remote, notice, target };
}
