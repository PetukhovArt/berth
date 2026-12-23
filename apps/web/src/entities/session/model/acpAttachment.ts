export type AcpAttachment = { Image: { blob: string; mime: string; name: string } } | { File: { blob: string; mime: string; name: string } } | { WorktreeFile: { path: string } };
