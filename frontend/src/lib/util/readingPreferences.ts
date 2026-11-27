import type { ColumnPresentation, ColumnTone, FieldDefinition, JsonValue, ModuleReadingMap, ModuleReadingPreferences, RecordReadingLayout } from '../api/domain';
import { equal, optionDetails } from './formRules';

// A separate context is created per signed-in Workspace, never a global account cache.
export const moduleReadingContext = Symbol('mx.personal-module-reading');

export function fieldIsBold(preferences: ModuleReadingMap, moduleUid: string, fieldUid: string): boolean {
  return preferences[moduleUid || 'mx-default-records']?.bold_fields.includes(fieldUid) === true;
}

export function withBoldFields(preferences: ModuleReadingMap, moduleUid: string, fields: string[]): ModuleReadingMap {
  return updateReading(preferences, moduleUid, { bold_fields: [...new Set(fields)].sort() });
}

export function recordReadingLayout(preferences: ModuleReadingMap, moduleUid: string): RecordReadingLayout {
  return preferences[moduleUid || 'mx-default-records']?.layout === 'form' ? 'form' : 'table';
}

function updateReading(preferences: ModuleReadingMap, moduleUid: string, change: Partial<ModuleReadingPreferences>): ModuleReadingMap {
  const key = moduleUid || 'mx-default-records';
  const next = { ...preferences };
  const reading = { ...(next[key] ?? { bold_fields: [] }), ...change };
  if (!Object.keys(reading.columns || {}).length) delete reading.columns;
  if (reading.layout !== 'form') delete reading.layout;
  if (reading.bold_fields.length || reading.columns || reading.layout) next[key] = reading;
  else delete next[key];
  return next;
}

export function withRecordReadingLayout(preferences: ModuleReadingMap, moduleUid: string, layout: RecordReadingLayout): ModuleReadingMap {
  return updateReading(preferences, moduleUid, { layout });
}

const automaticTones = ['slate', 'blue', 'green', 'amber', 'violet', 'rose'] as const;
export const statusTones = [...automaticTones, 'red', 'teal'] as const;
export const columnTones: ColumnTone[] = ['auto', ...statusTones];

export function optionTone(field: FieldDefinition, value: JsonValue | undefined) {
  if (field.field_type !== 'select' || value == null) return undefined;
  const tone = optionDetails(field).find(option => equal(option.value, value))?.tone;
  return tone && statusTones.includes(tone) ? tone : undefined;
}
export function columnPresentation(preferences: ModuleReadingMap, moduleUid: string, field: {uid: string; field_type: string}): ColumnPresentation {
  return preferences[moduleUid || 'mx-default-records']?.columns?.[field.uid]
    || { style: ['select', 'boolean'].includes(field.field_type) ? 'badge' : 'text', tone: 'auto' };
}
// Stable category colors, not guessed business meanings. No raw HTML or arbitrary CSS.
export function columnTone(presentation: ColumnPresentation, value: unknown, fieldType: string, sharedTone?: Exclude<ColumnTone,'auto'>): ColumnTone | 'none' {
  if (presentation.tone !== 'auto') return columnTones.includes(presentation.tone) ? presentation.tone : 'slate';
  if (sharedTone) return sharedTone;
  if (presentation.style !== 'badge') return 'none';
  if (fieldType === 'boolean') return value === true ? 'green' : 'slate';
  let hash = 0;
  for (const character of String(value ?? '')) hash = (Math.imul(hash, 31) + character.codePointAt(0)!) >>> 0;
  return automaticTones[hash % automaticTones.length];
}

export function withColumnPresentation(preferences: ModuleReadingMap, moduleUid: string, columns: Record<string, ColumnPresentation>): ModuleReadingMap {
  return updateReading(preferences, moduleUid, { columns });
}
