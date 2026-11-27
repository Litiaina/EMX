<script lang="ts">
  import { getContext } from 'svelte';
  import { writable, type Writable } from 'svelte/store';
  import Download from '@lucide/svelte/icons/download';
  import FileText from '@lucide/svelte/icons/file-text';
  import Paperclip from '@lucide/svelte/icons/paperclip';
  import type { FieldDefinition, FileAttachment, ModuleReadingMap, MxRecord } from '../api/domain';
  import type { RecordSection } from '../api/moduleViews';
  import { download } from '../api/workspace';
  import { fieldState } from '../util/formRules';
  import { recordFieldText } from '../util/moduleViews';
  import { columnPresentation, columnTone, fieldIsBold, moduleReadingContext, optionTone } from '../util/readingPreferences';

  let { record, fields, moduleUid, sections = [], canAttachments, onPreview }:
    { record: MxRecord; fields: FieldDefinition[]; moduleUid: string; sections?: RecordSection[];
      canAttachments: boolean; onPreview: (file: FileAttachment) => void } = $props();

  const reading = getContext<Writable<ModuleReadingMap>>(moduleReadingContext) || writable<ModuleReadingMap>({});
  const permitted = $derived(fields.filter(field => field.active && !record.restricted_fields?.includes(field.key) && fieldState(field, record.values).visible));
  const details = $derived(permitted.filter(field => field.field_type !== 'attachments'));
  const attachments = $derived(permitted.filter(field => field.field_type === 'attachments'));
  const files = $derived(canAttachments ? record.attached_files.filter(file =>
    !file.attachment_field_uid || attachments.some(field => field.uid === file.attachment_field_uid)) : []);
  const groups = $derived.by(() => {
    const remaining = new Map(details.map(field => [field.key,field]));
    const configured = sections.map(section => ({
      title: section.name,
      fields: section.fields.flatMap(key => {
        const field = remaining.get(key);
        remaining.delete(key);
        return field ? [field] : [];
      })
    })).filter(group => group.fields.length);
    if (remaining.size) configured.push({
      title: configured.length ? 'Other information' : 'Record information',
      fields: Array.from(remaining.values())
    });
    return configured;
  });

  let downloadError = $state('');
  async function saveFile(file: FileAttachment) {
    downloadError = '';
    try {
      await download(`/mx/v1/records/${record.uid}/attachments/${file.uid}/download`,file.file_name);
    } catch (error) {
      downloadError = error instanceof Error ? error.message : 'Could not download the attachment.';
    }
  }
  function size(bytes: number) {
    if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)} MiB`;
    if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
    return `${bytes} B`;
  }
</script>

<div class="record-details">
  {#each groups as group}
    <section class="detail-section" aria-label={group.title}>
      <h3>{group.title}</h3>
      <dl>
        {#each group.fields as field (field.uid)}
          {@const value = record.values[field.key]}
          {@const presentation = columnPresentation($reading,moduleUid,field)}
          {@const shown = recordFieldText(record,field.key,group.fields)}
          <div class="detail-item" class:wide={field.field_type === 'long_text'}>
            <dt>{field.label}</dt>
            <dd class:bold={fieldIsBold($reading,moduleUid,field.uid)}>
              <span class="column-value" class:column-badge={shown !== '—' && presentation.style === 'badge'}
                data-tone={shown !== '—' ? columnTone(presentation,value,field.field_type,optionTone(field,value)) : 'none'}>{shown}</span>
            </dd>
          </div>
        {/each}
      </dl>
    </section>
  {/each}

  {#if canAttachments && (attachments.length || files.length)}
    <section class="detail-section attachment-section" aria-label="Attachments">
      <h3><Paperclip size={16} aria-hidden="true"/> Attachments <span class="file-count">{files.length}</span></h3>
      {#if files.length}
        <ul>
          {#each files as file (file.uid)}
            <li>
              <span class="file-icon"><FileText size={18} aria-hidden="true"/></span>
              <div class="file-description">
                <button class="file-name" type="button" aria-label={`Preview ${file.file_name}`} onclick={() => onPreview(file)}>{file.file_name}</button>
                <small>{file.attachment_field_label || 'Attachment'} · {size(file.size)}</small>
              </div>
              <button class="icon-button" type="button" aria-label={`Download ${file.file_name}`} title="Download" onclick={() => void saveFile(file)}><Download size={16}/></button>
            </li>
          {/each}
        </ul>
      {:else}<p class="empty-details">No attachments on this record.</p>{/if}
      {#if downloadError}<p class="notice error" role="alert">{downloadError}</p>{/if}
    </section>
  {/if}
  {#if !groups.length && (!canAttachments || (!attachments.length && !files.length))}
    <p class="empty-details">There are no fields available to view on this record.</p>
  {/if}
</div>

<style>
  .record-details{display:grid;gap:1rem;min-width:0}
  .detail-section{border:1px solid var(--line);border-radius:var(--card-radius);background:var(--surface);min-width:0;scroll-margin-block:1rem}
  h3{display:flex;align-items:center;gap:.5rem;margin:0;padding:.8rem 1rem;border-bottom:1px solid var(--line);font-size:.9em;font-weight:650;background:var(--surface-2);border-radius:var(--card-radius) var(--card-radius) 0 0;overflow-wrap:anywhere}
  dl{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,15rem),1fr));gap:.9rem 1.25rem;margin:0;padding:.95rem 1rem}
  .detail-item{min-width:0;overflow-wrap:anywhere}
  .detail-item.wide{grid-column:1/-1}
  dt{font-size:.82em;color:var(--muted);margin:0 0 .25rem}
  dd{font-size:.98em;margin:0;line-height:1.5;white-space:pre-wrap;overflow-wrap:anywhere}
  dd .column-value{max-inline-size:100%;white-space:inherit;overflow-wrap:anywhere}
  .bold{font-weight:750}
  .file-count{color:var(--muted);font-variant-numeric:tabular-nums;font-weight:500}
  ul{list-style:none;padding:0;margin:0}
  li{display:flex;align-items:center;gap:.7rem;padding:.65rem 1rem;min-width:0}
  li+li{border-top:1px solid var(--line)}
  .file-icon{display:grid;place-items:center;flex:none;width:2.1rem;height:2.1rem;border-radius:var(--control-radius);background:var(--surface-2);color:var(--muted)}
  .file-description{flex:1;min-width:0;display:grid;gap:.2rem}
  .file-name{font:inherit;font-weight:650;padding:0;color:var(--primary-text);border:0;background:none;text-align:start;justify-self:start;cursor:pointer;overflow-wrap:anywhere}
  .file-name:hover{text-decoration:underline}
  small,.empty-details{color:var(--muted)}
  .empty-details,.notice{margin:.8rem 1rem}
</style>
