export type MenuLink = { kind: 'web'; url: string } | { kind: 'local'; path: string; line?: number; column?: number; hash?: string };

export type LinkOps = {
  parse: (raw: string) => MenuLink | null;
  text: (target: MenuLink) => string;
  open: (target: MenuLink, prefer: 'berth' | 'system') => Promise<void>;
};
