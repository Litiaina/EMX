<script lang="ts">
  import {onDestroy,onMount} from 'svelte';
  import type {FieldDefinition} from '../../api/domain';
  import {loadModuleNotificationPolicy,saveModuleNotificationPolicy,type NotificationPolicyState} from '../../api/recordActivity';

  let {moduleUid,moduleName,fields,dirty=$bindable(false)}:{moduleUid:string;moduleName:string;fields:FieldDefinition[];dirty?:boolean}=$props();
  let settings=$state<NotificationPolicyState|null>(null);
  let baseline=$state('');
  let busy=$state(false);
  let error=$state('');
  let notice=$state('');
  let request:AbortController|undefined;
  let disposed=false;

  $effect(()=>{dirty=settings!==null&&JSON.stringify(settings.policy)!==baseline;});
  onMount(()=>void load());
  onDestroy(()=>{disposed=true;request?.abort();});

  function install(result:NotificationPolicyState){
    settings=result;
    baseline=JSON.stringify(result.policy);
    dirty=false;
  }
  async function load(){
    request?.abort();
    const next=new AbortController();
    request=next;
    error='';notice='';busy=true;
    try{const result=await loadModuleNotificationPolicy(moduleUid,next.signal);if(!next.signal.aborted)install(result);}
    catch(reason){if(!next.signal.aborted)error=reason instanceof Error?reason.message:'Could not load module notifications.';}
    finally{if(request===next)busy=false;}
  }
  async function save(event:SubmitEvent){
    event.preventDefault();
    if(!settings||busy||!dirty)return;
    busy=true;error='';notice='';
    try{
      const result=await saveModuleNotificationPolicy(moduleUid,$state.snapshot(settings));
      if(!disposed){install(result);notice='Notification settings saved.';}
    }catch(reason){if(!disposed)error=reason instanceof Error?reason.message:'Could not save notification settings.';}
    finally{busy=false;}
  }
</script>

<section class="panel module-notification-settings" aria-label="Module notifications">
  <header><h2>Notifications for {moduleName}</h2><p>Choose whose inbox gets a notification when someone takes an action in this module.</p></header>
  {#if settings}
    <form class="workspace-enter" onsubmit={save}>
      <fieldset disabled={busy}>
        <legend>Someone posts a reply</legend>
        <label><input type="checkbox" bind:checked={settings.policy.direct_replies}/> The person replied to or mentioned</label>
        <label><input type="checkbox" bind:checked={settings.policy.reply_creator}/> The person who created the record</label>
        <label><input type="checkbox" bind:checked={settings.policy.reply_assignee}/> The person assigned to the record</label>
      </fieldset>
      <fieldset disabled={busy}>
        <legend>Someone assigns a record</legend>
        <label><input type="checkbox" bind:checked={settings.policy.assignment}/> The person receiving the assignment</label>
      </fieldset>
      <fieldset disabled={busy}>
        <legend>A record changes status</legend>
        <label class="review-choice">Status field
          <select value={settings.policy.status_field || ''} onchange={event=>{
            if(!settings)return;
            settings.policy.status_field=event.currentTarget.value;
            if(!settings.policy.status_field){settings.policy.status_creator=false;settings.policy.status_assignee=false;}
          }}>
            <option value="">Turn off status notifications</option>
            {#each fields.filter(field=>field.active&&field.field_type==='select'&&(field.config.access_scope||'module')==='module') as field (field.uid)}
              <option value={field.key}>{field.label}</option>
            {/each}
          </select>
        </label>
        {#if settings.policy.status_field}
          <label><input type="checkbox" bind:checked={settings.policy.status_creator}/> The person who created the record</label>
          <label><input type="checkbox" bind:checked={settings.policy.status_assignee}/> The person assigned to the record</label>
        {/if}
      </fieldset>
      <fieldset disabled={busy}>
        <legend>Someone takes an approval action</legend>
        <label><input type="checkbox" bind:checked={settings.policy.decision_creator}/> Tell the person who created the record</label>
        <label class="review-choice">Notify the next reviewer
          <select bind:value={settings.policy.review_recipients}>
            <option value="assigned">Assigned person, if they can take the next action</option>
            <option value="eligible">Everyone who can take the next action</option>
            <option value="off">Nobody</option>
          </select>
        </label>
      </fieldset>
      {#if error}<p class="notice error" role="alert">{error}</p>{/if}
      {#if notice}<p class="notice success workspace-enter" role="status">{notice}</p>{/if}
      <footer><small>{dirty?'Unsaved changes':'Current settings'} · Each recipient needs access to the record.</small>
        <button class="button" type="button" disabled={busy} onclick={()=>{if(settings){settings.policy=JSON.parse(baseline);dirty=false;}}}>Reset changes</button>
        {#if error}<button class="button" type="button" disabled={busy} onclick={load}>Reload saved settings</button>{/if}
        <button class="button primary" type="submit" disabled={busy||!dirty}>{busy?'Saving…':'Save notifications'}</button>
      </footer>
    </form>
  {:else if busy}<p role="status">Loading notifications…</p>
  {:else if error}<p class="notice error" role="alert">{error} <button class="button" type="button" onclick={load}>Retry</button></p>{/if}
</section>

<style>
  .module-notification-settings{max-width:54rem;padding:clamp(1rem,3vw,1.6rem)}
  h2{margin:0 0 .35rem;font-size:1.25rem}
  header p{margin:.25rem 0 1rem;color:var(--muted)}
  fieldset{display:grid;gap:.7rem;margin:0 0 1rem;padding:.8rem 1rem}
  legend{font-size:1em}
  label{display:flex;align-items:baseline;gap:.5rem}
  label input{flex:none}
  .review-choice{display:grid;gap:.4rem;max-width:32rem}
  select{width:100%;min-width:0}
  footer{display:flex;align-items:center;gap:.5rem;flex-wrap:wrap}
  footer small{margin-inline-end:auto;color:var(--muted)}
</style>
