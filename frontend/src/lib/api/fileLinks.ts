import { apiJson } from './client';
import type { WorkspaceSearchFile } from './domain';

export type PreviewFile = Pick<WorkspaceSearchFile,
  'uid' | 'source' | 'file_uid' | 'file_name' | 'original_file_name' | 'mime_type' |
  'module_uid' | 'record_uid' | 'drive_uid'>;
export type LinkedFile =
  | { source: 'assets'; file_name: string; size: number }
  | (PreviewFile & { size?: number });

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
  const relativeId = fileLinkId(text);
  if (relativeId) return fileLinkHash(relativeId);
  try {
    const url = new URL(text, location.href);
    const id = fileLinkId(url.hash);
    if (url.origin === location.origin && url.pathname === location.pathname
        && !url.search && !url.username && !url.password && id) {
      return fileLinkHash(id);
    }
  } catch { /* Leave malformed links as ordinary chat text. */ }
}

export function fileLinkSegments(body: string): {text: string; href?: string}[] {
  if (!body.includes('#file?')) return [{text: body}];
  return body.split(/(\s+)/).filter(Boolean).map(text => ({text, href: sameWorkspaceFileLink(text)}));
}

export function resolveFileLink(id: string, signal: AbortSignal) {
  return apiJson<LinkedFile>('/mx/v1/files/link/' + encodeURIComponent(id), { signal });
}
