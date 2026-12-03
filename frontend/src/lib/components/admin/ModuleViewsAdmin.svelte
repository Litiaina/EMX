<script lang="ts">
  import {onMount,onDestroy,tick} from 'svelte';
  import {flip} from 'svelte/animate';
  import {cubicOut} from 'svelte/easing';
  import ArrowDown from '@lucide/svelte/icons/arrow-down';
  import ArrowLeft from '@lucide/svelte/icons/arrow-left';
  import ArrowRight from '@lucide/svelte/icons/arrow-right';
  import ArrowUp from '@lucide/svelte/icons/arrow-up';
  import GripVertical from '@lucide/svelte/icons/grip-vertical';
  import Plus from '@lucide/svelte/icons/plus';
  import Check from '@lucide/svelte/icons/check';
  import type {FieldDefinition,ModuleDefinition,SchemaResponse} from '../../api/domain';
  import type {Session} from '../../api/types';
  import {loadModuleWorkspace,saveModuleWorkspace,type ModuleLayout,type ModuleViewKind,type RecordSection} from '../../api/moduleViews';
  import {moduleView,presetLayout,viewNames,type LayoutPreset} from '../../util/moduleViews';
  import {reduceMotion,tabIndicator,tabPanel} from '../../util/tabIndicator';
  import {requestConfirmation} from '../../confirmation';
  import ModuleWorkspace from '../ModuleWorkspace.svelte';
  import PlanSettings from './PlanSettings.svelte';

  let {module,schema,session,dirty=$bindable(false)}:{module:ModuleDefinition;schema:SchemaResponse;session:Session;dirty?:boolean}=$props();
  const screens:Record<ModuleViewKind,{task:string;help:string}> = {
    records:{task:'List records in a table',help:'Use columns for a register, such as all requests or all customers.'},
    cards:{task:'Browse people or items as cards',help:'Use a name and a few details for each contact, employee or project.'},
    form:{task:'Collect information in a form',help:'Open directly to the fields people fill in when they create a record.'},
    board:{task:'Show work by stage',help:'Group records in columns, such as prospects, proposals and won deals. Set up the stages under Process & actions.'},
    queue:{task:'Give reviewers an approval queue',help:'Show records by stage so reviewers can find the next decision. Enable a process under Process & actions.'},
    overview:{task:'Summarize activity',help:'Show counts, totals and a short list of records on one screen.'},
    documents:{task:'Browse attached documents',help:'Show records with files. First add a File Attachment field.'},
    ledger:{task:'Work with accounting entries',help:'Show journals and balances. Enable Accounting under Accounting & stock first.'},
    profiles:{task:'Read complete records in boxes',help:'See grouped fields and attached files in a vertical list. Use form sections to organize the fields.'},
    plan:{task:'Find records on a plan',help:'Upload your own drawing and link areas on it to records.'},
    inventory:{task:'Work with inventory',help:'Show stock and movements. Enable Inventory under Accounting & stock first.'},
  };
  const steps=['Add screens','Choose what to show','Preview & save'] as const;
  const empty=():ModuleLayout=>({default_view:'',views:[],sections:[]});
  let layout=$state<ModuleLayout>(empty());
  let baseline=$state('');
  let revision=$state(0);
  let selected=$state('');
  let step=$state(0);
  let choosing=$state(false);
  let widePreview=$state(false);
  let drag=$state('');
  let busy=$state(true);
  let saving=$state(false);
  let planUploading=$state(false);
  let planImages=$state<Record<string,string>>({});
  let error=$state('');
  let notice=$state('');
  let preset=$state<LayoutPreset>('information');
  let exampleRevision=$state(0);
  let heading=$state<HTMLElement>();
  let stepPanel=$state<HTMLElement>();
  let controller:AbortController|undefined;
  let disposed=false;
  const active=$derived(layout.views.find(view=>view.id===selected));
  const allFields=$derived(schema.fields.filter(field=>field.active));
  const publicFields=$derived(allFields.filter(field=>String(field.config.access_scope||'module')==='module'));
  const assignedFields=$derived(new Set(layout.sections.flatMap(section=>section.fields)));
  const issues=$derived([
    ...layout.views.filter(view=>view.kind==='plan').flatMap(view=>{
      const plan=view.plan;
      if(!plan?.image||!plan.areas.length||!plan.title_field||(plan.source_module_uid!==module.uid&&!plan.relationship_field)){
        return [`${view.name}: upload a blueprint, mark an area and finish setting up the record source and title.`];
      }
      return [];
    }),
    ...layout.views.filter(view=>!view.name.trim()).map(()=> 'Give each screen a name.'),
    ...layout.sections.filter(section=>!section.name.trim()||!section.fields.length).map(()=> 'Give each form section a name and add at least one field.'),
  ]);

  const reorderMotion={duration:()=>reduceMotion()?0:180,easing:cubicOut};

  $effect(()=>{dirty=!!baseline&&JSON.stringify(layout)!==baseline;});
  onMount(()=>void load());
  onDestroy(()=>{disposed=true;controller?.abort();clearPlanImages();});
  function clearPlanImages(){
    for(const url of Object.values(planImages))URL.revokeObjectURL(url);
    planImages={};
  }
  function setPlanImage(id:string,url:string){
    if(planImages[id]) URL.revokeObjectURL(planImages[id]);
    planImages[id]=url;
  }
  function newPlan(){
    return {image:null,source_module_uid:module.uid,relationship_field:'',title_field:'',search_fields:[],detail_fields:[],areas:[]};
  }

  async function load(){
    controller?.abort();
    const request=new AbortController();controller=request;
    busy=true;error='';notice='';
    try{
      const result=await loadModuleWorkspace(module.uid,request.signal);
      if(request.signal.aborted)return;
      install(result.layout,result.revision);
      step=0;
    }catch(reason){if(!request.signal.aborted)error=reason instanceof Error?reason.message:'Could not load the layout.';}
    finally{if(controller===request)busy=false;}
  }
  function install(result:ModuleLayout,nextRevision:number){
    clearPlanImages();layout=result;revision=nextRevision;
    baseline=JSON.stringify(result);
    if(!layout.views.some(view=>view.id===selected))selected=layout.default_view;
    choosing=!layout.views.length;
    dirty=false;
  }
  function add(kind:ModuleViewKind){
    if(layout.views.length>=12)return;
    const id='view-'+crypto.randomUUID().slice(0,12);
    const view=moduleView(id,kind);
    if(kind==='plan')view.plan=newPlan();
    layout.views.push(view);
    selected=id;choosing=false;
    if(!layout.default_view)layout.default_view=id;
  }
  function remove(id:string){
    const index=layout.views.findIndex(view=>view.id===id);
    if(index<0)return;
    layout.views.splice(index,1);
    if(planImages[id]){URL.revokeObjectURL(planImages[id]);delete planImages[id];}
    if(layout.default_view===id)layout.default_view=layout.views[0]?.id||'';
    if(selected===id)selected=layout.views[Math.min(index,layout.views.length-1)]?.id||'';
    if(!selected){step=0;choosing=true;}
  }
  function moveView(id:string,index:number){
    const current=layout.views.findIndex(view=>view.id===id);
    if(current<0||index===current||index<0||index>=layout.views.length)return;
    const [view]=layout.views.splice(current,1);
    layout.views.splice(index,0,view);
  }
  function drop(event:DragEvent,index:number){
    event.preventDefault();
    if(drag)moveView(drag,index);
    drag='';
  }
  function moveEntry<T>(entries:T[],index:number,delta:number){
    const next=index+delta;
    if(next<0||next>=entries.length)return;
    [entries[index],entries[next]]=[entries[next],entries[index]];
  }
  function toggleField(keys:string[],field:FieldDefinition,checked:boolean){
    if(checked)keys.push(field.key);
    else keys.splice(keys.indexOf(field.key),1);
  }
  function fieldName(key:string){return allFields.find(field=>field.key===key)?.label||key;}
  function changeViewType(kind:ModuleViewKind){
    if(!active)return;
    if(active.kind===kind)return;
    active.kind=kind;
    if(kind==='plan')active.plan=newPlan();
    else {
      delete active.plan;
      if(planImages[active.id]){URL.revokeObjectURL(planImages[active.id]);delete planImages[active.id];}
    }
    if(!['cards','documents','overview','profiles'].includes(kind))active.title_field='';
    if(!['cards','documents','overview','records'].includes(kind))active.fields=[];
    if(kind!=='overview')active.summary_fields=[];
  }
  async function go(next:number){
    if(planUploading||next===step||(next>0&&!layout.views.length))return;
    step=next;notice='';
    await tick();
    heading?.focus({preventScroll:true});
    if(heading&&stepPanel){
      const {top,bottom}=heading.getBoundingClientRect();
      const topbar=document.querySelector('.workspace-topbar');
      if(top<(topbar?.getBoundingClientRect().bottom??0)||bottom>window.innerHeight){
        stepPanel.scrollIntoView({block:'start',behavior:reduceMotion()?'instant':'smooth'});
      }
    }
  }
  async function applyPreset(){
    if(layout.views.length&&!await requestConfirmation({
      title:'Replace this draft?',
      description:'This replaces the screens and form sections in the draft.',
      confirmLabel:'Use starting layout',tone:'primary',
    }))return;
    clearPlanImages();layout=presetLayout(preset);
    selected=layout.default_view;choosing=false;
    exampleRevision++;
    notice='Example added to your draft. Select a screen to change it.';
  }
  async function save(){
    if(busy||planUploading||issues.length||!layout.views.length)return;
    busy=true;saving=true;error='';notice='';
    try{
      const result=await saveModuleWorkspace(module.uid,revision,$state.snapshot(layout));
      if(disposed)return;
      install(result.layout,result.revision);
      notice='Workspace saved for '+module.name+'.';
    }catch(reason){if(!disposed)error=reason instanceof Error?reason.message:'Could not save the workspace.';}
    finally{busy=false;saving=false;}
  }
  async function reload(){
    if(!dirty||await requestConfirmation({
      title:'Discard changes to this layout?',
      description:'Reload the layout that users currently see.',
      confirmLabel:'Reload saved layout',tone:'danger',
    }))await load();
  }
</script>

<section class="layout-builder" aria-label="Module layout builder">
  <header class="builder-heading">
    <div><h2>Views & layout</h2><p>Build the screens people will use in {module.name}.</p></div>
    <button class="button" type="button" disabled={busy||planUploading||!dirty} onclick={()=>void reload()}>Reload saved layout</button>
  </header>
  <nav class="builder-steps tab-track" use:tabIndicator aria-label="Layout steps">
    {#each steps as name,index}
      <button type="button" class:current={step===index} aria-current={step===index?'step':undefined} disabled={busy||planUploading||(index>0&&!layout.views.length)} onclick={()=>void go(index)}>
        <span aria-hidden="true">{index+1}</span>{name}
      </button>
    {/each}
  </nav>

  {#if busy&&!baseline}<p role="status">Loading your workspace…</p>
  {:else if !baseline}<p class="notice error" role="alert">{error} <button class="button" type="button" onclick={load}>Retry</button></p>
  {:else}
    <div class="builder-body workspace-enter" class:wide-preview={widePreview} class:plan-editor={step===1&&active?.kind==='plan'}>
      <div class="builder-controls">
        <section class="panel step-panel" bind:this={stepPanel} aria-labelledby="layout-step-heading" aria-busy={busy}>
          <div class="step-content tab-panel" use:tabPanel={step} inert={busy}>
          {#key step}
          {#if step===0}
            <h3 id="layout-step-heading" bind:this={heading} tabindex="-1">What should people be able to do?</h3>
            <p>Add a screen for each job. Call the screens whatever makes sense to your team.</p>
            {#if layout.views.length}{#key exampleRevision}{@render tabs(true)}{/key}{/if}
            {#if choosing}
              <div class="screen-choices workspace-enter" aria-label="Screen types">
                {#each Object.entries(screens) as [kind,option]}
                  <button type="button" disabled={busy||layout.views.length>=12} onclick={()=>add(kind as ModuleViewKind)}>
                    <strong>{option.task}</strong><small>{option.help}</small>
                  </button>
                {/each}
              </div>
            {:else}<button class="button" type="button" disabled={busy||layout.views.length>=12} onclick={()=>choosing=true}><Plus size={15}/>Add another screen</button>{/if}
            {#if active}
              {#key active.id}
              <div class="screen-settings workspace-enter">
              <label>View name<input maxlength="60" bind:value={active.name}/></label>
              <label>What kind of screen?<select value={active.kind} onchange={event=>changeViewType(event.currentTarget.value as ModuleViewKind)}>{#each Object.entries(viewNames) as [kind,label]}<option value={kind}>{label}</option>{/each}</select></label>
              <div class="screen-actions">
                <button class="button small" type="button" disabled={active.id===layout.default_view} onclick={()=>{if(active)layout.default_view=active.id;}}>Open this screen first</button>
                <button class="button small danger-text" type="button" onclick={()=>{if(active)remove(active.id);}}>Remove this screen</button>
              </div>
              </div>
              {/key}
            {/if}
            <details class="example-layout"><summary>Optional examples</summary>
              <p>Use an example as a starting arrangement for your screens.</p>
              <label>Starting layout<select bind:value={preset}><option value="information">Information system</option><option value="crm">CRM</option><option value="erp">Operations</option><option value="accounting">Accounting</option><option value="inventory">Inventory</option><option value="dms">Document management</option><option value="leave">Leave & time off</option></select></label>
              <button class="button small" type="button" onclick={applyPreset}>Use starting layout</button>
            </details>
          {:else if step===1&&active}
            <h3 id="layout-step-heading" bind:this={heading} tabindex="-1">Choose what people see</h3>
            <p>Select a screen to choose its information.</p>
            {@render tabs(false)}
            {#key active.id}
            <div class="screen-settings workspace-enter">
            <h4>{active.name||'Untitled screen'}</h4>
            <p>{screens[active.kind].help}</p>
            {#if active.kind==='plan'&&active.plan}
              {@const planId = active.id}
              <PlanSettings {module} viewId={planId} {schema} {session} plan={active.plan}
                draftImage={planImages[planId] || ''} onImage={url=>setPlanImage(planId,url)} bind:selecting={planUploading}/>
            {/if}
            {#if ['cards','documents','overview','profiles'].includes(active.kind)}
              <label>Show this field as the name<select bind:value={active.title_field}><option value="">First available field</option>{#each publicFields.filter(field=>field.field_type!=='attachments') as field}<option value={field.key}>{field.label}</option>{/each}</select></label>
            {/if}
            {#if ['records','cards','documents','overview'].includes(active.kind)}
              <fieldset>
                <legend>{active.kind==='records'?'Columns in this table':'Fields to show'}</legend>
                {#if active.kind==='records'&&!active.fields.length}<p>Using the module’s default columns. Select fields to give this screen its own columns.</p>{/if}
                {#each publicFields.filter(field=>active?.kind==='records'||field.field_type!=='attachments') as field (field.uid)}
                  <label class="checkbox"><input type="checkbox" checked={active.fields.includes(field.key)} disabled={!active.fields.includes(field.key)&&active.fields.length>=(active.kind==='records'?100:8)} onchange={event=>{if(active)toggleField(active.fields,field,event.currentTarget.checked);}}/>{field.label}</label>
                {:else}<p>Add a field in Fields to display it here.</p>{/each}
                {@render fieldOrder(active.fields)}
              </fieldset>
            {/if}
            {#if active.kind==='overview'}
              <fieldset><legend>Totals to show</legend>
                {#each publicFields.filter(field=>field.config.table_summary&&field.config.table_summary!=='none') as field}
                  <label class="checkbox"><input type="checkbox" checked={active.summary_fields.includes(field.key)} disabled={!active.summary_fields.includes(field.key)&&active.summary_fields.length>=4} onchange={event=>{if(active)toggleField(active.summary_fields,field,event.currentTarget.checked);}}/>{field.label}</label>
                {:else}<p>Set up a total under Column totals to use it here.</p>{/each}
              </fieldset>
            {/if}
            <label>Instructions on this screen<textarea maxlength="300" rows="2" bind:value={active.description} placeholder="For example, enter the request dates before saving."></textarea></label>
            </div>
            {/key}
            <details class="form-sections" open={active.kind==='form'}>
              <summary>Arrange the form and record details</summary>
              <p>Group related fields together, such as Contact details or Request dates.</p>
              {#each layout.sections as part,index}
                {@render sectionControls(part,index)}
              {/each}
              <button class="button small" type="button" disabled={layout.sections.length>=16||!allFields.length} onclick={()=>layout.sections.push({name:'New section',fields:[]})}><Plus size={14}/>Add a section</button>
              {#if !allFields.length}<p>Add fields to the module first.</p>{/if}
            </details>
          {:else}
            <h3 id="layout-step-heading" bind:this={heading} tabindex="-1">Check your workspace</h3>
            <p>Choose a screen below to check its layout. Save when it’s ready for everyone who uses {module.name}.</p>
            {@render tabs(false)}
            <p>First screen <strong>{layout.views.find(view=>view.id===layout.default_view)?.name}</strong></p>
            {#if issues.length}<ul class="notice error">{#each new Set(issues) as issue}<li>{issue}</li>{/each}</ul>{/if}
          {/if}
          {/key}
          </div>
          <footer class="step-actions">
            {#if step>0}<button class="button" type="button" disabled={busy} onclick={()=>void go(step-1)}><ArrowLeft size={15}/>Back</button>{/if}
            {#if step<2}<button class="button primary" type="button" disabled={busy||planUploading||!layout.views.length} onclick={()=>void go(step+1)}>{step===0?'Next: choose what to show':'Next: preview & save'}<ArrowRight size={15}/></button>
            {:else}<button class="button primary" type="button" disabled={busy||planUploading||!dirty||!!issues.length} onclick={()=>void save()}>{saving?'Saving…':'Save workspace layout'}</button>{/if}
          </footer>
          {#if error}<p class="notice error workspace-enter" role="alert">{error}</p>{/if}
          {#if notice}<p class="notice success workspace-enter" role="status">{notice}</p>{/if}
          {#if step===2&&!busy&&!dirty&&layout.views.length}<a class="button small workspace-enter" href={`#module/${encodeURIComponent(module.uid)}`}>Open this module</a>{/if}
        </section>
      </div>

      <aside class="panel preview-panel" aria-label="Workspace preview">
        <header><div><h3>Layout preview</h3><p>Administrator view · read-only preview</p></div>
          <div class="preview-actions">
            <span class="preview-state" class:unsaved={dirty}><span aria-hidden="true"></span>{saving?'Saving…':dirty?'Unsaved changes':'Saved layout'}</span>
            {#if layout.views.length}<button class="button small widen" type="button" aria-pressed={widePreview} onclick={()=>widePreview=!widePreview}>{widePreview?'Side-by-side preview':'Widen preview'}</button>{/if}
          </div>
        </header>
        {#if layout.views.length}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users can scroll the preview while its controls are inert.) -->
          <div class="preview-surface workspace-enter" role="region" aria-label="Scrollable preview" tabindex="0">
            <div inert aria-hidden="true"><ModuleWorkspace {module} {session} preview={{layout,viewId:selected,schema,planImage:planImages[selected]}}/></div>
          </div>
        {:else}
          <div class="preview-empty workspace-enter"><h4>Your first screen appears here</h4><p>Choose how you want people to work with the module.</p></div>
        {/if}
      </aside>
    </div>
  {/if}
</section>

{#snippet tabs(reorder:boolean)}
  <div class="screen-list" role="list" aria-label="Screens in this module">
    {#each layout.views as view,index (view.id)}
      <div class="screen-line workspace-enter" class:selected={view.id===selected} role="listitem" animate:flip={reorderMotion}
        ondragover={event=>{if(drag)event.preventDefault();}} ondrop={event=>drop(event,index)}>
        <button type="button" class="screen-select" disabled={planUploading} aria-pressed={view.id===selected} draggable={reorder} ondragstart={event=>{
          if(!reorder)return;
          drag=view.id;
          event.dataTransfer?.setData('text/plain',view.id);
        }} ondragend={()=>drag=''} onclick={()=>selected=view.id}>
          {#if reorder}<GripVertical size={14}/>{/if}<span>{view.name||'Untitled screen'}</span>
          {#if view.id===layout.default_view}<small><Check size={12}/> Opens first</small>{/if}
        </button>
        {#if reorder}<div class="reorder-buttons"><button type="button" class="icon-button" aria-label={'Move '+view.name+' earlier'} disabled={index===0} onclick={()=>moveView(view.id,index-1)}><ArrowUp size={15}/></button><button type="button" class="icon-button" aria-label={'Move '+view.name+' later'} disabled={index===layout.views.length-1} onclick={()=>moveView(view.id,index+1)}><ArrowDown size={15}/></button></div>{/if}
      </div>
    {/each}
  </div>
{/snippet}

{#snippet fieldOrder(keys:string[])}
  {#if keys.length>1}
    <ol class="field-order" aria-label="Display order">
      {#each keys as key,index (key)}
        <li animate:flip={reorderMotion}><span>{fieldName(key)}</span><div class="reorder-buttons"><button type="button" class="icon-button" disabled={!index} aria-label={'Move '+fieldName(key)+' earlier'} onclick={()=>moveEntry(keys,index,-1)}><ArrowUp size={15}/></button><button type="button" class="icon-button" disabled={index===keys.length-1} aria-label={'Move '+fieldName(key)+' later'} onclick={()=>moveEntry(keys,index,1)}><ArrowDown size={15}/></button></div></li>
      {/each}
    </ol>
  {/if}
{/snippet}

{#snippet sectionControls(part:RecordSection,index:number)}
  <fieldset class="section-card"><legend>{part.name||'Form section'}</legend>
    <label>Section name<input maxlength="80" bind:value={part.name}/></label>
    <div class="screen-actions"><button class="button small" type="button" disabled={!index} aria-label={'Move section '+part.name+' earlier'} onclick={()=>moveEntry(layout.sections,index,-1)}>Move up</button><button class="button small" type="button" disabled={index===layout.sections.length-1} aria-label={'Move section '+part.name+' later'} onclick={()=>moveEntry(layout.sections,index,1)}>Move down</button><button class="button small danger-text" type="button" onclick={()=>layout.sections.splice(index,1)}>Remove section</button></div>
    {#each allFields as field (field.uid)}
      <label class="checkbox"><input type="checkbox" checked={part.fields.includes(field.key)} disabled={assignedFields.has(field.key)&&!part.fields.includes(field.key)} onchange={event=>toggleField(part.fields,field,event.currentTarget.checked)}/>{field.label}</label>
    {/each}
    {@render fieldOrder(part.fields)}
  </fieldset>
{/snippet}

<style>
  .layout-builder{min-width:0;container-type:inline-size;container-name:layout-builder}
  .builder-heading,.step-actions,.screen-actions{display:flex;justify-content:space-between;align-items:center;gap:.65rem;flex-wrap:wrap}
  .builder-heading h2{font-size:1.25rem;margin:0}
  p{margin:.35rem 0 .65rem;color:var(--muted);line-height:1.45}
  .builder-steps{display:flex;gap:.45rem;flex-wrap:wrap;padding:.8rem 0}
  .builder-steps button{display:flex;align-items:center;gap:.45rem;border:1px solid var(--line);border-radius:var(--control-radius);padding:.4rem .65rem;background:var(--surface);color:var(--text-2);font:inherit;font-weight:600}
  .builder-steps:global([data-tab-marker]) button{background:transparent;}
  .builder-steps button:hover:not(:disabled,.current){background:var(--surface-2);border-color:var(--line-strong)}
  .builder-steps button.current{color:var(--primary-text)}
  .builder-steps:not(:global([data-tab-marker])) button.current{background:color-mix(in srgb,var(--primary) 10%,var(--surface));border-color:color-mix(in srgb,var(--primary) 40%,var(--line))}
  .builder-steps:global([data-tab-marker]) button.current{border-color:transparent}
  .builder-steps span{border-radius:50%;min-width:1.35em;height:1.35em;background:var(--surface-2);display:grid;place-items:center;font-size:.8em}
  .builder-steps .current span{background:color-mix(in srgb,var(--primary) 18%,var(--surface))}
  .builder-body{display:grid;grid-template-columns:minmax(18rem,1fr) minmax(23rem,1.6fr);gap:1rem;align-items:start}
  .builder-body.plan-editor{grid-template-columns:minmax(0,1fr)}
  .builder-controls,.preview-panel,.preview-surface{min-width:0}
  .step-panel{padding:1rem;scroll-margin-block-start:calc(var(--topbar-height) + 1rem)}
  h3,h4{margin:0 0 .35rem;font-size:1.05rem}
  h4{margin-top:.8rem}
  label:not(.checkbox){display:grid;gap:.25rem;margin-top:.7rem;font-weight:560}
  input,select,textarea{min-width:0;width:100%;box-sizing:border-box}
  .checkbox{display:flex;gap:.45rem;align-items:baseline;padding:.22rem 0}
  .checkbox input{width:auto;flex:none}
  .screen-choices{display:grid;gap:.4rem;margin:.5rem 0 .8rem}
  .screen-choices button,.screen-select{color:var(--text);font:inherit;text-align:left;overflow-wrap:anywhere}
  .screen-choices button{border:1px solid var(--line);border-radius:var(--control-radius);background:var(--surface-2);padding:.5rem .65rem;display:grid;gap:.25rem}
  .screen-choices button:hover{border-color:var(--line-strong);background:var(--surface-3)}
  .screen-choices small{color:var(--muted);line-height:1.35}
  .screen-list,.field-order{display:grid;gap:.32rem;margin:.7rem 0}
  .screen-line,.field-order li{display:flex;align-items:center;justify-content:space-between;gap:.25rem;border:1px solid var(--line);border-radius:var(--control-radius)}
  .screen-line.selected{background:var(--surface-3);border-color:var(--line-strong)}
  .screen-line:hover:not(.selected){background:var(--surface-2)}
  .screen-select{display:flex;flex:1;align-items:center;gap:.4rem;min-width:0;border:0;background:none;padding:.45rem .55rem}
  .screen-select small{display:inline-flex;align-items:center;gap:.2rem;color:var(--muted);font-size:.8em}
  .screen-actions{justify-content:flex-start;margin:.7rem 0}
  .reorder-buttons{display:flex;flex:none}
  .reorder-buttons>button{width:1.85rem;height:1.85rem;display:grid;place-items:center}
  .field-order{padding:0;list-style:none}
  .field-order li{padding-left:.55rem}
  .example-layout,.form-sections{border-top:1px solid var(--line);margin-top:.9rem;padding-top:.65rem}
  details summary{cursor:pointer;font-weight:640}
  .example-layout .button{margin-top:.45rem}
  fieldset{margin:.8rem 0}
  .step-actions{justify-content:flex-end;border-top:1px solid var(--line);margin-top:1rem;padding-top:.75rem}
  .preview-panel{position:sticky;top:.5rem;overflow:hidden}
  .preview-panel>header{display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:.5rem;padding:.75rem 1rem;border-bottom:1px solid var(--line)}
  .builder-body.wide-preview{grid-template-columns:1fr}.wide-preview .preview-panel{position:static}
  .preview-panel>header p{margin:0;font-size:.82em}
  .preview-actions{display:flex;align-items:center;gap:.6rem;flex-wrap:wrap}
  .preview-state{display:inline-flex;align-items:center;gap:.35rem;color:var(--muted);font-size:.82em}
  .preview-state>span{width:.42rem;height:.42rem;border-radius:50%;background:var(--success)}
  .preview-state.unsaved>span{background:var(--primary)}
  .builder-steps button,.builder-steps span,.screen-line,.screen-choices button,.preview-state>span{
    transition:background-color var(--motion-fast) var(--ease-out),border-color var(--motion-fast) var(--ease-out),color var(--motion-fast) var(--ease-out)
  }
  .preview-surface{overflow:auto;max-height:min(41rem,72dvh);background:var(--surface-2)}
  .preview-empty{padding:2rem 1.25rem;background:var(--surface-2)}
  .preview-empty h4{margin:0}
  @container layout-builder (max-width:43rem){.builder-body{grid-template-columns:1fr}.preview-panel{position:static}.widen{display:none}}
</style>
