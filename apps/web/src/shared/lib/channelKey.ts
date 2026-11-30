const TRACKER_KEY = /[A-Z][A-Z0-9]+-\d+/;

export function issueKeyOf(...texts: readonly string[]): string {
  for (const text of texts) {
    const key = TRACKER_KEY.exec(text.toUpperCase())?.[0];
    if (key) return key;
  }
  return '';
}

export function channelKeyOf(project: string, branch: string, ...texts: readonly string[]): string {
  return issueKeyOf(branch, ...texts) || `${project}/${branch}`;
}

export function channelFitsWorktree(channel: string, project: string, branch: string): boolean {
  if (issueKeyOf(channel) === channel.toUpperCase()) return branch.toUpperCase().includes(channel.toUpperCase());
  return channel.toLowerCase() === channelKeyOf(project, branch).toLowerCase();
}
