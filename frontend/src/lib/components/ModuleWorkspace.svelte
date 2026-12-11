<script lang="ts">
 import {onDestroy,tick,untrack} from 'svelte';
 import type {ModuleDefinition,ModulePermission,MxRecord,SchemaResponse} from '../api/domain';
 import type {Session} from '../api/types';
 import type {LiveMessage} from '../live/client';
 import {loadModuleWorkspace,type ModuleLayout,type ModuleWorkspaceConfiguration,type ModuleView} from '../api/moduleViews';
 import {getRecord,loadModuleSchema} from '../api/workspace';
 import RecordsView from './RecordsView.svelte';
 import RecordEditor from './RecordEditor.svelte';
 import ModulePipeline from './ModulePipeline.svelte';
 import ModuleOverview from './ModuleOverview.svelte';
 import ModuleCollection from './ModuleCollection.svelte';
 import ModuleBooks from './ModuleBooks.svelte';
 import ModuleWorkQueue from './ModuleWorkQueue.svelte';
 import ModulePlan from './ModulePlan.svelte';
 import ImportRecords from './ImportRecords.svelte';
 import ModuleReadingDialog from './ModuleReadingDialog.svelte';
 import {getContext} from 'svelte';
 import {writable,type Writable} from 'svelte/store';
 import type {ModuleReadingMap} from '../api/domain';
 import {moduleReadingContext} from '../util/readingPreferences';
 import {tabIndicator,tabPanel} from '../util/tabIndicator';
 import ModuleIcon from './ModuleIcon.svelte';
 import Settings2 from '@lucide/svelte/icons/settings-2';
 import Plus from '@lucide/svelte/icons/plus';
 import Info from '@lucide/svelte/icons/info';
 let {session,module,modulePermission=null,openRecordUid='',openRequestRevision=0,focusLinkedAttachments=false,focusReplyUid='',revision=0,liveMessage=null,preview}:{session:Session;module:ModuleDefinition;modulePermission?:ModulePermission|null;openRecordUid?:string;openRequestRevision?:number;focusLinkedAttachments?:boolean;focusReplyUid?:string;revision?:number;liveMessage?:LiveMessage|null;preview?:{layout:ModuleLayout;viewId:string;schema:SchemaResponse;planImage?:string}}=$props();
 const reading=getContext<Writable<ModuleReadingMap>>(moduleReadingContext)||writable<ModuleReadingMap>({});
 let configuration=$state<ModuleWorkspaceConfiguration|null>(null);let savedSchema=$state<SchemaResponse|null>(null);let loading=$state(true);let error=$state('');let selected=$state('');let editor=$state<MxRecord|null|undefined>(undefined);let editing=$state(false);let importer=$state(false);let readingOpen=$state(false);let recordRevision=$state(0);
 let descriptionOpen=$state(false);
 let basicRecords = $state<{openNewRecord: () => void}>();
 let openedForms=$state<string[]>([]);
 let savedForms=$state<Record<string,string>>({});
 let savedFormActions=$state<Record<string,HTMLButtonElement>>({});
 let controller:AbortController|undefined;let sequence=0;let dead=false;let editorSequence=0;let linked='';let linkedRequest=-1;let lastLayoutEvent:LiveMessage|null=null;let schemaSnapshot='';
 const layout=$derived(preview?.layout||configuration?.layout);
 const schema=$derived(preview?.schema||savedSchema);
 const active=$derived(layout?.views.find(v=>v.id===(preview?.viewId||selected))||layout?.views.find(v=>v.id===layout?.default_view)||layout?.views[0]||null);
 const recordsView=$derived(layout?.views.find(view=>view.kind==='records'));
 const canCreate=$derived(modulePermission?.can_create??session.access_level<=2);const canUpdate=$derived(modulePermission?.can_update??session.access_level<=2);const canDelete=$derived(modulePermission?.can_delete??session.access_level<=1);const canAttachments=$derived(modulePermission?.can_attachments??true);
 const fields=$derived(schema?.fields.filter(f=>f.active&&(!['administrators'].includes(String(f.config.access_scope))||session.access_level===0))||[]);
 $effect(()=>{module.uid;if(!preview)untrack(()=>void load());});
 $effect(()=>{
  if(active?.kind==='form'&&!openedForms.includes(active.id))openedForms.push(active.id);
 });
 $effect(()=>{
  const message=liveMessage;
  untrack(()=>{
   if(preview||!message||message===lastLayoutEvent||!(/^(module|schema)\./.test(message.type)))return;
   lastLayoutEvent=message;
   const changed=message.payload as {module_uid?:string}|null;
   if(!changed?.module_uid||changed.module_uid===module.uid)void load();
  });
 });
 $effect(()=>{const uid=openRecordUid;const request=openRequestRevision;if(!uid){linked='';linkedRequest=-1;}else if(configuration?.layout.views.length&&active&&active.kind!=='records'&&(uid!==linked||request!==linkedRequest)){linked=uid;linkedRequest=request;untrack(()=>void open(uid));}});
 onDestroy(()=>{dead=true;sequence++;editorSequence++;controller?.abort();});
 async function load(){
  controller?.abort();
  const request=new AbortController();controller=request;
  const current=++sequence;
  const uid=module.uid;
  loading=true;error='';
  try{
   const [config,structure]=await Promise.all([loadModuleWorkspace(uid,request.signal),loadModuleSchema(uid,request.signal)]);
   if(dead||current!==sequence)return;
   configuration=config;
   // A repeated live event can reload the same fields while a form is open.
   // Keep its schema identity stable so local files stay queued.
   const snapshot=JSON.stringify([uid,structure.viewer_access_level,structure.fields,structure.system_fields]);
   if(snapshot!==schemaSnapshot){schemaSnapshot=snapshot;savedSchema=structure;}
   if(!selected||!config.layout.views.some(v=>v.id===selected))selected=config.layout.default_view;
  }catch(e){if(!request.signal.aborted&&!dead)error=e instanceof Error?e.message:String(e);}
  finally{if(current===sequence)loading=false;}
 }
 async function open(uid:string){const current=++editorSequence;error='';try{const result=await getRecord(uid,module.uid);if(!dead&&current===editorSequence){editor=result;editing=false;}}catch(e){if(!dead&&current===editorSequence)error=e instanceof Error?e.message:String(e);}}
 function close(){editorSequence++;editor=undefined;editing=false;if(openRecordUid)location.hash=`module/${encodeURIComponent(module.uid)}`;}
 function choose(view:ModuleView){selected=view.id;descriptionOpen=false;}
 async function saved(){recordRevision++;}
 function createRecord() {
  if (!active) basicRecords?.openNewRecord();
  else { editorSequence++; editor=null; editing=true; }
 }
 async function savedForm(viewId:string,uid?:string){
  await saved();
  if(!uid)return;
  savedForms[viewId]=uid;
  await tick();
  if(active?.id===viewId)savedFormActions[viewId]?.focus();
 }
</script>
<div class="module-workspace" class:layout-preview={!!preview} style={`--module-color:${module.color}`}>
 <header class="module-workspace-heading">
  <div class="module-identity"><span class="module-identity-icon" aria-hidden="true"><ModuleIcon name={module.icon} size={18}/></span><h1>{module.name}</h1></div>
  <div class="workspace-actions">
   {#if module.description||active?.description}<button class="button icon-only" type="button" title="Module and view information" aria-label={`About ${module.name}`} aria-expanded={descriptionOpen} aria-controls={`module-about-${module.uid}`} onclick={()=>descriptionOpen=!descriptionOpen}><Info size={17}/></button>{/if}
   {#if session.access_level===0}<a class="button icon-only" aria-label="Configure module" title="Configure module" href={`#admin?module=${encodeURIComponent(module.uid)}`}><Settings2 size={17} aria-hidden="true"/></a>{/if}
   {#if canCreate&&schema&&active?.kind!=='form'}<button class="button primary new-record-action" aria-label={`${active ? '' : '+ '}New ${module.singular_name.toLocaleLowerCase()}`} title={`New ${module.singular_name.toLocaleLowerCase()}`} onclick={createRecord}><Plus size={17} aria-hidden="true"/><span>New {module.singular_name.toLocaleLowerCase()}</span></button>{/if}
  </div>
 </header>
 {#if module.description||active?.description}<div class="module-description" id={`module-about-${module.uid}`} hidden={!descriptionOpen&&!preview}>{#if module.description}<p>{module.description}</p>{/if}{#if active?.description}<p><strong>{active.name}</strong> · {active.description}</p>{/if}</div>{/if}
 {#if error}<div class="notice error" role="alert">{error}<button class="button" onclick={load}>Retry workspace</button></div>{/if}
 {#if loading&&!layout}<p class="module-loading muted" role="status"><span class="loader" aria-hidden="true"></span>Loading module workspace…</p>
 {:else if layout&&!layout.views.length}
  <div class="module-view-body table-module-body">
    <RecordsView bind:this={basicRecords} {session} accessLevel={session.access_level} moduleUid={module.uid} workspaceSchema={preview ? null : schema} {modulePermission} {openRecordUid} {openRequestRevision} {focusLinkedAttachments} {focusReplyUid} {revision} {liveMessage} recordSingular={module.singular_name} recordPlural={module.name} previewOnly={!!preview}/>
  </div>
 {:else if layout&&active}
 <div class="module-view-bar">
  <nav class="section-tabs tab-track" use:tabIndicator aria-label="Module views">
   {#each layout.views as view (view.id)}
    <button type="button" aria-current={active.id===view.id?'page':undefined}
     onclick={()=>choose(view)}>{view.name}</button>
   {/each}
  </nav>
  {#if active.kind !== 'records'}
  <details class="view-options">
   <summary class="button">Options</summary>
   <div>
    <button class="button" onclick={()=>readingOpen=true}>Reading settings</button>
    {#if canCreate}<button class="button" onclick={()=>importer=true}>Import records</button>{/if}
   </div>
  </details>
  {/if}
 </div>
 <div class="tab-panel" use:tabPanel={layout.views.indexOf(active)}>
 {#key active.id + ':' + active.kind}
 <div class="module-view-body">
  {#if active.kind==='records'}<RecordsView {session} accessLevel={session.access_level} moduleUid={module.uid} workspaceSchema={preview ? null : schema} {modulePermission} {openRecordUid} {openRequestRevision} {focusLinkedAttachments} {focusReplyUid} revision={revision+recordRevision} {liveMessage} recordSingular={module.singular_name} recordPlural={module.name} recordSections={layout.sections} viewColumns={active.fields} viewId={active.id} previewOnly={!!preview}/>
  {:else if active.kind==='board'}<ModulePipeline moduleUid={module.uid} revision={revision+recordRevision} onOpen={uid=>void open(uid)}/>
  {:else if active.kind==='overview'}<ModuleOverview moduleUid={module.uid} view={active} {fields} revision={revision+recordRevision} onOpen={uid=>void open(uid)}/>
  {:else if active.kind==='ledger'||active.kind==='inventory'}<ModuleBooks moduleUid={module.uid} moduleName={module.name} revision={revision+recordRevision} inline title={active.name} initialTab={active.kind==='ledger'?'journals':'items'}/>
  {:else if active.kind==='queue'}<ModuleWorkQueue moduleUid={module.uid} moduleName={module.name} revision={revision+recordRevision} inline title={active.name} description={active.description} onOpen={uid=>void open(uid)}/>
  {:else if active.kind==='plan'}
   <ModulePlan moduleUid={module.uid} view={active} revision={revision+recordRevision} preview={!!preview} imageOverride={preview?.planImage}
    onOpen={(source,uid)=>{if(source===module.uid)void open(uid);else location.hash=`module/${encodeURIComponent(source)}?record=${encodeURIComponent(uid)}`;}}/>
  {:else if active.kind==='form'}
   {#if !canCreate}<p class="notice">Your account can view this module. Ask its administrator for permission to create a {module.singular_name.toLocaleLowerCase()}.</p>{/if}
  {:else}<ModuleCollection moduleUid={module.uid} view={active} {fields} recordSections={layout.sections} revision={revision+recordRevision} {canAttachments} onOpen={uid=>void open(uid)}/>{/if}
 </div>
 {/key}
 {#if canCreate&&schema}
  {#each layout.views.filter(view=>view.kind==='form'&&openedForms.includes(view.id)) as view (view.id)}
   <div hidden={active.id!==view.id}>
    {#if savedForms[view.id]}
     <section class="panel form-saved">
      <h2 role="status">{module.singular_name} saved</h2>
      <div class="inline-actions">
       <button class="button primary" type="button" bind:this={savedFormActions[view.id]} onclick={()=>void open(savedForms[view.id])}>Open saved record</button>
       <button class="button" type="button" onclick={()=>delete savedForms[view.id]}>Create another</button>
      </div>
     </section>
    {:else}
     <RecordEditor {schema} moduleUid={module.uid} record={null} canWrite canDelete={false} {canAttachments} {liveMessage} recordLabel={module.singular_name} recordSections={layout.sections} previewOnly={!!preview} formTitle={view.name} formDescription={view.description} draftScope={`workspace-form:${view.id}`} onClose={()=>undefined} onSaved={uid=>savedForm(view.id,uid)}/>
    {/if}
   </div>
  {/each}
 {/if}
 </div>
 {/if}
</div>
{#if editor!==undefined&&schema}<RecordEditor {schema} moduleUid={module.uid} record={editor} canWrite={editor===null?canCreate:editing&&canUpdate} canDelete={editing&&canDelete} {canAttachments} allowEdit={editor!==null&&canUpdate} {liveMessage} focusAttachments={focusLinkedAttachments} focusReplyUid={editor?.uid===openRecordUid?focusReplyUid:''} recordLabel={module.singular_name} recordSections={layout?.sections||[]} onEdit={()=>editing=true} onClose={close} onSaved={saved}/>{/if}
{#if importer&&schema}
 <ImportRecords {schema} moduleUid={module.uid} onClose={()=>importer=false} onChanged={saved}
  recordsAction={recordsView ? {label:'View module records',navigate:()=>{if(recordsView)choose(recordsView);}} : {label:'Return to module'}}/>
{/if}
{#if readingOpen&&schema}<ModuleReadingDialog moduleUid={module.uid} moduleName={module.name} {fields} onSaved={preferences=>$reading=preferences} onClose={()=>readingOpen=false}/>{/if}
<style>
 .module-workspace{container:module-workspace / inline-size;padding:clamp(.85rem, 1.7vw, 1.6rem) var(--shell-gutter) 1.65rem;min-width:0;width:100%;max-width:none;box-sizing:border-box}
 .layout-preview{padding:1rem}.layout-preview .module-workspace-heading{flex-wrap:wrap}
 .module-workspace-heading{display:flex;justify-content:space-between;align-items:center;gap:.75rem;margin-bottom:.8rem;min-height:2.55rem}
 .module-identity{display:flex;align-items:center;gap:.62rem;min-width:0}
 .module-identity-icon{width:2.45rem;height:2.45rem;flex:none;display:grid;place-items:center;border-radius:var(--control-radius);color:color-mix(in srgb,var(--module-color) 50%,var(--text));background:color-mix(in srgb,var(--module-color) 14%,var(--surface))}
 .module-workspace-heading h1{font-size:clamp(1.2rem, 2.2vw, 1.65rem);font-weight:690;margin:0;line-height:1.24;letter-spacing:-.025em;overflow-wrap:anywhere}
 .module-loading { display:flex;align-items:center;gap:.65rem;margin-top:1.2rem; }
 .module-loading .loader { width:1.1rem;height:1.1rem; }
 .module-description{color:var(--text-2);font-size:.8125rem;line-height:1.6;padding:.65rem .8rem;margin:.4rem 0;max-width:65rem;white-space:pre-wrap;background:var(--surface-2);border:1px solid var(--line);border-radius:var(--card-radius)}
 .module-description p{margin:0}.module-description p+p{margin-top:.5rem}
 .workspace-actions{display:flex;flex-wrap:wrap;gap:.4rem;flex-shrink:0;max-width:50%}
 .module-view-bar {
  display: flex;
  align-items: flex-start;
  gap: .65rem;
  margin-bottom: 1.15rem;
  border-bottom: 1px solid var(--line);
 }
 .module-view-bar nav { flex: 1; }
 .view-options { margin-top: .25rem; }
 .module-view-body{min-width:0}
 .module-view-body:empty{display:none}
 .form-saved{width:min(100%,64rem);margin-inline:auto;padding:1.25rem;box-sizing:border-box}
 .form-saved h2{font-size:1.15rem;margin:0 0 .75rem}
 .view-options{position:relative;flex-shrink:0}.view-options>summary{min-height:2rem;padding:.35rem .55rem;border-color:transparent;background:transparent;font-size:.75rem;color:var(--muted)}
 .view-options>div{position:absolute;right:0;top:calc(100% + .25rem);z-index:20;padding:.4rem;background:var(--surface);border:1px solid var(--line);border-radius:var(--card-radius);box-shadow:var(--shadow-popover);display:grid;gap:.25rem;min-width:12rem}
 .module-view-body :global(.records-page){padding:0}.module-view-body :global(.records-toolbar .records-new-button){display:none}.module-view-body :global(.records-page.continuous-page){height:calc(100dvh - var(--topbar-height) - 9rem)}
 .table-module-body :global(.records-page.continuous-page) { height:calc(100dvh - var(--topbar-height) - 5.5rem); }
 @media(max-width:760px){.module-workspace-heading{flex-wrap:wrap;gap:.6rem;margin-bottom:.65rem}.module-identity{flex:1 1 12rem}.workspace-actions{max-width:100%}.module-view-bar{gap:.25rem;margin-bottom:.65rem}}
 @media(max-width:420px){
  .module-identity{flex-basis:100%}
  .module-identity-icon{display:none}
  .workspace-actions .icon-only{inline-size:40px;min-inline-size:40px;min-block-size:40px;padding-inline:0}
 }
 @container module-workspace (max-width: 12rem) {
  .module-workspace-heading h1 { font-size:1.05rem; }
  .new-record-action { inline-size:42px;min-inline-size:42px;min-block-size:42px;padding-inline:0; }
  .new-record-action span { display:none; }
 }
</style>
