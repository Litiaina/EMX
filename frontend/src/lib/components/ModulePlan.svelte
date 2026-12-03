<script lang="ts">
  import {ApiError} from '../api/client';
  import {loadPlanImage,searchPlan,type ModuleView,type PlanMatch,type PlanMatches,type PlanSummary} from '../api/moduleViews';
  import {recordFieldText} from '../util/moduleViews';
  import {optionLabel} from '../util/formRules';
  import {optionTone} from '../util/readingPreferences';
  import MapIcon from '@lucide/svelte/icons/map';
  import Pin from '@lucide/svelte/icons/map-pin';
  import Search from '@lucide/svelte/icons/search';
  import FileText from '@lucide/svelte/icons/file-text';
  import {fileLinkHash} from '../api/fileLinks';
  import PlanBoard from './PlanBoard.svelte';

  let {moduleUid,view,revision,preview=false,imageOverride='',onOpen}:
    {moduleUid:string;view:ModuleView;revision:number;preview?:boolean;imageOverride?:string;
      onOpen:(module:string,record:string)=>void}=$props();
  const plan=$derived(view.plan);
  const areas=$derived(plan?.areas||[]);
  const areaNames=$derived(new Map(areas.map(area=>[area.location_uid,area.label])));
  let image=$state('');
  let imageError=$state('');
  let imageRetry=$state(0);
  let query=$state('');
  let searchDocuments=$state(false);
  let areaFilter=$state('');
  let selected=$state('');
  let result=$state<PlanMatches|null>(null);
  let searchError=$state('');
  let searching=$state(false);
  let searchAgain=$state(0);
  let changed=$state(false);
  let currentSearch:AbortController|undefined;
  let currentScope='';
  const namedAreas=$derived(query.trim()
    ? areas.filter(area=>area.label.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()))
    : []);
  const highlights=$derived(new Set([...namedAreas.map(area=>area.location_uid),...(result?.items.map(item=>item.area_uid)||[])]));
  const visibleImage=$derived(imageOverride||image);
  const selectedTitle=$derived(areaNames.get(areaFilter)||'Search results');
  const overviewMode=$derived(!searchDocuments&&!areaFilter&&!query.trim());

  $effect(()=>{
    const module=moduleUid,id=view.id,version=plan?.image?.version_uid;
    imageRetry;
    if(!version||imageOverride)return;
    const request=new AbortController();
    let url='';
    image='';imageError='';
    void loadPlanImage(module,id,version,request.signal).then(({blob})=>{
      if(!request.signal.aborted){url=URL.createObjectURL(blob);image=url;}
    },error=>{
      if(!request.signal.aborted)imageError=error instanceof Error?error.message:'Could not open the plan image.';
    });
    return()=>{request.abort();if(url)URL.revokeObjectURL(url);};
  });

  $effect(()=>{
    const params={module:moduleUid,id:view.id,q:query.trim(),area:areaFilter,documents:searchDocuments};
    plan;revision;searchAgain;
    if(preview||!plan){result=null;searching=false;searchError='';changed=false;currentScope='';return;}
    const scope=JSON.stringify(params);
    if(scope!==currentScope){result=null;changed=false;currentScope=scope;}
    const request=new AbortController();
    currentSearch=request;
    searchError='';searching=true;
    const timer=window.setTimeout(()=>void perform(params,null,request),params.q?180:0);
    return()=>{window.clearTimeout(timer);request.abort();currentSearch?.abort();};
  });

  async function perform(params:{module:string;id:string;q:string;area:string;documents:boolean},next:PlanMatches['next'],request:AbortController){
    try{
      const value=await searchPlan(params.module,params.id,params.q,params.area,next,request.signal,params.documents);
      if(request.signal.aborted)return;
      if(!next&&result&&(JSON.stringify(result.summary)!==JSON.stringify(value.summary) ||
        JSON.stringify(result.overview)!==JSON.stringify(value.overview)))changed=true;
      result=next&&result?{...value,items:[...result.items,...value.items]}:value;
      if(!next)selected=params.area||(value.items.some(item=>item.area_uid===selected)?selected:'')
        || value.items[0]?.area_uid || namedAreas[0]?.location_uid || '';
    }catch(error){
      if(!request.signal.aborted){
        if(error instanceof ApiError&&[401,403,404].includes(error.status))result=null;
        searchError=error instanceof Error?error.message:'Could not search the plan.';
      }
    }finally{if(!request.signal.aborted)searching=false;}
  }

  function more(){
    if(!result?.next||searching)return;
    const request=new AbortController();
    currentSearch=request;searching=true;searchError='';
    void perform({module:moduleUid,id:view.id,q:query.trim(),area:areaFilter,documents:searchDocuments},result.next,request);
  }
  function choose(uid:string){areaFilter=uid;selected=uid;query='';}
  function detail(item:PlanMatch,key:string){
    return recordFieldText({values:item.details},key,result?.detail_fields||[]);
  }
  function statusText(status:string|null){
    return status&&result?.status_field?optionLabel(result.status_field,status):status||'No status';
  }
  function statusTone(status:string|null){
    return result?.status_field&&status?optionTone(result.status_field,status):undefined;
  }
</script>

{#snippet counts(summary:PlanSummary, label:string)}
  <dl class="area-summary" aria-label={label}>
    <div><dt>{query.trim()?'Matching records':'Linked records'}</dt><dd>{summary.total.toLocaleString()}</dd></div>
    {#if plan?.active_statuses?.length}<div><dt>Active records</dt><dd>{summary.active.toLocaleString()}</dd></div>{/if}
    {#each summary.counts as entry (entry.status)}
      <div><dt><span class="column-value column-badge" data-tone={statusTone(entry.status)}>{statusText(entry.status)}</span></dt><dd>{entry.count.toLocaleString()}</dd></div>
    {/each}
  </dl>
{/snippet}

<section class="layout-view" aria-label={view.name}>
  {#if !preview}
    <div class="layout-toolbar">
      <label class="search-field"><span>{searchDocuments?'Find a document':'Find a record or area'}</span><div><Search size={16}/><input type="search"
        maxlength="150" bind:value={query} placeholder={searchDocuments?'Filename or words inside a file':'Name, reference number or area'} /></div></label>
      <label><span>Search for</span><select value={String(searchDocuments)} onchange={event=>searchDocuments=event.currentTarget.value==='true'}>
        <option value="false">Records and areas</option><option value="true">Documents</option>
      </select></label>
      <label><span>Go to an area</span><select value={areaFilter} onchange={event=>choose(event.currentTarget.value)}>
        <option value="">All areas</option>
        {#each areas as area (area.location_uid)}<option value={area.location_uid}>{area.label}</option>{/each}
      </select></label>
      <span class="area-count"><Pin size={15}/>{areas.length.toLocaleString()} mapped {areas.length===1?'area':'areas'}</span>
    </div>
  {/if}
  {#if visibleImage&&!imageError}
    <PlanBoard url={visibleImage} {areas} {selected} matches={highlights} onArea={choose}
      onImageError={()=>imageError='Could not display the saved plan image.'}/>
  {:else}
    <div class="plan-placeholder" class:has-image={Boolean(plan?.image)}>
      <MapIcon size={26} aria-hidden="true"/>
      {#if imageError}
        <p role="alert">{imageError}</p>
        <button class="button small" type="button" onclick={()=>{imageError='';imageRetry++;}}>Retry image</button>
      {:else}
        <p role="status">{plan?.image?'Loading plan image…':'Upload a blueprint to preview this layout.'}</p>
      {/if}
    </div>
  {/if}
  {#if !preview}
    <section class="plan-inspector" aria-label="Records on the plan" aria-busy={searching}>
      <header>
        <div><h2>{overviewMode?'All areas':searchDocuments?(areaFilter?`Documents in ${selectedTitle}`:'Documents on the plan'):selectedTitle}</h2>
          {#if changed}<small role="status">Counts updated</small>{/if}
        </div>
        {#if areaFilter}<button class="button small" type="button" onclick={()=>choose('')}>Clear area</button>{/if}
      </header>
      {#if searchError}<p class="notice error" role="alert">{searchError} <button class="button small" type="button" onclick={()=>searchAgain++}>Retry</button></p>{/if}
      {#if result}
        {@render counts(result.summary,'Area counts')}
      {/if}
      {#if searching&&!result}<p role="status">Loading area information…</p>
      {:else if overviewMode && result}
        {#if result.overview?.length}
          <div class="area-groups workspace-enter">
            {#each result.overview as group (group.name)}
              <section class="area-group" aria-label={group.name}>
                <header><h3>{group.name}</h3><small>{group.areas.length} mapped {group.areas.length===1?'area':'areas'}</small></header>
                {@render counts(group.summary,`${group.name} counts`)}
                <details open={group.areas.length<=12}>
                  <summary>Areas in {group.name}</summary>
                  <ul>
                    {#each group.areas as area (area.area_uid)}
                      <li>
                        <button type="button" class="area-link" onclick={()=>choose(area.area_uid)}>
                          <span>{area.label}</span><span>{area.summary.total.toLocaleString()} linked</span>
                        </button>
                        {#if plan?.active_statuses?.length || area.summary.counts.length}
                          <ul class="area-statuses" aria-label={`${area.label} status counts`}>
                            {#if plan?.active_statuses?.length}<li>{area.summary.active.toLocaleString()} active</li>{/if}
                            {#each area.summary.counts as entry (entry.status)}
                              <li class="column-value column-badge" data-tone={statusTone(entry.status)}>{statusText(entry.status)} <strong>{entry.count.toLocaleString()}</strong></li>
                            {/each}
                          </ul>
                        {/if}
                      </li>
                    {/each}
                  </ul>
                </details>
              </section>
            {/each}
          </div>
        {:else if result.overview}<p role="status">No mapped areas are available to your account.</p>
        {:else}<p role="status">Area breakdown is unavailable on this server.</p>{/if}
      {:else if !searchError&&!result?.items.length}<p role="status">{searchDocuments?'No matching documents you can view.':'No matching records you can view.'}</p>{/if}
      <div class="plan-results">
        {#each result?.items||[] as item (`${item.record_uid}:${item.area_uid}`)}
          <article class="layout-result" class:focused={selected===item.area_uid}>
            <div class="result-head">
              <button class="result-location" type="button" aria-pressed={selected===item.area_uid} onclick={()=>selected=item.area_uid}>
                <strong>{item.title}</strong><span>{areaNames.get(item.area_uid)}</span>
              </button>
              {#if item.status}<span class="column-value column-badge" data-tone={statusTone(item.status)}>{statusText(item.status)}</span>{/if}
            </div>
            {#if result&&result.detail_fields.length}
              <dl class="record-facts">{#each result.detail_fields as field (field.uid)}<div><dt>{field.label}</dt><dd>{detail(item,field.key)}</dd></div>{/each}</dl>
            {/if}
            {#if item.files?.length}
              <ul class="plan-file-matches" aria-label="Matching documents">
                {#each item.files as file (file.id)}
                  <li><a href={fileLinkHash(file.id)} title={file.file_name}><FileText size={17}/><span>{file.file_name}</span></a></li>
                {/each}
              </ul>
            {/if}
            <button class="button small" type="button" onclick={()=>{if(result)onOpen(result.module_uid,item.record_uid);}}>Open record</button>
          </article>
        {/each}
      </div>
      {#if result?.next}<button class="button" type="button" disabled={searching} onclick={more}>{searching?'Loading…':'More matches'}</button>{/if}
    </section>
  {/if}
</section>

<style>
  .layout-view {display:grid;gap:1rem;min-width:0}
  .layout-toolbar {display:flex;align-items:end;gap:.8rem;flex-wrap:wrap}
  .layout-toolbar label {display:grid;gap:.3rem;font-size:.875rem;min-width:0;flex:0 1 15rem}
  .layout-toolbar .search-field {flex:1 1 17rem;max-width:36rem}
  .layout-toolbar label:has(select) {flex-basis:11.5rem}
  .search-field div {position:relative}
  .search-field div :global(svg) {position:absolute;inset-inline-start:.75rem;top:50%;transform:translateY(-50%);color:var(--muted);pointer-events:none}
  .search-field input {padding-inline-start:2.1rem}
  .layout-toolbar input,.layout-toolbar select {min-width:0;width:100%;font-size:.9rem}
  .area-count {display:flex;gap:.35rem;align-items:center;margin-inline-start:auto;padding:.5rem 0;color:var(--muted);font-size:.825rem}
  .plan-placeholder {display:grid;place-content:center;justify-items:center;gap:.6rem;min-height:8rem;padding:1rem;text-align:center;background:var(--surface-2);border:1px solid var(--line);border-radius:var(--card-radius);color:var(--muted)}
  .plan-placeholder.has-image {min-height:calc(clamp(19rem,53dvh,42rem) + 2.8rem)}
  .plan-inspector {display:grid;gap:1rem;min-width:0;padding:1rem;border:1px solid var(--line);border-radius:var(--card-radius);background:var(--surface)}
  .plan-inspector header,.result-head {display:flex;align-items:start;justify-content:space-between;gap:.5rem;min-width:0;flex-wrap:wrap}
  h2 {margin:0;font-size:1.06rem}
  p,small {margin:0;color:var(--muted)}
  .area-summary {display:flex;flex-wrap:wrap;padding-block:.3rem .75rem;border-bottom:1px solid var(--line);gap:.7rem 1.5rem;margin:0}
  .area-summary div {display:grid;gap:.25rem;min-width:5.5rem}
  .area-summary dd {font-size:1.35rem;font-weight:650;font-variant-numeric:tabular-nums}
  .area-groups {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,22rem),1fr));gap:.8rem;align-items:start}
  .area-group {min-width:0;padding:.85rem;border:1px solid var(--line);border-radius:var(--card-radius);background:var(--surface-raised)}
  .area-group h3 {font-size:1rem;margin:0;overflow-wrap:anywhere}
  .area-group .area-summary {margin-top:.6rem;gap:.55rem 1rem}
  .area-group .area-summary div {min-width:0}
  .area-group .area-summary dd {font-size:1.12rem}
  .area-group details {margin-top:.55rem}
  .area-group summary {padding:.4rem 0;color:var(--text-2);font-size:.85rem;font-weight:650;cursor:pointer}
  .area-group ul {list-style:none;margin:0;padding:0}
  .area-group details > ul > li {padding:.4rem 0;border-top:1px solid var(--line)}
  .area-link {display:flex;justify-content:space-between;align-items:center;gap:.5rem;width:100%;text-align:start;background:transparent;border:0;border-radius:var(--control-radius);padding:.35rem;color:var(--text);overflow-wrap:anywhere}
  .area-link:hover {background:var(--surface-2)}
  .area-link > span:last-child {flex:none;font-size:.8rem;color:var(--muted)}
  .area-statuses {display:flex;flex-wrap:wrap;gap:.3rem .45rem;align-items:center;font-size:.8rem;color:var(--muted)}
  .plan-results {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,19rem),1fr));gap:.7rem}
  .plan-results:empty {display:none}
  .layout-result {display:grid;gap:.55rem;padding:.8rem;border:1px solid var(--line);border-radius:var(--card-radius);overflow-wrap:anywhere;min-width:0}
  .layout-result.focused {border-color:var(--primary)}
  .plan-file-matches {list-style:none;margin:0;padding:0;display:grid;gap:.3rem}
  .plan-file-matches a {display:flex;gap:.5rem;align-items:center;padding:.5rem .65rem;border:1px solid var(--line);border-radius:var(--control-radius);background:var(--surface-2);color:var(--text);text-decoration:none}
  .plan-file-matches a:hover {border-color:var(--primary);color:var(--primary-text)}
  .plan-file-matches a :global(svg) {flex:none;color:var(--muted)}
  .result-location {display:grid;text-align:start;gap:.15rem;background:none;border:0;color:inherit;padding:0;font:inherit;min-width:0;overflow-wrap:anywhere}
  .result-location span,dt {color:var(--muted);font-size:.85rem}
  .record-facts {display:grid;gap:.45rem;margin:0;grid-template-columns:repeat(auto-fit,minmax(min(100%,7rem),1fr))}
  .record-facts div {display:grid;gap:.1rem}
  dd {margin:0;white-space:pre-wrap}
  .button {justify-self:start}
</style>
