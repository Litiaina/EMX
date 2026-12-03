<script lang="ts">
  import type { FileAttachment } from '../api/domain';
  import { download, previewAttachment } from '../api/workspace';
  import { officeExtension } from '../office/formats';
  import { openRecordOffice } from '../office/launch';
  import FilePreview from './FilePreview.svelte';

  let { moduleUid, recordUid, file, files, onSelect, onClose }:
    { moduleUid: string; recordUid: string; file: FileAttachment; files: FileAttachment[];
      onSelect: (uid: string) => void; onClose: () => void } = $props();
  const navigationItems = $derived(files.map(item => ({
    key: item.uid, name: item.file_name, detail: item.attachment_field_label || undefined
  })));
  let officeError = $state('');
  $effect.pre(() => { file.uid; officeError = ''; });
  const save = () => download(`/mx/v1/records/${recordUid}/attachments/${file.uid}/download`, file.file_name);
  function openOffice() {
    if (!openRecordOffice(recordUid, file.uid, moduleUid)) officeError = 'Allow pop-ups to open this document in EMX Office.';
  }
</script>

<FilePreview fileName={file.file_name} fileKey={file.uid} fileReference={`record:${file.uid}`}
  load={signal => previewAttachment(recordUid,file.uid,file.file_name,file.mime_type,signal)}
  {navigationItems} activeIndex={files.findIndex(item => item.uid === file.uid)} onNavigate={index => onSelect(files[index].uid)}
  {onClose} onDownloadOriginal={save}
  officeActions={officeExtension(file.file_name) ? {
    open:openOffice, download:save,
    description:officeError || 'Open this attachment in EMX Office.'
  } : undefined}/>
