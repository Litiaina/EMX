<script lang="ts">
  import {onDestroy,tick,untrack} from 'svelte';
  import {ApiError} from '../api/client';
  import {operationUid} from '../api/operation';
  import {fileLinkSegments} from '../api/fileLinks';
  import LinkedFileCard from './LinkedFileCard.svelte';
  import {
    loadRecordDiscussion,findRecordPeople,postRecordReply,saveRecordAssignment,
    type RecordDiscussionState,type RecordPerson,type RecordReply,type RecordReplyRequest
  } from '../api/recordActivity';
  import type {LiveMessage} from '../live/client';

  let {moduleUid,recordUid,focusUid='',liveMessage=null}:{
    moduleUid:string;recordUid:string;focusUid?:string;liveMessage?:LiveMessage|null
  }=$props();

  let discussion=$state<RecordDiscussionState|null>(null);
  let loading=$state(false);
  let busy=$state(false);
  let error=$state('');
  let message=$state('');
  let body=$state('');
  let parent=$state<RecordReply|null>(null);
  let mention=$state<RecordPerson|null>(null);
  let pending=$state<RecordReplyRequest|null>(null);
  let cursor=$state<number[]>([]);
  let recent=$state(false);
  let selectedReply=$state('');
  let picker=$state<'assign'|'mention'|null>(null);
  let needle=$state('');
  let people=$state<RecordPerson[]>([]);
  let peopleError=$state('');
  let searchingPeople=$state(false);
  let section:HTMLElement;
  let input=$state<HTMLTextAreaElement>();
  let controller:AbortController|undefined;
  let focusLoading=false;
  let peopleController:AbortController|undefined;
  const heading=$props.id();
  const dates=new Intl.DateTimeFormat(undefined,{dateStyle:'medium',timeStyle:'short'});

  $effect(()=>{moduleUid;recordUid;const uid=focusUid;untrack(()=>void load(uid||undefined));});
  $effect(()=>{
    const event=liveMessage;
    if(!event)return;
    const payload=event.payload as {record_uid?:string}|null;
    if(event.type==='sync.required'||(event.type==='record.discussion.changed'&&payload?.record_uid===recordUid)){
      untrack(()=>{if(focusLoading||cursor.length||discussion?.anchored)recent=true;else void load();});
    }
  });
  onDestroy(()=>{controller?.abort();peopleController?.abort();});

  async function load(focus?:string, highlight=false){
    controller?.abort();
    const request=new AbortController();controller=request;
    focusLoading=!!focus;
    loading=true;error='';
    try{
      const result=await loadRecordDiscussion(moduleUid,recordUid,{before:cursor.at(-1),focus},request.signal);
      if(request.signal.aborted)return;
      discussion=result;
      if(focus){
        selectedReply=result.anchored?focus:'';
        if(result.anchored||highlight){
          await tick();
          if(request.signal.aborted)return;
          const target=section.querySelector<HTMLElement>('[data-focused-reply="true"]');
          target?.scrollIntoView({block:'center'});
          target?.focus({preventScroll:true});
        }
      }
    }catch(reason){
      if(!request.signal.aborted)error=reason instanceof Error?reason.message:'Could not load the discussion.';
    }finally{if(controller===request){loading=false;focusLoading=false;}}
  }
  function latest(){cursor=[];recent=false;selectedReply='';void load();}
  function older(){
    const last=discussion?.replies.at(-1);
    if(last){cursor.push(last.sequence);selectedReply='';void load();}
  }
  function newer(){cursor.pop();void load();}
  function respond(reply:RecordReply){parent=reply;input?.focus();}

  async function searchPeople(){
    if(!picker)return;
    peopleController?.abort();
    const request=new AbortController();peopleController=request;
    peopleError='';searchingPeople=true;
    try{
      const result=await findRecordPeople(moduleUid,recordUid,needle.trim(),picker==='assign',request.signal);
      if(!request.signal.aborted)people=result.people;
    }catch(reason){
      if(!request.signal.aborted)peopleError=reason instanceof Error?reason.message:'Could not find people.';
    }finally{if(peopleController===request)searchingPeople=false;}
  }
  function choosePicker(which:'assign'|'mention'){
    picker=picker===which?null:which;
    needle='';people=[];peopleError='';
    if(picker)void searchPeople();
    else peopleController?.abort();
  }
  async function selectPerson(person:RecordPerson){
    if(picker==='mention'){mention=person;picker=null;input?.focus();}
    else await assign(person.uid);
  }
  async function assign(uid:string|null){
    if(!discussion||busy)return;
    busy=true;error='';message='';
    try{
      const saved=await saveRecordAssignment(moduleUid,recordUid,discussion.assignment.revision,uid);
      if(discussion)discussion.assignment=saved;
      picker=null;message=saved.person?'Assignment saved.':'Assignment cleared.';
    }catch(reason){error=reason instanceof Error?reason.message:'Could not save the assignment.';}
    finally{busy=false;}
  }
  async function submit(event:SubmitEvent){
    event.preventDefault();
    if(busy||!body.trim())return;
    busy=true;error='';message='';
    pending??={operation_uid:operationUid(),body:body.trim(),reply_to:parent?.uid||null,mention_uid:mention?.uid||null};
    try{
      const result=await postRecordReply(moduleUid,recordUid,$state.snapshot(pending));
      pending=null;body='';parent=null;mention=null;picker=null;cursor=[];recent=false;
      message='Reply posted.';
      await load(result.uid,true);
    }catch(reason){
      if(reason instanceof ApiError&&[400,401,403,404,409,422].includes(reason.status))pending=null;
      error=reason instanceof Error?reason.message:'Could not post the reply.';
    }finally{busy=false;}
  }
</script>

<section bind:this={section} class="record-discussion" aria-labelledby={heading}>
  <header>
    <div><h3 id={heading}>Discussion</h3><p>Assigned to <strong>{discussion ? discussion.assignment.person?.name||'Nobody' : '…'}</strong></p></div>
    {#if discussion?.editable}<div class="inline-actions">
      <button class="button small" type="button" disabled={busy} onclick={()=>choosePicker('assign')}>{discussion.assignment.person?'Change assignee':'Assign record'}</button>
      {#if discussion.assignment.person}<button class="button small" type="button" disabled={busy} onclick={()=>void assign(null)}>Clear assignment</button>{/if}
    </div>{/if}
  </header>
  {#if picker==='assign'}{@render choosePeople()}{/if}
  {#if error}<p class="notice error" role="alert">{error} <button class="button small" type="button" onclick={()=>void load()}>Refresh discussion</button></p>{/if}
  {#if message}<p class="discussion-status" role="status">{message}</p>{/if}
  {#if loading&&!discussion}<p role="status">Loading discussion…</p>{/if}
  {#if discussion}
    {#if recent||discussion.anchored}<button class="button small latest" type="button" onclick={latest}>Show latest replies</button>{/if}
    {#if discussion.replies.length}
      <div class="replies" aria-busy={loading}>
        {#each discussion.replies as reply (reply.uid)}
          {@const segments = fileLinkSegments(reply.body)}
          {@const links = [...new Set(segments.flatMap(segment => segment.href ? [segment.href] : []))]}
          <article tabindex="-1" data-focused-reply={selectedReply===reply.uid}>
            <header><strong>{reply.author_name||'Previous account'}</strong><time datetime={new Date(reply.created_at).toISOString()}>{dates.format(reply.created_at)}</time></header>
            {#if reply.parent_uid||reply.mention_name}<small>{reply.parent_uid?'Reply to '+(reply.parent_name||'a previous account'):''}{reply.mention_name?(reply.parent_uid?' · ':'')+'Mentioned '+reply.mention_name:''}</small>{/if}
            {#if segments.some(segment => !segment.href && segment.text.trim())}
              <p>{segments.filter(segment => !segment.href).map(segment => segment.text).join('').trimEnd()}</p>
            {/if}
            {#if links.length}<div class="linked-reply-files">{#each links as href (href)}<LinkedFileCard {href}/>{/each}</div>{/if}
            {#if discussion.editable}<button class="button small" type="button" disabled={busy||!!pending} onclick={()=>respond(reply)}>Reply</button>{/if}
          </article>
        {/each}
      </div>
    {:else}<p class="muted">No replies yet.</p>{/if}
    {#if discussion.has_more||cursor.length}<div class="inline-actions discussion-paging">
      <button class="button small" type="button" disabled={loading||!cursor.length} onclick={newer}>Newer replies</button>
      <button class="button small" type="button" disabled={loading||!discussion.has_more} onclick={older}>Older replies</button>
    </div>{/if}
    {#if discussion.editable}
      <form class="composer" onsubmit={submit}>
        <label>Write a reply<textarea rows="3" maxlength="4000" bind:this={input} bind:value={body} disabled={busy||!!pending} required></textarea></label>
        <div class="inline-actions">
          {#if parent}<button class="button small" type="button" disabled={busy||!!pending} onclick={()=>parent=null}>Replying to {parent.author_name||'a previous account'} ×</button>{/if}
          {#if mention}<button class="button small" type="button" disabled={busy||!!pending} onclick={()=>mention=null}>Mentioning {mention.name} ×</button>
          {:else}<button class="button small" type="button" disabled={busy||!!pending} onclick={()=>choosePicker('mention')}>Mention someone</button>{/if}
          <button class="button primary small" type="submit" disabled={busy||!body.trim()}>{busy?'Posting…':pending?'Retry posting':'Post reply'}</button>
        </div>
      </form>
      {#if picker==='mention'}{@render choosePeople()}{/if}
    {/if}
  {/if}
</section>

{#snippet choosePeople()}
  <div class="people-picker">
    <form role="search" aria-label={picker==='assign'?'Find an assignee':'Find a person to mention'} onsubmit={event=>{event.preventDefault();void searchPeople();}}>
      <label>Find a person<input type="search" maxlength="120" bind:value={needle}/></label>
      <button class="button small" type="submit" disabled={searchingPeople}>Search</button>
      <button class="button small" type="button" onclick={()=>{picker=null;peopleController?.abort();}}>Close picker</button>
    </form>
    {#if peopleError}<p class="notice error" role="alert">{peopleError}</p>
    {:else if !searchingPeople&&!people.length}<p class="muted">No matching people with access.</p>
    {:else}<div class="inline-actions">{#each people as person (person.uid)}<button type="button" class="button small" disabled={busy} onclick={()=>void selectPerson(person)}>{person.name}</button>{/each}</div>{/if}
  </div>
{/snippet}

<style>
  .linked-reply-files{display:grid;gap:.45rem;margin-block:.4rem;min-width:0}
  .record-discussion{margin:0 0 1rem;padding:1rem;border:1px solid var(--line);border-radius:var(--card-radius);min-width:0}
  header{display:flex;justify-content:space-between;align-items:baseline;gap:.6rem;flex-wrap:wrap}
  h3{margin:0;font-size:1rem}
  header p{color:var(--muted);margin:.25rem 0 .65rem}
  article{margin-top:.55rem;padding:.75rem;border:1px solid var(--line);border-radius:var(--control-radius);background:var(--surface-2)}
  article[data-focused-reply="true"]{border-color:var(--primary);outline:2px solid var(--primary)}
  time,small{color:var(--muted);font-size:.85em}
  article p{white-space:pre-wrap;overflow-wrap:anywhere;margin:.35rem 0}
  .composer{margin-top:1rem;display:grid;gap:.5rem}
  .composer label{display:grid;gap:.3rem;min-width:0}
  .composer textarea{width:100%;box-sizing:border-box}
  .composer .inline-actions,.discussion-paging{justify-content:end}
  .discussion-paging,.latest{margin-top:.6rem}
  .people-picker{padding:.65rem;border:1px solid var(--line);border-radius:var(--control-radius);margin:.55rem 0}
  .people-picker form{display:flex;align-items:end;flex-wrap:wrap;gap:.4rem;margin-bottom:.55rem}
  .people-picker label{display:grid;gap:.25rem;flex:1;min-width:min(100%,12rem)}
  .discussion-status{color:var(--muted)}
</style>
