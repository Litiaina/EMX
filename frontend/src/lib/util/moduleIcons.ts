export const MODULE_ICON_OPTIONS = [
  { value: 'file-text', label: 'Document' },
  { value: 'folder', label: 'Folder' },
  { value: 'inbox', label: 'Inbox' },
  { value: 'clipboard-list', label: 'Checklist' },
  { value: 'database', label: 'Database' },
  { value: 'users', label: 'People' },
  { value: 'building-2', label: 'Office' },
  { value: 'briefcase-business', label: 'Work' },
  { value: 'calendar-days', label: 'Calendar' },
  { value: 'package', label: 'Inventory' },
  { value: 'landmark', label: 'Institution' },
  { value: 'scale', label: 'Legal' },
  { value: 'heart-pulse', label: 'Health' },
  { value: 'graduation-cap', label: 'Education' },
  { value: 'shield-check', label: 'Compliance' },
  { value: 'wrench', label: 'Operations' },
  { value: 'badge-check', label: 'Verified' },
  { value: 'circle-x', label: 'Decisions' },
  { value: 'contact', label: 'Directory' },
  { value: 'workflow', label: 'Workflow' },
  { value: 'chart-no-axes-column', label: 'Reports' },
  { value: 'wallet', label: 'Finance' },
  { value: 'ticket', label: 'Tickets' },
  { value: 'truck', label: 'Logistics' },
  { value: 'timer', label: 'Timekeeping' },
] as const;

export type ModuleIconName = typeof MODULE_ICON_OPTIONS[number]['value'];

export function normaliseModuleIcon(value: string | null | undefined) {
  const icon = value?.trim().toLowerCase();
  // Early Origin previews truncated persisted identifiers at 12 characters.
  return MODULE_ICON_OPTIONS.find(option => option.value === icon)?.value
    ?? (icon?.length === 12 ? MODULE_ICON_OPTIONS.find(option => option.value.startsWith(icon))?.value : undefined)
    ?? 'file-text';
}
