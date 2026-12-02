<script lang="ts">
  import type {PreviewFile} from '../api/fileLinks';
  import {driveDownload, drivePreview} from '../api/drive';
  import {download, prepareMessageFilePreview, previewAttachment} from '../api/workspace';
  import {officeExtension} from '../office/formats';
  import {openMessageOffice, openOffice, openRecordOffice} from '../office/launch';
  import FilePreview from './FilePreview.svelte';

  let {file, locationHref, onClose, fixedVersion = false}: {
    file: PreviewFile;
    locationHref: string;
    onClose: () => void;
    fixedVersion?: boolean;
  } = $props();

  let officeError = $state('');
  const office = $derived(officeExtension(file.original_file_name || file.file_name));

  function load(signal?: AbortSignal) {
    if (file.source === 'drive' && file.drive_uid) {
      return drivePreview({uid: file.drive_uid, name: file.file_name}, file.file_uid, signal);
    }
    if (file.source === 'records' && file.record_uid) {
      return previewAttachment(file.record_uid, file.file_uid, file.file_name, file.mime_type, signal);
    }
    return prepareMessageFilePreview(file.file_uid, file.file_name, signal);
  }

  function downloadOriginal() {
    if (file.source === 'drive' && file.drive_uid) {
      return driveDownload({uid: file.drive_uid, name: file.file_name}, file.file_uid);
    }
    const target = encodeURIComponent(file.file_uid);
    return download(file.record_uid
      ? `/mx/v1/records/${encodeURIComponent(file.record_uid)}/attachments/${target}/download`
      : `/mx/v1/collaboration/files/${target}/download`, file.file_name);
  }

  async function downloadOfficeOriginal() {
    try { await downloadOriginal(); }
    catch (reason) { officeError = reason instanceof Error ? reason.message : 'Could not download the original.'; }
  }

  function launchOffice() {
    const opened = file.source === 'drive' && file.drive_uid ? openOffice({uid: file.drive_uid})
      : file.record_uid && file.module_uid ? openRecordOffice(file.record_uid, file.file_uid, file.module_uid)
      : openMessageOffice(file.file_uid);
    if (opened) onClose();
    else officeError = 'Allow pop-ups to open this document in EMX Office.';
  }
</script>

<FilePreview fileName={file.file_name} fileReference={file.uid} {load} {onClose} {locationHref} onDownloadOriginal={downloadOriginal}
  officeActions={office && !(fixedVersion && file.source === 'drive') ? {
    open: launchOffice,
    download: () => void downloadOfficeOriginal(),
    description: officeError || 'Open this document in a new tab and keep your search here.',
  } : undefined}
/>
