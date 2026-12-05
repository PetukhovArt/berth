import { t } from '../../../shared/lib/i18n/i18n';
import { sandboxReason, type HubAdmin, type HubAuditEntry } from '../../../entities/session';

type Detail = { before: unknown; after: unknown };

function parseDetail(value: unknown): Detail {
  if (typeof value !== 'object' || value === null) return { before: null, after: null };
  const record = value as Record<string, unknown>;
  return { before: record.before ?? null, after: record.after ?? null };
}

function field(value: unknown, key: string): unknown {
  return typeof value === 'object' && value !== null ? (value as Record<string, unknown>)[key] : undefined;
}

function roleName(value: unknown, admin: HubAdmin): string | null {
  if (typeof value === 'string') return admin.roles.find((role) => role.id === value)?.name ?? value;
  const name = field(value, 'name');
  if (typeof name === 'string') return name;
  const role = field(value, 'role');
  return role === undefined || role === value ? null : roleName(role, admin);
}

function linkEnds(target: string): { provider: string; consumer: string } {
  const [provider = target, consumer = ''] = target.split('->');
  return { provider, consumer };
}

export function auditSentence(entry: HubAuditEntry, admin: HubAdmin): string {
  const actor = entry.actor_name || entry.actor;
  const detail = parseDetail(entry.detail);
  const roleOf = (id: string) => admin.roles.find((role) => role.id === id)?.name ?? roleName(detail.after, admin) ?? roleName(detail.before, admin) ?? id;
  const memberOf = (id: string) => admin.members.find((member) => member.id === id)?.name ?? id;
  switch (entry.action) {
    case 'role.saved':
      return t(detail.before === null ? 'hub.audit.roleCreated' : 'hub.audit.roleSaved', { actor, role: roleOf(entry.target) });
    case 'role.deleted':
      return t('hub.audit.roleDeleted', { actor, role: roleName(detail.before, admin) ?? entry.target });
    case 'member.role': {
      const role = roleName(detail.after, admin) ?? '';
      return t(detail.before === null || roleName(detail.before, admin) === null ? 'hub.audit.memberApproved' : 'hub.audit.memberRole', { actor, member: memberOf(entry.target), role });
    }
    case 'member.revoked':
      return t('hub.audit.memberRevoked', { actor, member: memberOf(entry.target) });
    case 'channel.deleted':
      return t('hub.audit.channelDeleted', { actor, channel: entry.target });
    case 'hub.migrated':
      return t('hub.audit.migrated');
    case 'member.signed_up':
      return t('hub.audit.memberSignedUp', { member: memberOf(entry.target), provider: String(field(entry.detail, 'provider') ?? '') });
    case 'identity.linked':
      return t('hub.audit.identityLinked', { member: memberOf(entry.target), provider: String(field(entry.detail, 'provider') ?? '') });
    case 'identity.unlinked':
      return t('hub.audit.identityUnlinked', { member: memberOf(entry.target) });
    case 'session.revoked': {
      const owner = field(entry.detail, 'member');
      const member = typeof owner === 'string' ? memberOf(owner) : entry.target;
      return field(entry.detail, 'reason') === undefined ? t('hub.audit.sessionRevoked', { actor, member }) : t('hub.audit.sessionReused', { member });
    }
    case 'rule.published':
      return t('hub.audit.rulePublished', { actor, rule: String(field(detail.after, 'name') ?? entry.target) });
    case 'rule.deleted':
      return t('hub.audit.ruleDeleted', { actor, rule: String(field(detail.before, 'name') ?? entry.target) });
    case 'rule.approved':
      return t('hub.audit.ruleApproved', { actor, rule: String(field(detail.after, 'name') ?? entry.target) });
    case 'rule.disabled':
      return t('hub.audit.ruleDisabled', { actor, rule: String(field(detail.after, 'name') ?? entry.target) });
    case 'rule.enabled':
      return t('hub.audit.ruleEnabled', { actor, rule: String(field(detail.after, 'name') ?? entry.target) });
    case 'workspace.saved':
      return t(detail.before === null ? 'hub.audit.workspaceCreated' : 'hub.audit.workspaceSaved', { actor, workspace: String(field(detail.after, 'name') ?? entry.target) });
    case 'workspace.removed':
      return t('hub.audit.workspaceRemoved', { actor, workspace: String(field(detail.before, 'name') ?? entry.target) });
    case 'project.assigned': {
      const workspace = field(detail.after, 'workspace');
      return typeof workspace === 'string' ? t('hub.audit.projectAssigned', { actor, project: entry.target, workspace }) : t('hub.audit.projectUnassigned', { actor, project: entry.target });
    }
    case 'workspace.linked':
      return t(field(detail.after, 'work') === true ? 'hub.audit.workspaceLinkedWork' : 'hub.audit.workspaceLinked', { actor, ...linkEnds(entry.target) });
    case 'workspace.unlinked':
      return t('hub.audit.workspaceUnlinked', { actor, ...linkEnds(entry.target) });
    case 'namespace.claimed':
      return t('hub.audit.namespaceClaimed', { actor, namespace: entry.target });
    case 'namespace.released':
      return t('hub.audit.namespaceReleased', { actor, namespace: entry.target });
    case 'store.committed': {
      const paths = field(entry.detail, 'paths');
      return t('hub.audit.storeCommitted', { actor, count: Array.isArray(paths) ? paths.length : 0 });
    }
    case 'store.pushed': {
      const paths = field(entry.detail, 'paths');
      return t('hub.audit.storePushed', { actor, ref: entry.target, count: Array.isArray(paths) ? paths.length : 0 });
    }
    case 'store.proposed': {
      const paths = field(entry.detail, 'paths');
      const agent = field(entry.detail, 'agent');
      return t('hub.audit.storeProposed', { actor, agent: typeof agent === 'string' ? memberOf(agent) : '', branch: entry.target, count: Array.isArray(paths) ? paths.length : 0 });
    }
    case 'store.approved': {
      const paths = field(entry.detail, 'paths');
      return t('hub.audit.storeApproved', { actor, branch: String(field(entry.detail, 'branch') ?? entry.target), count: Array.isArray(paths) ? paths.length : 0 });
    }
    case 'machine.registered':
      return t('hub.audit.machineRegistered', { actor, machine: String(field(entry.detail, 'name') ?? entry.target) });
    case 'machine.changed': {
      const name = field(detail.after, 'name');
      if (typeof name === 'string') return t('hub.audit.machineRenamed', { actor, before: String(field(detail.before, 'name') ?? entry.target), machine: name });
      return t(field(detail.after, 'team') === true ? 'hub.audit.machineTeam' : 'hub.audit.machineTeamOff', { actor, machine: entry.target });
    }
    case 'machine.removed':
      return t('hub.audit.machineRemoved', { actor, machine: String(field(entry.detail, 'name') ?? entry.target) });
    case 'agent.placed':
      return t('hub.audit.agentPlaced', { actor, machine: String(field(entry.detail, 'machine_name') ?? field(entry.detail, 'machine') ?? ''), project: String(field(entry.detail, 'project') ?? '') });
    case 'sandbox.created':
      return t('hub.audit.sandboxCreated', { actor, machine: entry.target, provider: String(field(entry.detail, 'provider') ?? '') });
    case 'sandbox.destroyed':
      return t('hub.audit.sandboxDestroyed', { machine: entry.target, minutes: Number(field(entry.detail, 'minutes') ?? 0), reason: sandboxReason(String(field(entry.detail, 'reason') ?? '')) });
    default:
      return t('hub.audit.unknown', { actor, action: entry.action, target: entry.target });
  }
}
