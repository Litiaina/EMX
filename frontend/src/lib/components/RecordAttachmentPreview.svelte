<script lang="ts">
  import type { FileAttachment } from '../api/domain';
  import { download, previewAttachment } from '../api/workspace';
  import { officeExtension } from '../office/formats';
  import { openRecordOffice } from '../office/launch';
  import FilePreview from './FilePreview.svelte';

  let { moduleUid, recordUid, file, onClose }:
    { moduleUid: string; recordUid: string; file: FileAttachment; onClose: () => void } = $props();
  let officeError = $state('');
  const save = () => download(`/mx/v1/records/${recordUid}/attachments/${file.uid}/download`, file.file_name);
  function openOffice() {
    if (!openRecordOffice(recordUid, file.uid, moduleUid)) officeError = 'Allow pop-ups to open this document in EMX Office.';
  }
</script>

<FilePreview fileName={file.file_name} fileReference={`record:${file.uid}`}
  load={() => previewAttachment(recordUid,file.uid,file.file_name,file.mime_type)}
  {onClose} onDownloadOriginal={save}
  officeActions={officeExtension(file.file_name) ? {
    open:openOffice, download:save,
    description:officeError || 'Open this attachment in EMX Office.'
  } : undefined}/>
