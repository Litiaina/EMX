<script lang="ts">
  import {onDestroy,untrack} from 'svelte';
  import Bell from '@lucide/svelte/icons/bell';
  import CheckCheck from '@lucide/svelte/icons/check-check';
  import X from '@lucide/svelte/icons/x';
  import type {ModuleDefinition,MxNotification} from '../api/domain';
  import {loadNotifications,searchNotifications,markAllNotificationsRead} from '../api/workspace';
  import {notificationPresentation} from '../util/notificationKinds';
  import NotificationKindIcon from './NotificationKindIcon.svelte';

  let {revision=0,onUnread=(_count:number)=>undefined,onOpen=(_item:MxNotification)=>undefined,onClose=()=>undefined,embedded=false,modules=[]}:{
    revision?:number;onUnread?:(count:number)=>void;onOpen?:(item:MxNotification)=>void;onClose?:()=>void;
    embedded?:boolean;modules?:ModuleDefinition[];
  }=$props();
  let items=$state<MxNotification[]>([]);
  let unread=$state(0);
  let loading=$state(true);
  let marking=$state(false);
  let error=$state('');
  let term=$state('');
  let module=$state('');
  let category=$state('');
  let unreadOnly=$state(false);
  let start=$state('');
  let end=$state('');
  let filters=$state<Parameters<typeof searchNotifications>[0]>({});
  let older=$state<number[]>([]);
  let more=$state(false);
  let controller:AbortController|undefined;
  const heading=$props.id();

  $effect(()=>{revision;untrack(()=>void refresh());});
  onDestroy(()=>controller?.abort());

  async function refresh(){
    controller?.abort();
    const request=new AbortController();
    controller=request;
    loading=true;
    error='';
    try{
      const result=embedded
        ? await searchNotifications({...filters,before:older.at(-1)},request.signal)
        : await loadNotifications(false,request.signal);
      if(request.signal.aborted)return;
      items=result.notifications;
      unread=result.unread;
      more='has_more' in result&&result.has_more===true;
      onUnread(unread);
    }catch(errorValue){
      if(!request.signal.aborted)error=errorValue instanceof Error?errorValue.message:'Could not load your inbox.';
    }finally{
      if(controller===request)loading=false;
    }
  }

  function search(event:SubmitEvent){
    event.preventDefault();
    if(start&&end&&start>end){error='Choose an end date on or after the start date.';return;}
    const endDate=end?new Date(end+'T00:00:00'):null;
    endDate?.setDate(endDate.getDate()+1);
    older=[];
    filters={q:term.trim(),module_uid:module,category,unread_only:unreadOnly,
      from:start?new Date(start+'T00:00:00').getTime():undefined,through:endDate?.getTime()};
    void refresh();
  }
  function clearFilters(){
    term='';module='';category='';unreadOnly=false;start='';end='';
    filters={};older=[];
    void refresh();
  }
  function next(){
    const last=items.at(-1);
    if(last){older.push(last.created_at);void refresh();}
  }
  function previous(){older.pop();void refresh();}
  function open(item:MxNotification){onOpen(item);if(!embedded)onClose();}
  async function readAll(){
    marking=true;
    error='';
    try{await markAllNotificationsRead();await refresh();}
    catch(reason){error=reason instanceof Error?reason.message:'Could not mark the inbox as read.';}
    finally{marking=false;}
  }
  const dateFormatter=new Intl.DateTimeFormat(undefined,{dateStyle:'medium',timeStyle:'short'});
</script>

{#if embedded}
  <section class="panel personal-inbox" aria-labelledby={heading}>
    <header class="inbox-heading">
      <div><h2 id={heading}>My inbox</h2><span>{unread?unread+' unread':'You’re caught up'}</span></div>
      {#if unread}<button class="button small icon-label" type="button" disabled={marking} onclick={readAll}><CheckCheck size={15}/>Mark all as read</button>{/if}
    </header>
    <form class="inbox-search" role="search" aria-label="Search your notifications" onsubmit={search}>
      <label class="sr-only" for={heading+'-search'}>Search notifications</label>
      <input id={heading+'-search'} type="search" maxlength="200" bind:value={term} placeholder="Search by record number, title or sender"/>
      <button class="button primary" type="submit">Search</button>
      <button class="button" type="button" onclick={clearFilters}>Clear</button>
      <details class="inbox-filters">
        <summary>Filters</summary>
        <div>
          <label>Module<select bind:value={module}><option value="">All modules</option>{#each modules as item (item.uid)}<option value={item.uid}>{item.name}</option>{/each}</select></label>
          <label>Type<select bind:value={category}><option value="">All types</option><option value="replies">Record replies</option><option value="assignments">Assignments</option><option value="statuses">Status changes</option><option value="approvals">Approvals</option><option value="mentions">Mentions</option><option value="messages">Messages</option></select></label>
          <label>From<input type="date" bind:value={start}/></label>
          <label>Through<input type="date" bind:value={end}/></label>
          <label class="checkbox"><input type="checkbox" bind:checked={unreadOnly}/>Unread only</label>
        </div>
      </details>
    </form>
    {@render list()}
    {#if older.length||more}<footer class="inbox-paging"><button class="button" type="button" disabled={loading||!older.length} onclick={previous}>Newer</button><button class="button" type="button" disabled={loading||!more} onclick={next}>Older</button></footer>{/if}
  </section>
{:else}
  <div class="notification-popover" role="dialog" aria-label="Notifications">
    <header>
      <div class="notification-title"><span><Bell size={17}/></span><span><strong>Notifications</strong><small>{unread?unread+' unread':'You are caught up'}</small></span></div>
      <div class="inline-actions">
        {#if unread}<button class="link-button icon-label" type="button" disabled={marking} onclick={readAll}><CheckCheck size={14}/>Read all</button>{/if}
        <button class="icon-button" type="button" aria-label="Close notifications" onclick={onClose}><X size={17}/></button>
      </div>
    </header>
    {@render list()}
  </div>
{/if}

{#snippet list()}
  {#if error}<p class="notice error compact" role="alert">{error}</p>{/if}
  <div class="notification-list" aria-busy={loading}>
    {#if loading&&!items.length}<p role="status">Loading notifications…</p>
    {:else if !items.length&&!error}<div class="empty-state compact"><strong>{embedded?'No matching notifications':'No notifications yet'}</strong></div>
    {:else}{#each items as item (item.uid)}
      {@const presentation=notificationPresentation(item)}
      <button class:unread={!item.read_at} class="notification-item" data-category={presentation.category} type="button" onclick={()=>open(item)}>
        <span class="notification-kind-icon"><NotificationKindIcon category={presentation.category} size={17}/></span>
        <span class="notification-item-content">
          <span class="notification-item-meta"><b>{presentation.label}</b>{#if !item.read_at}<i>New</i>{/if}</span>
          <strong>{item.title}</strong>
          {#if item.record_label||item.module_name}<small>{[item.record_label,item.module_name].filter(Boolean).join(' · ')}</small>{/if}
          {#if item.body}<small>{item.body}</small>{/if}
          <em>{item.actor_name?item.actor_name+' · ':''}{dateFormatter.format(item.created_at)}</em>
        </span>
      </button>
    {/each}{/if}
  </div>
{/snippet}

<style>
  .personal-inbox{max-width:72rem;padding:1rem 1.2rem;min-width:0}
  .inbox-heading,.inbox-heading>div,.inbox-paging{display:flex;align-items:center;gap:.7rem;flex-wrap:wrap}
  .inbox-heading{justify-content:space-between;margin-bottom:.8rem}
  .inbox-heading h2{margin:0;font-size:1.2rem}
  .inbox-heading span{color:var(--muted);font-size:.85em}
  .inbox-search{display:grid;grid-template-columns:minmax(0,1fr) auto auto;gap:.5rem;margin-bottom:.65rem}
  .inbox-filters{grid-column:1/-1;color:var(--text-2)}
  .inbox-filters>summary{width:fit-content;padding:.35rem 0;cursor:pointer}
  .inbox-filters>div{display:flex;flex-wrap:wrap;gap:.65rem;align-items:end;padding:.4rem 0}
  .inbox-filters label{display:grid;gap:.25rem;font-size:.9em}
  .inbox-filters .checkbox{display:flex;align-items:center;gap:.35rem;padding:.45rem 0}
  .personal-inbox .notification-list{max-height:none;overflow:visible}
  .personal-inbox .notification-item{width:100%}
  .inbox-paging{justify-content:flex-end;padding-top:.75rem}
  @media(max-width:550px){.inbox-search>input{grid-column:1/-1}.inbox-search{grid-template-columns:1fr 1fr}}
</style>
