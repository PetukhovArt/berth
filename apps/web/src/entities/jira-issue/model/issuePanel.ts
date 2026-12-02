import { useDock, type PanelSpec } from '../../../shared/model/dock';

export const issuePanelId = (connector: string, key: string) => `jira:${connector}/${key}`;

const issuePanel = (connector: string, key: string): PanelSpec => ({ id: issuePanelId(connector, key), component: 'issue', title: key, params: { connector, key } });

export function reviveIssue(id: string): PanelSpec | undefined {
  const match = /^jira:([^/]+)\/(.+)$/.exec(id);
  return match?.[1] && match[2] ? issuePanel(match[1], match[2]) : undefined;
}

export function openIssue(connector: string, key: string, split = false): void {
  useDock().openPanel(issuePanel(connector, key), split);
}
