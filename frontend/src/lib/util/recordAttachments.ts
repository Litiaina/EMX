import type { FieldDefinition, JsonValue, MxRecord } from '../api/domain';
import { fieldState } from './formRules';

export function visibleRecordAttachments(
  record: MxRecord | null | undefined, fields: FieldDefinition[], allowed: boolean,
  values: Record<string, JsonValue> = record?.values ?? {}
) {
  if (!record || !allowed) return [];
  const visibleFields = new Set(fields.filter(field =>
    field.active && field.field_type === 'attachments' && !record.restricted_fields?.includes(field.key) &&
    fieldState(field, values).visible).map(field => field.uid));
  return record.attached_files.filter(file => !file.attachment_field_uid || visibleFields.has(file.attachment_field_uid));
}

export function attachmentSearchTerms(query: string) {
  return query.trim().toLowerCase().split(/\s+/).filter(Boolean);
}

export function matchesAttachmentName(name: string, terms: string[]) {
  const filename = name.toLowerCase();
  return terms.every(term => filename.includes(term));
}
