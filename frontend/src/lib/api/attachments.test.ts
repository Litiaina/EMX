import { beforeEach, describe, expect, it, vi } from 'vitest';
vi.mock('./client', () => ({apiUpload: vi.fn(), apiFile: vi.fn(), apiJson: vi.fn(), jsonRequest: vi.fn()}));
import { apiUpload } from './client';
import { uploadAttachments, uploadMessageFile } from './workspace';

describe('native record attachment transfer identity', () => {
  beforeEach(() => vi.clearAllMocks());
  it('sends revision and a UUID before files without changing the endpoint or field names', async () => {
    const file = new File(['contents'], 'notes.txt', {type: 'text/plain'});
    await uploadAttachments('record/a', 'field b', [file], 7);
    const [path, body] = vi.mocked(apiUpload).mock.calls[0];
    expect(path).toBe('/mx/v1/records/record%2Fa/attachments/fields/field%20b');
    const form = body as FormData;
    expect([...form.keys()]).toEqual(['base_revision', 'operation_uid', 'files']);
    expect(form.get('base_revision')).toBe('7');
    expect(form.get('operation_uid')).toMatch(/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i);
    expect(form.get('files')).toBe(file);
  });
  it('retains an explicitly supplied identity on an exact retry', async () => {
    const operation = '51b8c229-fdc8-4fde-92ee-ecc4599d458e';
    const file = new File(['contents'], 'notes.txt');
    await uploadAttachments('r', 'f', [file], 4, undefined, operation);
    await uploadAttachments('r', 'f', [file], 4, undefined, operation);
    for (const [,body] of vi.mocked(apiUpload).mock.calls) {
      expect((body as FormData).get('operation_uid')).toBe(operation);
      expect((body as FormData).get('base_revision')).toBe('4');
    }
  });
});

describe('native Collaboration transfer identity', () => {
  beforeEach(() => vi.clearAllMocks());
  it('places the operation before the single file and preserves the existing endpoint', async () => {
    const file = new File(['message file'], 'notes.txt');
    await uploadMessageFile('message/a', file);
    const [path, body] = vi.mocked(apiUpload).mock.calls[0];
    expect(path).toBe('/mx/v1/collaboration/messages/message%2Fa/files');
    expect([...(body as FormData).keys()]).toEqual(['operation_uid', 'file']);
    expect((body as FormData).get('operation_uid')).toMatch(/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i);
    expect((body as FormData).get('file')).toBe(file);
  });
  it('allows exact retries to retain their original operation identity', async () => {
    const file = new File(['message file'], 'notes.txt');
    const operation = '7d7ff041-5498-4650-94b3-bc26f067843b';
    await uploadMessageFile('m', file, undefined, operation);
    await uploadMessageFile('m', file, undefined, operation);
    expect(vi.mocked(apiUpload).mock.calls.map(([,form]) => (form as FormData).get('operation_uid'))).toEqual([operation, operation]);
  });
});
