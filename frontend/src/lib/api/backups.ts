import { apiJson, jsonRequest } from './client';
import type { UpdateOperation } from './updates';

export interface BackupStatus {
  configured: boolean;
  busy?: boolean;
  scheduled_utc_hour?: number | null;
  operation?: UpdateOperation | null;
  history?: UpdateOperation[];
}

export function listBackups(signal?: AbortSignal) {
  return apiJson<BackupStatus>('/mx/v1/admin/backups', { signal, cache: 'no-store', timeoutMs: 5000, maxAttempts: 1 });
}

export function createBackup(operation_uid: string) {
  return apiJson<{ operation_uid: string }>('/mx/v1/admin/backups', {
    ...jsonRequest('POST', { operation_uid }),
    timeoutMs: 10000,
    maxAttempts: 1,
  });
}
