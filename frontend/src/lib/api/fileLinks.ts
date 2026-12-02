import { apiJson } from './client';
import type { WorkspaceSearchFile } from './domain';

export type PreviewFile = Pick<WorkspaceSearchFile,
  'uid' | 'source' | 'file_uid' | 'file_name' | 'original_file_name' | 'mime_type' |
  'module_uid' | 'record_uid' | 'drive_uid'>;
export type LinkedFile =
  | { source: 'assets'; file_name: string; size: number }
  | PreviewFile;

export function fileLinkId(hash: string): string | null {
  const params = hash.startsWith('#file?') ? new URLSearchParams(hash.slice(6)) : null;
  const id = params?.get('id');
  if (!id || id.length > 300 || !/^(?:(?:record|drive|message):[a-zA-Z0-9_-]+|asset:[a-zA-Z0-9_-]+:[a-zA-Z0-9_-]+:\d+)$/.test(id)) return null;
  return id;
}

export function fileLinkHash(id: string): string {
  return '#file?' + new URLSearchParams({ id });
}

export function fileLinkHref(id: string): string {
  const url = new URL(location.href);
  url.search = '';
  url.hash = fileLinkHash(id);
  return url.href;
}

export function sameWorkspaceFileLink(text: string): string | undefined {
  if (!text.includes('#file?')) return;
  if (fileLinkId(text)) return text;
  try {
    const url = new URL(text, location.href);
    if (url.origin === location.origin && url.pathname === location.pathname
        && !url.search && !url.username && !url.password && fileLinkId(url.hash)) {
      return url.hash;
    }
  } catch { /* Leave malformed links as ordinary chat text. */ }
}

export function resolveFileLink(id: string, signal: AbortSignal) {
  return apiJson<LinkedFile>('/mx/v1/files/link/' + encodeURIComponent(id), { signal });
}
