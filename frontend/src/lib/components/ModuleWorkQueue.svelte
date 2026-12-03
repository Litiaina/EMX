<script lang="ts">
  import {onDestroy,untrack} from 'svelte';
  import Search from '@lucide/svelte/icons/search';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import X from '@lucide/svelte/icons/x';
  import {loadWorkflow,loadWorkQueue,type WorkflowConfiguration,type WorkQueue} from '../api/workflows';
  import {focusDialog} from '../util/focusDialog';

  let {moduleUid,moduleName,revision=0,onOpen,inline=false,title='Approval queue',description=''}:{
    moduleUid:string; moduleName:string; revision?:number; onOpen:(uid:string)=>void;
    inline?:boolean; title?:string; description?:string;
  }=$props();

  const headingId=$props.id();
  let configuration=$state<WorkflowConfiguration|null>(null);
  let open=$state(false);
  let queue=$state<WorkQueue|null>(null);
  let loading=$state(false);
  let error=$state('');
  let configError=$state('');
  let stageFilter=$state('');
  let search=$state('');
  let query=$state('');
  let actionable=$state(false);
  let after=$state('');
  let previous=$state<string[]>([]);
  let controller:AbortController|undefined;
  let configController:AbortController|undefined;
  let trigger=$state<HTMLButtonElement>();
  let dead=false;

  $effect(()=>{
    moduleUid;
    revision;
    untrack(()=>void configurationChanged());
  });

  onDestroy(()=>{
    dead=true;
    controller?.abort();
    configController?.abort();
  });

  async function configurationChanged(){
    configController?.abort();
    const request=new AbortController();
    configController=request;
    configError='';
    try{
      const next=await loadWorkflow(moduleUid,request.signal);
      if(request.signal.aborted||dead)return;
      const changed=next.revision!==configuration?.revision;
      configuration=next;
      if(changed){
        stageFilter='';
        after='';
        previous=[];
      }
      if(open||inline)void reload();
    }catch(reason){
      if(!request.signal.aborted&&!dead)configError=reason instanceof Error?reason.message:String(reason);
    }
  }

  async function reload(){
    controller?.abort();
    const request=new AbortController();
    controller=request;
    loading=true;
    error='';
    try{
      const result=await loadWorkQueue(moduleUid,{after,state:stageFilter,actionable,q:query},request.signal);
      if(request.signal.aborted||dead)return;
      queue=result;
      if(result.enabled&&result.configuration_revision!==configuration?.revision)void configurationChanged();
    }catch(reason){
      if(!request.signal.aborted&&!dead)error=reason instanceof Error?reason.message:String(reason);
    }finally{
      if(controller===request)loading=false;
    }
  }

  function filtersChanged(){
    after='';
    previous=[];
    void reload();
  }

  function close(){
    open=false;
    controller?.abort();
    loading=false;
    trigger?.focus();
  }

  function next(){
    if(!queue?.has_next||!queue.next_cursor)return;
    previous.push(after);
    after=queue.next_cursor;
    void reload();
  }

  function back(){
    if(!previous.length)return;
    after=previous.pop()!;
    void reload();
  }

  function review(uid:string){
    if(!inline)close();
    onOpen(uid);
  }
</script>

{#if inline}
  <section class="approval-queue" aria-labelledby={headingId}>
    <header class="queue-heading">
      <div><h2 id={headingId}>{title}</h2>{#if description}<p>{description}</p>{/if}</div>
      {#if configuration?.definition.enabled}<button class="button" type="button" disabled={loading} onclick={reload}>Refresh queue</button>{/if}
    </header>
    {#if configError}
      <p class="notice error" role="alert">{configError} <button class="button" type="button" onclick={configurationChanged}>Retry loading the process</button></p>
    {:else if !configuration}
      <p role="status">Loading the approval process…</p>
    {:else if !configuration.definition.enabled}
      <p class="notice">This module’s approval process is disabled. Earlier decisions are still available in saved records.</p>
    {:else}
      {@render queueContent()}
    {/if}
  </section>
{:else}
  {#if configuration?.definition.enabled}
    <button bind:this={trigger} class="button" type="button" onclick={()=>{open=true;void reload();}}>Work queue</button>
  {:else if configError}
    <button class="button" type="button" title={configError} onclick={configurationChanged}>Retry process availability</button>
  {/if}
  {#if open}
    <div class="overlay work-queue-overlay" role="presentation" onclick={event=>{if(event.target===event.currentTarget)close();}}>
      <div class="dialog work-queue" role="dialog" aria-modal="true" aria-labelledby={headingId} tabindex="-1" use:focusDialog onkeydown={event=>{if(event.key==='Escape'){event.preventDefault();event.stopPropagation();close();}}}>
        <header class="dialog-head">
          <div><p class="eyebrow">Module · {moduleName}</p><h2 id={headingId}>{configuration?.definition.name||'Work queue'}</h2><p>Find records by stage and open a record to take an action.</p></div>
          <button class="button" type="button" onclick={close}>Close queue</button>
        </header>
        {@render queueContent()}
      </div>
    </div>
  {/if}
{/if}

{#snippet queueContent()}
  <div class="queue-body">
    <form class="queue-filters" role="search" aria-label="Search approval queue" onsubmit={event=>{event.preventDefault();query=search.trim();filtersChanged();}}>
      <label>Search by title<input type="search" bind:value={search} maxlength="200"/></label>
      <button class="button module-action-icon" type="submit" aria-label="Search" title="Search"><Search size={17} aria-hidden="true"/></button>
      {#if query}<button class="button module-action-icon" type="button" aria-label="Clear search" title="Clear search" onclick={()=>{query='';search='';filtersChanged();}}><X size={17} aria-hidden="true"/></button>{/if}
      <label>Stage
        <select bind:value={stageFilter} onchange={filtersChanged}>
          <option value="">All stages</option>
          {#each configuration?.definition.states||[] as stage (stage.key)}<option value={stage.key}>{stage.name}</option>{/each}
        </select>
      </label>
      <label class="checkbox"><input type="checkbox" bind:checked={actionable} onchange={filtersChanged}/>Only records where I may act</label>
      {#if !inline}<button class="button module-action-icon" type="button" aria-label="Refresh queue" title="Refresh queue" disabled={loading} onclick={reload}><RefreshCw size={17} aria-hidden="true"/></button>{/if}
    </form>
    {#if error}<p class="notice error" role="alert">{error}</p>{/if}
    {#if loading}<p class="muted" role="status">Loading approval queue…</p>{/if}
    {#if queue&&!loading&&!queue.enabled}
      <p class="notice">This process has been disabled. Its history is preserved in each record.</p>
    {:else if queue?.items.length}
      <div class="table-wrap" aria-busy={loading}>
        <table>
          <thead><tr><th scope="col">Record</th><th scope="col">Current stage</th><th scope="col">Available actions</th><th scope="col"><span class="sr-only">Review</span></th></tr></thead>
          <tbody>
            {#each queue.items as item (item.uid)}
              {@const actions=item.actions?.filter(action=>!action.blocked_reason)||[]}
              <tr>
                <td><strong>{item.title}</strong></td>
                <td><span class="column-value column-badge" data-tone={item.state_tone || 'slate'}>{item.state_name}</span>{#if item.restarted}<small>Changed since review</small>{/if}</td>
                <td>{actions.length?actions.map(action=>action.name).join(' · '):'None for your account'}
                  {#if actions.some(action=>action.missing_fields.length)}<small>Required information is incomplete</small>{/if}
                </td>
                <td><button class="button" type="button" disabled={loading} onclick={()=>review(item.uid)}>Review record</button></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else if queue&&!loading&&!error}
      <p class="empty-state compact">No records match this queue.</p>
    {/if}
  </div>
  {#if previous.length||queue?.has_next}
    <footer><button class="button" type="button" disabled={loading||!previous.length} onclick={back}>Previous</button><button class="button" type="button" disabled={loading||!queue?.has_next} onclick={next}>Next</button></footer>
  {/if}
{/snippet}

<style>
  .approval-queue,.work-queue{min-width:0}
  .approval-queue{border:1px solid var(--line);border-radius:var(--card-radius);background:var(--surface)}
  .work-queue{width:min(72rem,100%);max-height:calc(100dvh - 2rem);display:flex;flex-direction:column;padding:0;overflow:hidden}
  .queue-heading,.dialog-head{padding:1rem;margin:0;border-bottom:1px solid var(--line);gap:1rem}
  .queue-heading{display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap}
  header h2{font-size:1.18rem;margin:0}
  header p{color:var(--muted);margin:.4rem 0 0;white-space:pre-wrap}
  .queue-body{padding:1rem;overflow:auto;min-height:0}
  .queue-filters{display:flex;align-items:end;gap:.55rem .8rem;flex-wrap:wrap;margin-bottom:1rem}
  .queue-filters label:not(.checkbox){display:grid;gap:.3rem;min-width:min(100%,10rem)}
  .queue-filters .checkbox{display:flex;gap:.45rem;align-items:center;min-height:2.2rem}
  .table-wrap th{color:var(--text-2);background:var(--surface-2);border-color:var(--line)}
  .table-wrap td{white-space:normal;overflow-wrap:anywhere;border-color:var(--line);vertical-align:middle}
  .table-wrap td:last-child{width:1%;white-space:nowrap;text-align:right}
  .table-wrap table{min-width:34rem}
  small{display:block;font-size:.85em;color:var(--muted);margin-top:.25rem}
  footer{padding:.85rem 1rem;border-top:1px solid var(--line);display:flex;justify-content:flex-end;gap:.5rem}
  .approval-queue>.notice,.approval-queue>p{margin:1rem}
  @media(max-width:600px){.work-queue{max-height:calc(100dvh - 1rem)}}
</style>
