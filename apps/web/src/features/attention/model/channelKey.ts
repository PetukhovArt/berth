import { useBerth } from '../../../entities/session';
import { connectorBase, projectOfRepo, remotes, repoRefOf } from '../../../entities/repo';
import { channelKeyOf } from '../../../entities/jira-issue';
import { useConnectors } from '../../../shared/api/connectors/api';

type MrBranch = { connector: string; project: string; source_branch: string; title: string };

export function useMrChannelKey(): (item: MrBranch) => string {
  const berth = useBerth();
  const { connectors } = useConnectors();
  return (item) => {
    const connector = connectors.value.find((candidate) => candidate.id === item.connector);
    const projects = berth ? [...berth.entities.value.projects.values()] : [];
    const local = connector ? projectOfRepo(repoRefOf(item, connectorBase(connector.base_url)), projects, remotes.value) : undefined;
    return channelKeyOf(local?.name ?? item.project, item.source_branch, item.title);
  };
}
