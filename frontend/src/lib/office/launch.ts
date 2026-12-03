import type { DriveItem } from '../api/drive';
import { officeExtension, officePresentation } from './formats';
import { rememberOfficeAppearance } from './appearance';
function launchOffice(path: string, params: URLSearchParams): boolean {
  rememberOfficeAppearance();
  const theme = document.documentElement.dataset.theme;
  if (theme) params.set('theme', theme);
  // The fragment carries appearance and document location. The new tab
  // inherits same-origin session storage, which carries authentication.
  return !!window.open(`/office/${path}#${params}`, '_blank');
}
export function openMessageOffice(fileUid: string): boolean {
  // Older Office service workers cache index.html even while online. A new
  // public entry path cannot accidentally load that pre-attachment shell.
  return launchOffice('attachment.html', new URLSearchParams({message_file:fileUid}));
}
export function openRecordOffice(recordUid: string, attachmentUid: string, moduleUid: string): boolean {
  return launchOffice('attachment.html', new URLSearchParams({record:recordUid,attachment:attachmentUid,module:moduleUid}));
}
export const canOpenOffice = (item: DriveItem) => item.kind === 'file' && !item.trashed_at && !!officeExtension(item.original_file_name || item.name);
export const canEditOffice = (item: DriveItem) => canOpenOffice(item) && !['viewer','guest'].includes(item.permission) && !officePresentation(officeExtension(item.original_file_name || item.name));
export function openOffice(item: Pick<DriveItem, 'uid'>): boolean {
  return launchOffice('index.html', new URLSearchParams({file:item.uid}));
}
