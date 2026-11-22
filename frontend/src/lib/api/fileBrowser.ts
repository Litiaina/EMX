import { apiJson, jsonRequest } from './client';
export type FileScope = 'own' | 'accessible';
export interface BrowserAccess { can_browse: boolean; can_export: boolean; scope: FileScope; revision?: number }
export interface BrowserFile {
  id: string; source: 'records' | 'drive' | 'collaboration' | 'assets'; file_name: string;
  folder: string; mime_type: string; size: number; created_at: number; current_version: boolean;
  record_uid: string | null; module_uid: string | null; drive_uid: string | null; channel_uid: string | null;
}
export type BrowserEntry = { kind: 'folder'; name: string; prefix: string } | { kind: 'file'; file: BrowserFile };
export interface BrowserPage { entries: BrowserEntry[]; next_cursor: string | null; can_export: boolean; scope: FileScope; labels?: Record<string,string> }
export interface BrowserPolicy { revision: number; enabled: boolean; scope: FileScope; browse_levels: number[]; export_levels: number[] }
export interface BrowserGrant { can_browse: boolean; can_export: boolean; scope: FileScope }
export interface BrowserSettings { policy: BrowserPolicy; grants: (BrowserGrant & { user_uid: string; name: string; email: string })[] }
export const fileBrowserAccess = (signal?: AbortSignal) => apiJson<BrowserAccess>('/mx/v1/files/access', { signal });
export const fileBrowserSettings = () => apiJson<BrowserSettings>('/mx/v1/files/policy');
export const saveFileBrowserSettings = (policy: BrowserPolicy) => apiJson<BrowserSettings>('/mx/v1/files/policy', jsonRequest('PUT', policy));
export const saveFileBrowserGrant = (uid: string, revision: number, grant: BrowserGrant | null) => apiJson('/mx/v1/files/grants/' + encodeURIComponent(uid), jsonRequest('PUT', { revision, grant }));
export function browseFiles(query: {prefix: string; q: string; source: string; history: boolean; cursor?: string}, signal?: AbortSignal) {
  const params = new URLSearchParams({prefix: query.prefix, q: query.q, source: query.source, history: String(query.history), limit: '50'});
  if (query.cursor) params.set('cursor', query.cursor);
  return apiJson<BrowserPage>('/mx/v1/files?' + params, { signal });
}
export async function browserFileTicket(ids: string[], archive = false) {
  const result = await apiJson<{url: string; expires_in_seconds: number}>('/mx/v1/files/tickets', jsonRequest('POST', {ids, archive}));
  // Never navigate to an untrusted/cross-origin URL supplied by an API proxy.
  if (!/^\/mx\/v1\/files\/media\/[a-f0-9-]{36}$/.test(result.url)) throw new Error('Origin returned an invalid download link.');
  return result;
}
export function fileSourceLink(file: BrowserFile): string {
  if (file.source === 'records' && file.module_uid && file.record_uid) return `#module/${encodeURIComponent(file.module_uid)}?record=${encodeURIComponent(file.record_uid)}`;
  if (file.source === 'drive' && file.drive_uid) return `#drive?item=${encodeURIComponent(file.drive_uid)}`;
  if (file.source === 'collaboration' && file.channel_uid) return `#collaboration?channel=${encodeURIComponent(file.channel_uid)}`;
  return '';
}
