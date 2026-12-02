import { apiFile, apiJson, jsonRequest } from './client';
import type { FileAttachment } from './domain';
export type FileScope = 'own' | 'accessible';
export interface BrowserAccess { can_browse: boolean; can_export: boolean; scope: FileScope; revision?: number }
export interface BrowserFile {
  id: string; source: 'records' | 'drive' | 'collaboration' | 'assets'; file_name: string;
  folder: string; mime_type: string; size: number; created_at: number; current_version: boolean;
  rename_revision?: number | null;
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
export type BrowserFileKind = '' | 'document' | 'spreadsheet' | 'pdf' | 'image' | 'media';
export function browseFiles(query: {prefix: string; q: string; source: string; history: boolean; cursor?: string; flat?: boolean; kind?: BrowserFileKind}, signal?: AbortSignal) {
  const params = new URLSearchParams({prefix: query.prefix, q: query.q, source: query.source, history: String(query.history), limit: '50'});
  if (query.cursor) params.set('cursor', query.cursor);
  if (query.flat) params.set('flat', 'true');
  if (query.kind) params.set('kind', query.kind);
  return apiJson<BrowserPage>('/mx/v1/files?' + params, { signal });
}
export const recentBrowserFiles = (signal: AbortSignal) =>
  apiJson<BrowserPage>('/mx/v1/files?recent=true', { signal });
export const renameBrowserAttachment = (file: BrowserFile, name: string) =>
  apiJson<{ attachment: FileAttachment; record_revision: number }>(
    `/mx/v1/files/rename/${encodeURIComponent(file.id)}`,
    jsonRequest('PATCH', { name, base_revision: file.rename_revision }),
  );
export async function browserFileTicket(ids: string[], archive = false, signal?: AbortSignal) {
  const result = await apiJson<{url: string; expires_in_seconds: number}>('/mx/v1/files/tickets', { ...jsonRequest('POST', {ids, archive}), signal });
  // Never navigate to an untrusted/cross-origin URL supplied by an API proxy.
  if (!/^\/mx\/v1\/files\/media\/[a-f0-9-]{36}$/.test(result.url)) throw new Error('EMX returned an invalid download link.');
  return result;
}
export async function loadBrowserFilePreview(file: Pick<BrowserFile, 'id' | 'file_name' | 'size'>, signal?: AbortSignal) {
  if (/\.(docx?|docm|rtf|odt|xlsx?|xlsm|ods|pptx?|pptm|odp)$/i.test(file.file_name)) {
    const params = new URLSearchParams({ id: file.id, preview: 'true' });
    const { blob } = await apiFile('/mx/v1/files/content?' + params, { signal, maxAttempts: 1 });
    if (blob.type !== 'application/pdf' || await blob.slice(0, 5).text() !== '%PDF-') {
      throw new Error('The document converter did not return a PDF preview.');
    }
    return { blob, mimeType: 'application/pdf', fileName: file.file_name.replace(/\.[^.]+$/, '.pdf') };
  }

  // Confirm media admission before navigating the native viewer. Keep the
  // viewer on the range-capable URL so large originals stay streamed.
  const ticket = await browserFileTicket([file.id], false, signal);
  const url = ticket.url + '?preview=true';
  const response = await fetch(url, {
    signal: AbortSignal.any([AbortSignal.timeout(15_000), ...(signal ? [signal] : [])]),
    headers: file.size > 0 ? { Range: 'bytes=0-0' } : {},
    cache: 'no-store',
    referrerPolicy: 'no-referrer',
    redirect: 'error',
  });
  const mimeType = response.headers.get('content-type')?.split(';', 1)[0].trim().toLowerCase()
    || 'application/octet-stream';
  if (!response.ok) {
    const problem = mimeType === 'application/json' ? await response.json().catch(() => null) : null;
    if (mimeType !== 'application/json') await response.body?.cancel();
    throw new Error(typeof problem?.response === 'string'
      ? problem.response
      : `The file preview could not be loaded (HTTP ${response.status}).`);
  }
  await response.body?.cancel();
  if (/\.pdf$/i.test(file.file_name) && mimeType !== 'application/pdf') {
    throw new Error('The server did not return a PDF. Download the original to inspect it.');
  }
  return { url, fileName: file.file_name, mimeType };
}

export function fileSourceLink(file: BrowserFile): string {
  if (file.source === 'records' && file.module_uid && file.record_uid) return `#module/${encodeURIComponent(file.module_uid)}?record=${encodeURIComponent(file.record_uid)}`;
  if (file.source === 'drive' && file.drive_uid) return `#drive?item=${encodeURIComponent(file.drive_uid)}`;
  if (file.source === 'collaboration' && file.channel_uid) return `#collaboration?channel=${encodeURIComponent(file.channel_uid)}`;
  return '';
}
