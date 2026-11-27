import type { FieldDefinition, FileAttachment, MxRecord } from '../api/domain';
import { fieldState } from './formRules';

export const recordPhotoAccept = 'image/png,image/jpeg,image/webp,image/gif,.png,.jpg,.jpeg,.webp,.gif';
export const recordPhotoMaxBytes = 5 * 1024 * 1024;

const imageTypes = new Set(['image/png', 'image/jpeg', 'image/webp', 'image/gif']);

export function isRecordPhotoField(field: FieldDefinition): boolean {
  return field.field_type === 'attachments' && field.config.profile_photo === true;
}

export function isRecordPhotoFile(file: File): boolean {
  return imageTypes.has(file.type) || /\.(png|jpe?g|webp|gif)$/i.test(file.name);
}

export function recordPhotoFile(record: MxRecord, field?: FieldDefinition): FileAttachment | undefined {
  if (!field || record.restricted_fields?.includes(field.key) || !fieldState(field, record.values).visible) return;
  return record.attached_files.find(file => file.attachment_field_uid === field.uid && imageTypes.has(file.mime_type));
}
