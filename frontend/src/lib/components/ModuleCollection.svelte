<script lang="ts">
 import {onDestroy,untrack,getContext} from 'svelte';
 import {writable,type Writable} from 'svelte/store';
 import type {FieldDefinition,ModuleReadingMap,MxRecord,RecordPage} from '../api/domain';
 import type {ModuleView,RecordSection} from '../api/moduleViews';
 import ChevronDown from '@lucide/svelte/icons/chevron-down';
 import Search from '@lucide/svelte/icons/search';
 import RefreshCw from '@lucide/svelte/icons/refresh-cw';
 import RecordDetails from './RecordDetails.svelte';
 import RecordPhoto from './RecordPhoto.svelte';
 import {isRecordPhotoField,recordPhotoFile} from '../util/recordPhoto';
 import {listRecords} from '../api/workspace';
 import {recordFieldText} from '../util/moduleViews';
 import {fieldState} from '../util/formRules';
 import {columnPresentation,columnTone,fieldIsBold,moduleReadingContext,optionTone} from '../util/readingPreferences';
 import RecordAttachmentPreview from './RecordAttachmentPreview.svelte';
 import {visibleRecordAttachments} from '../util/recordAttachments';
 import RecordAttachmentThumbnail from './RecordAttachmentThumbnail.svelte';
 import {officeExtension} from '../office/formats';
 import {openRecordOffice} from '../office/launch';
 let {moduleUid,view,fields,recordSections=[],revision=0,canAttachments=true,onOpen}:{moduleUid:string;view:ModuleView;fields:FieldDefinition[];recordSections?:RecordSection[];revision?:number;canAttachments?:boolean;onOpen:(uid:string)=>void}=$props();
 const reading=getContext<Writable<ModuleReadingMap>>(moduleReadingContext)||writable<ModuleReadingMap>({});
 let result=$state<RecordPage|null>(null);let search=$state('');let applied=$state('');let page=$state(1);let loading=$state(false);let error=$state('');let preview=$state<{recordUid:string;fileUid:string}|null>(null);
 const previewFiles=$derived(preview?visibleRecordAttachments(result?.data.find(record=>record.uid===preview?.recordUid),fields,canAttachments):[]);
 const previewFile=$derived(previewFiles.find(file=>file.uid===preview?.fileUid));
 $effect(()=>{if(preview&&!previewFile)preview=null;});
 let expandedUid=$state('');
 let controller:AbortController|undefined;let generation=0;let dead=false;
 $effect(()=>{moduleUid;view.id;revision;untrack(()=>void reload());});
 onDestroy(()=>{dead=true;generation++;controller?.abort();});
 async function reload(){controller?.abort();const request=new AbortController();controller=request;const current=++generation;loading=true;error='';try{const next=await listRecords({page,limit:24,q:applied,attachments:view.kind==='documents'?'with':undefined},moduleUid,request.signal);if(!dead&&current===generation){result=next;if(page>Math.max(1,next.total_pages)){page=Math.max(1,next.total_pages);void reload();}}}catch(e){if(!request.signal.aborted&&!dead)error=e instanceof Error?e.message:String(e);}finally{if(current===generation)loading=false;}}
 function title(record:MxRecord){return view.title_field?recordFieldText(record,view.title_field,fields):recordFieldText(record,fields.find(f=>f.field_type!=='attachments')?.key||'',fields);}
 function text(record:MxRecord,key:string){const field=fields.find(f=>f.key===key);return field&&!fieldState(field,record.values).visible?'Not applicable':recordFieldText(record,key,fields);}
 const photoField=$derived(canAttachments?fields.find(isRecordPhotoField):undefined);
 const cardFields=$derived(view.fields.map(key=>fields.find(f=>f.key===key)).filter((f):f is FieldDefinition=>!!f&&f.field_type!=='attachments'));
</script>
<div class="collection-tools">
 <form role="search" onsubmit={e=>{e.preventDefault();applied=search.trim();page=1;void reload();}}>
  <label class="sr-only" for="collection-search">Search this collection</label>
  <input id="collection-search" type="search" bind:value={search} placeholder={view.kind==='documents'?'Search document names and record fields…':view.kind==='profiles'?'Search records and attachments…':'Search this directory…'}/>
  <button class="button module-action-icon" type="submit" aria-label="Search" title="Search"><Search size={17} aria-hidden="true"/></button>
 </form>
 <span role="status">{loading?'Loading…':`${result?.total.toLocaleString()??0} ${view.kind==='documents'?'records with files':'results'}`}</span>
 <button class="button module-action-icon" type="button" aria-label="Refresh" title="Refresh collection" disabled={loading} onclick={reload}><RefreshCw size={17} aria-hidden="true"/></button>
</div>
{#if error}<p class="notice error" role="alert">{error}</p>{/if}
{#if view.kind==='documents'&&!canAttachments}<p class="notice">Your account does not have attachment access for this module. Ask its administrator for permission.</p>{:else}
<div class="collection-grid" class:profile-grid={view.kind==='profiles'} class:document-grid={view.kind==='documents'} aria-busy={loading}>
 {#each result?.data||[] as record (record.uid)}{@const visibleFiles=visibleRecordAttachments(record,fields,canAttachments)}<article data-record-uid={record.uid}>
  {#if view.kind==='profiles'}
    <div class="profile-heading">
      <button class="profile-toggle" type="button" aria-expanded={expandedUid===record.uid} aria-controls={`profile-${record.uid}`}
        onclick={()=>expandedUid=expandedUid===record.uid?'':record.uid}>
        <ChevronDown size={17} aria-hidden="true"/>
        {#if photoField}<RecordPhoto name={title(record)} recordUid={record.uid} file={recordPhotoFile(record,photoField)}/>{/if}
        <span><strong>{title(record)}</strong>{#if canAttachments&&visibleFiles.length}<small>{visibleFiles.length} attachment{visibleFiles.length===1?'':'s'}</small>{/if}</span>
      </button>
      <button class="button small" type="button" onclick={()=>onOpen(record.uid)}>Open record</button>
    </div>
    <div id={`profile-${record.uid}`} hidden={expandedUid!==record.uid}>
      {#if expandedUid===record.uid}
        <div class="profile-body workspace-enter"><RecordDetails {record} {fields} {moduleUid} sections={recordSections} {canAttachments} onPreview={file=>preview={recordUid:record.uid,fileUid:file.uid}}/></div>
      {/if}
    </div>
  {:else}
  {#if view.kind==='documents'}<div class="document-cover">{#if visibleFiles[0]}<RecordAttachmentThumbnail recordUid={record.uid} file={visibleFiles[0]} onOpen={()=>preview={recordUid:record.uid,fileUid:visibleFiles[0].uid}}/>{/if}<span>{visibleFiles.length} file{visibleFiles.length===1?'':'s'}</span></div>{/if}
  <div class="collection-card-heading">{#if view.kind!=='documents'}
    {#if photoField}<RecordPhoto name={title(record)} recordUid={record.uid} file={recordPhotoFile(record,photoField)}/>
    {:else}<div class="directory-avatar" aria-hidden="true">{title(record).slice(0,2).toLocaleUpperCase()}</div>{/if}
  {/if}<button class="collection-title" class:bold={fieldIsBold($reading,moduleUid,fields.find(f=>f.key===view.title_field)?.uid||'')} onclick={()=>onOpen(record.uid)}>{title(record)}</button></div>
  <dl>{#each cardFields as field}
    {@const value=record.values[field.key]}
    {@const visible=value!=null&&value!==''&&!record.restricted_fields?.includes(field.key)&&fieldState(field,record.values).visible}
    {@const presentation=columnPresentation($reading,moduleUid,field)}
    <div class:bold={fieldIsBold($reading,moduleUid,field.uid)}><dt>{field.label}</dt><dd>
      <span class="column-value" class:column-badge={visible&&presentation.style==='badge'} data-tone={visible?columnTone(presentation,value,field.field_type,optionTone(field,value)):'none'}>{text(record,field.key)}</span>
    </dd></div>
  {/each}</dl>
  {#if view.kind==='documents'}<ul class="document-files">{#each visibleFiles as file}<li><button class="file-link" onclick={()=>preview={recordUid:record.uid,fileUid:file.uid}}>{file.file_name}</button>{#if officeExtension(file.file_name)}<button class="button small" onclick={()=>{if(!openRecordOffice(record.uid,file.uid,moduleUid))error='Allow pop-ups for EMX to open this document.';}}>Open in Office</button>{/if}</li>{/each}</ul>{/if}
  <button class="button card-open" onclick={()=>onOpen(record.uid)}>Open {view.kind==='documents'?'document record':'details'}</button>
  {/if}
 </article>{/each}
</div>
{#if !loading&&!result?.data.length}<div class="empty-state"><h2>{applied?'No matching results':view.kind==='documents'?'No documents yet':view.kind==='profiles'?'No records yet':'Your directory is empty'}</h2><p>{applied?'Try another search.':view.kind==='documents'?'Create a record and attach files to begin.':'Create your first entry using the New button above.'}</p></div>{/if}
<footer><span>Page {page} of {Math.max(1,result?.total_pages||1)} · 24 records per page</span><div><button class="button" disabled={loading||page<=1} onclick={()=>{page--;void reload();}}>Previous</button><button class="button" disabled={loading||!result?.has_next} onclick={()=>{page++;void reload();}}>Next</button></div></footer>{/if}
{#if preview && previewFile}
  <RecordAttachmentPreview {moduleUid} recordUid={preview.recordUid} file={previewFile} files={previewFiles}
    onSelect={fileUid=>{if(preview)preview.fileUid=fileUid;}} onClose={()=>preview=null}/>
{/if}
<style>
 .collection-grid.profile-grid{grid-template-columns:minmax(0,1fr)}
 .collection-grid.profile-grid article{padding:0;background:var(--surface)}
 .profile-heading{display:flex;align-items:center;gap:.45rem;padding-right:.7rem}
 .profile-heading > .button{flex:none}
 .profile-toggle{display:flex;align-items:center;gap:.7rem;flex:1;min-width:0;padding:.8rem .9rem;border:0;background:transparent;color:var(--text);text-align:left;font:inherit;cursor:pointer}
 .profile-toggle:hover{color:var(--primary-text)}
 .profile-toggle :global(svg){flex:none;transform:rotate(-90deg);transition:transform 140ms ease}
 .profile-toggle[aria-expanded=true] :global(svg){transform:rotate(0)}
 .profile-toggle span{min-width:0;overflow-wrap:anywhere}
 .profile-toggle strong{font-weight:650}
 .profile-toggle small{display:block;color:var(--muted);margin-top:.16rem}
 .profile-body{padding:.85rem;background:var(--surface-2);border-top:1px solid var(--line);border-radius:0 0 var(--card-radius) var(--card-radius)}
 @media(prefers-reduced-motion:reduce){.profile-toggle :global(svg){transition:none}}
 .collection-tools{display:flex;gap:.65rem;align-items:center;flex-wrap:wrap;margin-bottom:.75rem}.collection-tools form{display:flex;gap:.4rem;flex:1;min-width:min(100%,14rem);max-width:40rem}.collection-tools input{width:100%;min-width:0;font-size:.8125rem}.collection-tools span{color:var(--muted);font-size:.8125rem}
 .collection-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,18rem),1fr));gap:.75rem}.collection-grid article{padding:1rem;border:1px solid var(--line);border-radius:var(--card-radius);background:var(--surface);display:flex;flex-direction:column;min-width:0;box-shadow:0 1px 2px #00000003}.collection-grid article:focus-within{border-color:var(--line-strong)}
 .collection-card-heading{display:flex;align-items:center;gap:.65rem;min-height:2.25rem;margin-bottom:.25rem}.collection-title{font:inherit;font-size:.9375rem;font-weight:650;color:var(--text);text-align:left;border:0;background:none;padding:.15rem 0;cursor:pointer;overflow-wrap:anywhere}.collection-title:hover{text-decoration:underline}.directory-avatar{display:grid;place-items:center;flex:none;width:2.25rem;height:2.25rem;border-radius:var(--control-radius);background:var(--surface-3);color:var(--text-2);font-size:.75rem;font-weight:650}
 .document-cover{display:flex;justify-content:space-between;align-items:center;min-height:4.5rem;background:var(--surface-2);padding:.7rem;border-radius:var(--control-radius);margin-bottom:.7rem}.document-cover span{color:var(--muted);font-size:.8125rem}dl{display:grid;gap:.65rem;margin:.65rem 0 1rem}dt{font-size:.75rem;color:var(--muted);margin-bottom:.15rem}dd{margin:0;font-size:.875rem;white-space:pre-wrap;overflow-wrap:anywhere;line-height:1.5}.card-open{margin-top:auto;align-self:start;min-height:1.85rem;padding:.3rem 0;border-color:transparent;background:transparent;color:var(--primary-text);font-size:.75rem}.bold{font-weight:750}
 .document-files{list-style:none;padding:0;margin:0 0 1rem;max-height:16rem;overflow:auto}.document-files li{display:flex;gap:.4rem;flex-wrap:wrap;padding:.5rem 0;border-top:1px solid var(--line)}.file-link{font:inherit;font-size:.8125rem;color:var(--text);background:none;border:0;padding:0;text-align:left;overflow-wrap:anywhere;cursor:pointer}.file-link:hover{text-decoration:underline}footer{display:flex;justify-content:space-between;align-items:center;gap:.75rem;flex-wrap:wrap;margin-top:.75rem;color:var(--muted);font-size:.75rem}footer>div{display:flex;gap:.4rem}
</style>
