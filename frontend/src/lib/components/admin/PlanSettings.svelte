<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import ArrowDown from '@lucide/svelte/icons/arrow-down';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import { uploadDriveFile } from '../../api/drive';
  import { loadPlanImage, type PlanArea, type PlanLayout, type PlanPoint } from '../../api/moduleViews';
  import { listRecords, loadModules, loadModuleSchema } from '../../api/workspace';
  import type { FieldDefinition, ModuleDefinition, MxRecord, SchemaResponse } from '../../api/domain';
  import type { Session } from '../../api/types';
  import { requestConfirmation } from '../../confirmation';
  import { recordFieldText } from '../../util/moduleViews';
  import { optionLabel } from '../../util/formRules';
  import type { openPlanPdf } from '../../util/planPdf';
  import PlanBoard from '../PlanBoard.svelte';

  type Pdf = Awaited<ReturnType<typeof openPlanPdf>>;
  let { module, viewId, schema, session, plan, draftImage, onImage, selecting = $bindable(false) }:
    { module:ModuleDefinition; viewId:string; schema:SchemaResponse; session:Session; plan:PlanLayout;
      draftImage:string; onImage:(url:string)=>void; selecting?:boolean } = $props();
  const maxImageBytes = 20 * 1024 * 1024;
  let localImage = $state('');
  let file = $state<File | null>(null);
  let pdf = $state.raw<Pdf | null>(null);
  let pageNumber = $state(1);
  let progress = $state<number | null>(null);
  let fileError = $state('');
  let imageError = $state('');
  let sourceError = $state('');
  let modules = $state<ModuleDefinition[]>([]);
  let sourceFields = $state<FieldDefinition[]>([]);
  let pointError = $state('');
  let matches = $state<MxRecord[]>([]);
  let recordQuery = $state('');
  let recordPage = $state(1);
  let moreLocations = $state(false);
  let finding = $state(false);
  let locationError = $state('');
  let drawing = $state<PlanPoint[] | null>(null);
  let location = $state('');
  let locationLabel = $state('');
  let areaLabel = $state('');
  let areaGroup = $state('');
  let editing = $state('');
  let x = $state<number | undefined>();
  let y = $state<number | undefined>();
  let upload: AbortController | undefined;
  let lookup: AbortController | undefined;
  let sequence = 0;
  let sourceGeneration = 0;
  let disposed = false;
  const usable = (f:FieldDefinition) => f.active && (f.config.access_scope || 'module') === 'module';
  const relationshipChoices = $derived(sourceFields.filter(f => usable(f)
    && f.field_type === 'relationship' && f.config.target_module_uid === module.uid));
  const textFields = $derived(sourceFields.filter(f => usable(f) &&
    !['attachments','relationship','lookup','rollup'].includes(f.field_type)));
  const selectedStatus = $derived(textFields.find(field=>field.key===plan.status_field&&field.field_type==='select'));
  const statusOptions = $derived(selectedStatus
    ? ((selectedStatus.config.options || []) as string[]).map(value => ({value,label:optionLabel(selectedStatus!,value)}))
    : []);
  const orderedStatuses = $derived.by(() => {
    const remaining = new Map(statusOptions.map(option => [option.value, option]));
    const ordered: typeof statusOptions = [];
    for (const value of plan.status_order ?? []) {
      const option = remaining.get(value);
      if (option) {
        ordered.push(option);
        remaining.delete(value);
      }
    }
    return [...ordered, ...remaining.values()];
  });
  const imageUrl = $derived(draftImage || localImage);
  const drawingActive = $derived(drawing !== null);

  $effect(() => {
    const candidate = plan.image?.version_uid;
    if (!candidate || draftImage) return;
    const request = new AbortController();
    let url = '';
    localImage = ''; imageError = '';
    void loadPlanImage(module.uid,viewId,candidate,request.signal).then(({blob}) => {
      if (!request.signal.aborted) { url = URL.createObjectURL(blob); localImage = url; }
    }, error => {
      if (!request.signal.aborted) imageError = error instanceof Error ? error.message : 'Could not load the published plan.';
    });
    return () => { request.abort(); if (url) URL.revokeObjectURL(url); };
  });
  $effect(() => {
    const source = plan.source_module_uid;
    const host = module.uid;
    const ownFields = schema.fields;
    untrack(() => {
      const generation = ++sourceGeneration;
      sourceError = '';
      sourceFields = source === host ? ownFields : [];
      if (source !== host) void loadModuleSchema(source).then(data => {
        if (!disposed && generation === sourceGeneration) sourceFields = data.fields;
      }, error => {
        if (!disposed && generation === sourceGeneration) sourceError = error instanceof Error ? error.message : 'Could not load record fields.';
      });
    });
  });
  $effect(() => {
    void loadModules().then(data => { if (!disposed) modules = data.modules.filter(item => item.active); },
      error => { if (!disposed) sourceError = error instanceof Error ? error.message : 'Could not load modules.'; });
  });
  onDestroy(() => { disposed = true; upload?.abort(); lookup?.abort(); void pdf?.destroy(); selecting = false; });

  function changeSource(value:string) {
    plan.source_module_uid = value; plan.relationship_field = ''; plan.title_field = '';
    plan.search_fields = []; plan.detail_fields = [];
    changeStatusField('');
  }
  function changeStatusField(key: string) {
    plan.status_field = key;
    plan.active_statuses = [];
    plan.status_order = [];
  }
  function moveStatus(index: number, offset: -1 | 1) {
    const order = orderedStatuses.map(option => option.value);
    const [value] = order.splice(index, 1);
    order.splice(index + offset, 0, value);
    const usesFieldOrder = order.every((entry, position) => entry === statusOptions[position].value);
    plan.status_order = usesFieldOrder ? [] : order;
  }
  function toggle(keys:string[], key:string, checked:boolean) {
    if (checked) keys.push(key);
    else keys.splice(keys.indexOf(key), 1);
  }

  async function pickFile(next:File | undefined) {
    if (!next || selecting) return;
    const generation = ++sequence;
    fileError = ''; progress = null;
    const previous = pdf;
    pdf = null; file = null; pageNumber = 1;
    void previous?.destroy();
    if (!next.size || next.size > maxImageBytes) { fileError = 'Choose a plan file up to 20 MiB.'; return; }
    if (!['image/png','image/jpeg','image/webp','application/pdf'].includes(next.type)) {
      fileError = 'Choose a PNG, JPEG, WebP or PDF file.'; return;
    }
    if (next.type === 'application/pdf') {
      selecting = true;
      try {
        const { openPlanPdf } = await import('../../util/planPdf');
        const opened = await openPlanPdf(next);
        if (disposed || generation !== sequence) { void opened.destroy(); return; }
        pdf = opened;
      } catch (error) {
        if (!disposed) fileError = error instanceof Error ? error.message : 'Could not open the PDF.';
        return;
      } finally { if (!disposed) selecting = false; }
    }
    if (!disposed && generation === sequence) file = next;
  }

  let uploadAsset: File | null = null;
  let assetFingerprint = '';
  async function uploadImage() {
    if (!file || selecting || (pdf && (!pageNumber || pageNumber > pdf.pdf.numPages))) return;
    if (plan.areas.length && !await requestConfirmation({
      title:'Replace the blueprint?', description:'The current areas will be cleared from this draft. The published plan stays available until you save.',
      confirmLabel:'Replace draft image', tone:'primary'
    })) return;
    const request = new AbortController();
    upload = request; selecting = true; progress = null; fileError = '';
    try {
      const fingerprint = `${sequence}:${pageNumber}`;
      if (fingerprint !== assetFingerprint || !uploadAsset) {
        const chosen = file;
        let blob:Blob = chosen;
        let filename = chosen.name;
        if (pdf) {
          const { renderPlanPage } = await import('../../util/planPdf');
          blob = await renderPlanPage(pdf.pdf,pageNumber);
          filename = `${chosen.name.replace(/\.pdf$/i,'')} - page ${pageNumber}.png`;
        }
        request.signal.throwIfAborted();
        if (!blob.size || blob.size > maxImageBytes) throw new Error('The plan image exceeds 20 MiB.');
        const bitmap = await createImageBitmap(blob);
        const valid = bitmap.width > 0 && bitmap.height > 0 && bitmap.width * bitmap.height <= 32_000_000;
        bitmap.close();
        if (!valid) throw new Error('Use a plan image with at most 32 million pixels.');
        uploadAsset = new File([blob], `Plan ${crypto.randomUUID().slice(0,8)} - ${filename.slice(-100)}`, {type:blob.type});
        assetFingerprint = fingerprint;
      }
      const item = await uploadDriveFile(uploadAsset, { accountUid:session.uid, parentUid:null, signal:request.signal,
        onProgress:({loaded,total}) => {progress = total ? Math.floor(loaded / total * 100) : null;} });
      if (disposed || request.signal.aborted) return;
      if (!item.current_version_uid) throw new Error('The server did not return a version for the uploaded plan.');
      plan.image = {item_uid:item.uid,version_uid:item.current_version_uid};
      plan.areas = [];
      endDrawing();
      onImage(URL.createObjectURL(uploadAsset));
      file = null; void pdf?.destroy(); pdf = null;
    } catch (error) {
      if (!disposed && !request.signal.aborted) fileError = error instanceof Error ? error.message : 'Could not upload the plan image.';
    } finally {
      if (!disposed) { selecting = false; progress = null; }
    }
  }

  function recordTitle(record:MxRecord) {
    const field = schema.fields.find(f => usable(f) && ['text','long_text','select','auto_number','integer'].includes(f.field_type)
      && record.values[f.key] != null && record.values[f.key] !== '');
    return field ? recordFieldText(record,field.key,schema.fields) : `Record ${record.uid.slice(0,8)}`;
  }
  async function findLocations(page = 1) {
    lookup?.abort();
    const request = new AbortController();
    lookup = request; finding = true; locationError = '';
    try {
      const result = await listRecords({page,limit:20,q:recordQuery.trim()},module.uid,request.signal);
      if (!request.signal.aborted) {
        matches = result.data; recordPage = page; moreLocations = page * 20 < result.total;
      }
    } catch (error) {
      if (!request.signal.aborted) locationError = error instanceof Error ? error.message : 'Could not find location records.';
    } finally { if (!request.signal.aborted) finding = false; }
  }
  function startDrawing(area?:PlanArea) {
    drawing = area ? area.points.map(([px,py])=>[px,py]) : [];
    editing = area?.location_uid || ''; location = editing; locationLabel = ''; areaLabel = area?.label || ''; areaGroup = area?.group || '';
    recordQuery = ''; x = undefined; y = undefined; pointError = '';
    if (!editing) void findLocations();
  }
  function mark(point:PlanPoint) {
    if (!drawing || drawing.length >= 32 || drawing.some(([px,py]) => px===point[0] && py===point[1])) return;
    drawing.push(point); pointError = '';
  }
  function endDrawing() {
    drawing = null; editing = ''; location = ''; areaLabel = ''; areaGroup = ''; pointError = '';
  }
  function keepArea() {
    if (!drawing || !location || !areaLabel.trim()) return;
    const area = drawing.reduce((sum,[ax,ay],i) => {
      const [bx,by] = drawing![(i+1)%drawing!.length];
      return sum + ax*by - ay*bx;
    }, 0);
    if (drawing.length < 3 || Math.abs(area) < 100) { pointError = 'Mark at least three corners around an enclosed area.'; return; }
    const next = {location_uid:location,label:areaLabel.trim(),...(areaGroup.trim() ? {group:areaGroup.trim()} : {}),points:drawing.map(([px,py]):PlanPoint=>[px,py])};
    const previous = plan.areas.findIndex(value => value.location_uid === editing);
    if (previous >= 0) plan.areas[previous] = next;
    else plan.areas.push(next);
    endDrawing();
  }
</script>

<div class="plan-settings">
  <fieldset>
    <legend>Blueprint</legend>
    <label>Choose a plan file<input type="file" accept=".png,.jpg,.jpeg,.webp,.pdf" disabled={selecting}
      onchange={event => { void pickFile(event.currentTarget.files?.[0]); event.currentTarget.value = ''; }} /></label>
    <p>Use an image or a page from a PDF. Uploading adds the source image to your Drive. Saving the workspace publishes the plan to people who can open this module.</p>
    {#if file}<p>{file.name}</p>{/if}
    {#if pdf}
      <label>PDF page (of {pdf.pdf.numPages})<input type="number" min="1" max={pdf.pdf.numPages} step="1" bind:value={pageNumber} disabled={selecting}/></label>
    {/if}
    <button class="button" type="button" disabled={!file || selecting} onclick={() => void uploadImage()}>Upload plan</button>
    {#if selecting}<p role="status">{progress == null ? 'Preparing the plan…' : progress === 100 ? 'Confirming storage…' : 'Uploading the plan…'}</p>{/if}
    {#if progress != null}<progress aria-label="Plan upload" max="100" value={progress}></progress>{/if}
    {#if fileError}<p class="notice error" role="alert">{fileError}</p>{/if}
    {#if imageError && !draftImage}<p class="notice error" role="alert">{imageError}</p>{/if}
  </fieldset>
  <fieldset>
    <legend>Areas and locations</legend>
    <p>Create location records in {module.name}. Draw one area per location so people can find it even if its name changes.</p>
    {#if imageUrl}
      <PlanBoard url={imageUrl} areas={plan.areas} selected={editing} draft={drawing} onArea={uid=>{const area=plan.areas.find(value=>value.location_uid===uid); if(area && !drawingActive) startDrawing(area);}} onPoint={mark} onImageError={() => imageError = 'Could not display the plan image.'}/>
      {#if !drawingActive}
        <button class="button" type="button" disabled={selecting || plan.areas.length>=1024} onclick={() => startDrawing()}>Draw an area</button>
      {/if}
      {#if plan.areas.length && !drawingActive}
        <label>Edit an existing area<select aria-label="Edit an existing area" value="" onchange={event=>{const area=plan.areas.find(value=>value.location_uid===event.currentTarget.value); if(area)startDrawing(area);}}>
          <option value="">Choose an area</option>{#each plan.areas as area (area.location_uid)}<option value={area.location_uid}>{area.label}</option>{/each}
        </select></label>
      {/if}
      {#if drawing}
        <p role="status">Click the corners on the plan. {drawing.length} of 32 corners marked.</p>
        <div class="actions">
          <button class="button small" type="button" disabled={!drawing.length} onclick={() => drawing?.pop()}>Undo corner</button>
          <button class="button small" type="button" disabled={!drawing.length} onclick={() => drawing = []}>Redraw</button>
        </div>
        <details>
          <summary>Enter a corner by coordinates</summary>
          <div class="actions">
            <label>Horizontal (%)<input type="number" min="0" max="100" step=".01" bind:value={x}/></label>
            <label>Vertical (%)<input type="number" min="0" max="100" step=".01" bind:value={y}/></label>
            <button type="button" class="button small" disabled={x==null || y==null || x<0 || x>100 || y<0 || y>100}
              onclick={() => {if (x!=null && y!=null) mark([Math.round(x*100),Math.round(y*100)]);}}>Add corner</button>
          </div>
        </details>
        <label>Area label<input bind:value={areaLabel} placeholder="Block B, Plot B-14" maxlength="80"/></label>
        <label>Block or group <input bind:value={areaGroup} placeholder="Optional group name" maxlength="80" />
          <small>Areas with the same group appear together. A code like B-14 is grouped under Block B when this is blank.</small>
        </label>
        {#if !editing}
          <label>Find a location record<input type="search" bind:value={recordQuery} maxlength="150"
            onkeydown={event=>{if(event.key==='Enter'){event.preventDefault();void findLocations();}}}/></label>
          <button class="button small" type="button" disabled={finding} onclick={() => void findLocations()}>Find location</button>
          {#if locationError}<p class="notice error" role="alert">{locationError}</p>{/if}
          {#if finding}<p role="status">Finding locations…</p>{/if}
          <label>Location record<select aria-label="Location record" value={location} onchange={event=>{location=event.currentTarget.value; locationLabel=event.currentTarget.selectedOptions[0]?.text||'';}}>
            <option value="">Choose a record</option>
            {#if location && !matches.some(record=>record.uid===location)}<option value={location}>{locationLabel}</option>{/if}
            {#each matches as record (record.uid)}<option value={record.uid} disabled={plan.areas.some(area=>area.location_uid===record.uid)}>{recordTitle(record)} · {record.uid.slice(0,8)}</option>{/each}
          </select></label>
          <div class="actions">
            <button type="button" class="button small" disabled={finding || recordPage===1} onclick={() => void findLocations(recordPage-1)}>Previous locations</button>
            <button type="button" class="button small" disabled={finding || !moreLocations} onclick={() => void findLocations(recordPage+1)}>Next locations</button>
          </div>
        {/if}
        {#if pointError}<p class="notice error" role="alert">{pointError}</p>{/if}
        <div class="actions">
          <button type="button" class="button primary" disabled={drawing.length<3 || !location || !areaLabel.trim()} onclick={keepArea}>{editing?'Update area':'Add area'}</button>
          <button type="button" class="button" onclick={endDrawing}>Cancel drawing</button>
          {#if editing}<button type="button" class="button danger-text" onclick={() => {plan.areas=plan.areas.filter(area=>area.location_uid!==editing); endDrawing();}}>Remove area</button>{/if}
        </div>
      {/if}
      <p>{plan.areas.length} {plan.areas.length === 1 ? 'area' : 'areas'} in the draft.</p>
    {/if}
  </fieldset>
  <fieldset>
    <legend>Records people can find</legend>
    <label>Record source<select aria-label="Record source" value={plan.source_module_uid} onchange={event=>changeSource(event.currentTarget.value)}>
      <option value={module.uid}>Location records in {module.name}</option>
      {#each modules.filter(item=>item.uid!==module.uid) as item (item.uid)}<option value={item.uid}>{item.name}</option>{/each}
    </select></label>
    {#if sourceError}<p class="notice error" role="alert">{sourceError}</p>{/if}
    {#if plan.source_module_uid!==module.uid || relationshipChoices.length}
      <label>Relationship to the location<select aria-label="Relationship to the location" bind:value={plan.relationship_field}>
        <option value="">{plan.source_module_uid === module.uid ? 'Use each location record itself' : 'Choose a relationship'}</option>
        {#each relationshipChoices as field (field.uid)}<option value={field.key}>{field.label}</option>{/each}
      </select></label>
      {#if plan.source_module_uid!==module.uid && !relationshipChoices.length}<p>Add a Relationship field in the source module that points to {module.name}.</p>{/if}
    {/if}
    <label>Record title<select aria-label="Record title" bind:value={plan.title_field}>
      <option value="">Choose a field</option>{#each textFields as field (field.uid)}<option value={field.key}>{field.label}</option>{/each}
    </select></label>
    <details>
      <summary>Search fields</summary>
      <p>Area labels and a searchable record title are included by default.</p>
      {#each textFields.filter(field=>field.searchable) as field (field.uid)}
        <label class="checkbox"><input type="checkbox" checked={plan.search_fields.includes(field.key)}
          disabled={plan.search_fields.length>=8&&!plan.search_fields.includes(field.key)}
          onchange={event=>toggle(plan.search_fields,field.key,event.currentTarget.checked)}/>{field.label}</label>
      {/each}
    </details>
    <label>Area status field<select aria-label="Area status field" value={plan.status_field || ''}
      onchange={event=>changeStatusField(event.currentTarget.value)}>
      <option value="">Show record counts only</option>
      {#each textFields.filter(field=>field.field_type==='select') as field (field.uid)}
        <option value={field.key}>{field.label}</option>
      {/each}
    </select></label>
    {#if statusOptions.length}
      <details>
        <summary>Statuses to count as active</summary>
        <p>Check the values that should be included in the active count for an area.</p>
        {#each statusOptions as option (option.value)}
          <label class="checkbox"><input type="checkbox" checked={plan.active_statuses?.includes(option.value) || false}
            disabled={(plan.active_statuses?.length || 0)>=32&&!plan.active_statuses?.includes(option.value)}
            onchange={event=>toggle(plan.active_statuses ??= [],option.value,event.currentTarget.checked)}/>{option.label || option.value}</label>
        {/each}
      </details>
      {#if statusOptions.length > 1}
        <details class="status-order">
          <summary>Status count order</summary>
          <p>Counts follow the Select field’s option order. Use the arrows to set a different order for this plan.</p>
          <ol aria-label="Status count order">
            {#each orderedStatuses as option, index (option.value)}
              <li>
                <span>{option.label}</span>
                <div class="actions">
                  <button class="button small" type="button" title="Move up"
                    aria-label={'Move ' + option.label + ' up'} disabled={index === 0}
                    onclick={()=>moveStatus(index,-1)}><ArrowUp size={16}/></button>
                  <button class="button small" type="button" title="Move down"
                    aria-label={'Move ' + option.label + ' down'} disabled={index === orderedStatuses.length - 1}
                    onclick={()=>moveStatus(index,1)}><ArrowDown size={16}/></button>
                </div>
              </li>
            {/each}
          </ol>
          <button class="button small" type="button" disabled={!plan.status_order?.length}
            onclick={()=>plan.status_order=[]}>Use Select field order</button>
        </details>
      {/if}
    {/if}
    <details>
      <summary>Details shown on click</summary>
      {#each textFields as field (field.uid)}<label class="checkbox"><input type="checkbox" checked={plan.detail_fields.includes(field.key)}
        disabled={plan.detail_fields.length>=8&&!plan.detail_fields.includes(field.key)}
        onchange={event=>toggle(plan.detail_fields,field.key,event.currentTarget.checked)}/>{field.label}</label>{/each}
    </details>
  </fieldset>
</div>

<style>
  .plan-settings,fieldset { display:grid; gap:.6rem; min-width:0; }
  fieldset { border:1px solid var(--line); border-radius:var(--card-radius); margin:0; padding:.75rem; }
  legend { font-weight:650; }
  label:not(.checkbox) {display:grid;gap:.25rem;min-width:0;}
  label.checkbox {display:flex; align-items:baseline;gap:.4rem;margin:.35rem 0;}
  input:not([type=checkbox]),select,progress {width:100%;min-width:0;}
  .actions {display:flex;flex-wrap:wrap;gap:.4rem;align-items:end;}
  .actions label {flex:1 1 6rem;}
  .status-order p {margin-block:.5rem;}
  .status-order ol {display:grid;gap:.25rem;margin:.5rem 0;padding:0;list-style:none;}
  .status-order li {display:flex;justify-content:space-between;align-items:center;gap:.5rem;min-width:0;padding:.3rem .5rem;border:1px solid var(--line);border-radius:var(--control-radius);}
  .status-order li span {overflow-wrap:anywhere;}
  .status-order .actions {flex:none;}
  p {margin:0;color:var(--muted);overflow-wrap:anywhere;}
  .button {justify-self:start;}
</style>
