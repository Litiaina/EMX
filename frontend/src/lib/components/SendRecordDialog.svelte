<script lang="ts">
  import { onMount, onDestroy, tick } from 'svelte';
  import X from '@lucide/svelte/icons/x';
  import Send from '@lucide/svelte/icons/send';
  import FileText from '@lucide/svelte/icons/file-text';
  import Search from '@lucide/svelte/icons/search';
  import UserRound from '@lucide/svelte/icons/user-round';
  import Check from '@lucide/svelte/icons/check';
  import type { CollaborationPerson } from '../api/domain';
  import { createDirectChannel, listCollaborationPeople, sendMessage } from '../api/workspace';
  import { operationUid } from '../api/operation';
  import { ApiError } from '../api/client';
  import { focusDialog } from '../util/focusDialog';

  type DialogProps = { onClose: () => void } & (
    | { recordUid: string; recordLabel: string; hasUnsavedChanges?: boolean; file?: never }
    | { file: { name: string; href: string }; recordUid?: never; recordLabel?: never; hasUnsavedChanges?: never }
  );
  let { recordUid, recordLabel, hasUnsavedChanges = false, file, onClose }: DialogProps = $props();
  const target = $derived(file ? 'file' : 'record');
  const title = $derived(`Send ${target}`);
  const noteLimit = $derived(file ? 20000 - file.href.length - 2 : 20000);
  let search = $state('');
  let people = $state<CollaborationPerson[]>([]);
  let recipient = $state<CollaborationPerson | null>(null);
  let note = $state('');
  let loading = $state(true);
  let more = $state(false);
  let busy = $state(false);
  let error = $state('');
  let peopleError = $state('');
  let sent = $state(false);
  let doneButton = $state<HTMLButtonElement>();
  let searchInput = $state<HTMLInputElement>();
  let messageInput = $state<HTMLTextAreaElement>();
  // Keep the exact operation and payload after an uncertain response. Retry
  // checks the original send rather than creating another message/notification.
  let submission = $state<{ uid: string; person: CollaborationPerson; body: string; channel?: string } | null>(null);
  let generation = 0;
  let destroyed = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  onMount(() => void findPeople());
  onDestroy(() => { destroyed = true; generation++; clearTimeout(timer); });
  async function findPeople() {
    const request = ++generation;
    loading = true; peopleError = '';
    try {
      const response = await listCollaborationPeople(search.trim(), 50);
      if (destroyed || request !== generation) return;
      people = response.people; more = response.has_more === true;
    } catch (reason) {
      if (!destroyed && request === generation) peopleError = reason instanceof Error ? reason.message : 'Could not find people.';
    } finally { if (!destroyed && request === generation) loading = false; }
  }
  function scheduleSearch() { generation++; loading = true; clearTimeout(timer); timer = setTimeout(() => void findPeople(), 250); }
  async function send(event: SubmitEvent) {
    event.preventDefault();
    if (busy || sent || (!submission && !recipient)) return;
    if (!submission && recipient) {
      const message = note.trim() || `Please view this ${target}.`;
      submission = { uid: operationUid(), person: recipient, body: file ? `${message}\n\n${file.href}` : message };
    }
    const attempt = submission!;
    busy = true; error = '';
    try {
      if (!attempt.channel) attempt.channel = (await createDirectChannel(attempt.person.uid)).uid;
      await sendMessage(attempt.channel, attempt.body, [], recordUid ? [recordUid] : [], null, attempt.uid);
      if (!destroyed) { sent = true; await tick(); if(!destroyed)doneButton?.focus(); }
    } catch (reason) {
      if (!destroyed) {
        const rejected = reason instanceof ApiError && [400,403,404,413,422].includes(reason.status);
        if (rejected) submission = null;
        error = `${reason instanceof Error ? reason.message : 'The send could not be confirmed.'}${rejected ? ' Nothing was sent. You can adjust your message or recipient.' : ' Retry to confirm the same message without sending a duplicate.'}`;
      }
    } finally { if (!destroyed) busy = false; }
  }
</script>

<svelte:window onkeydown={event => { if (event.key === 'Escape') { event.preventDefault(); event.stopImmediatePropagation(); if (!busy) onClose(); } }}/>
<div class="overlay send-record-overlay" role="presentation" onclick={event => { if (event.target === event.currentTarget && !busy) onClose(); }}>
  <div class="dialog send-record-dialog" role="dialog" aria-modal="true" aria-labelledby="send-record-title" tabindex="-1" use:focusDialog>
    <header class="dialog-head">
      <h2 id="send-record-title">{title}</h2>
      <button class="icon-button" type="button" aria-label={`Close send ${target}`} disabled={busy} onclick={onClose}><X size={19}/></button>
    </header>
    {#if sent}
      <div class="send-body success" role="status">
        <span class="success-icon" aria-hidden="true"><Check size={21}/></span>
        <div><h3>Sent to {submission?.person.name}</h3><p>Your direct conversation has the {file ? 'file link' : 'record card'}.</p></div>
      </div>
      <footer class="dialog-actions"><button bind:this={doneButton} class="button primary" type="button" onclick={onClose}>Done</button></footer>
    {:else}
      <form onsubmit={send}>
        <div class="send-body">
          <div class="subject">
            <span class="subject-icon"><FileText size={19} aria-hidden="true"/></span>
            <div><div class="subject-label">{file ? 'File link' : 'Saved record'}</div><strong>{file?.name ?? recordLabel}</strong></div>
          </div>
          {#if hasUnsavedChanges}<p class="notice">This sends the last saved version of the record.</p>{/if}
          {#if error}<div class="notice error" role="alert">{error}</div>{/if}
          <section class="recipient" aria-label="Recipient">
            {#if recipient}
              <div class="selected-person">
                <span class="person-initial" aria-hidden="true">{recipient.name.slice(0,1).toLocaleUpperCase()}</span>
                <div><small>Send to</small><strong>{recipient.name}</strong></div>
                {#if !submission}<button class="button small" type="button" onclick={async () => { recipient = null; await tick(); searchInput?.focus({ preventScroll: true }); }}>Change person</button>{/if}
              </div>
            {:else}
              <label for="send-record-person">Send to</label>
              <div class="people-picker">
                <div class="person-search"><Search size={16} aria-hidden="true"/><input id="send-record-person" bind:this={searchInput} type="search" bind:value={search} oninput={scheduleSearch} placeholder="Find a person by name…" autocomplete="off"/></div>
                {#if peopleError}<div class="notice error" role="alert"><p>{peopleError}</p><button class="button small" type="button" onclick={() => void findPeople()}>Retry search</button></div>
                {:else if loading}<p class="picker-status" role="status">Finding people…</p>
                {:else}
                  <div class="people-list" aria-label="People">
                    {#each people as person (person.uid)}
                      <button type="button" onclick={async () => { recipient = person; await tick(); messageInput?.focus({ preventScroll: true }); }}>
                        <span class="person-initial" aria-hidden="true">{person.name.slice(0,1).toLocaleUpperCase()}</span><span>{person.name}</span>
                      </button>
                    {:else}
                      <p class="picker-status"><UserRound size={15} aria-hidden="true"/> {search.trim() ? 'No matching people.' : 'No people available.'}</p>
                    {/each}
                  </div>
                {/if}
              </div>
              {#if more && !peopleError && !loading}<small class="muted">Showing 50 matches. Search by name to narrow the list.</small>{/if}
            {/if}
          </section>
          <label class="message-label"><span>Message <span class="optional">(optional)</span></span><textarea bind:this={messageInput} bind:value={note} disabled={!!submission} rows="2" maxlength={noteLimit} placeholder="Add a message…"></textarea></label>
          <p class="access-note">Only recipients who already have access can open this {target}.</p>
        </div>
        <footer class="dialog-actions">
          <button class="button" type="button" disabled={busy} onclick={onClose}>Cancel</button>
          <button class="button primary" type="submit" disabled={busy || !recipient}><Send size={16}/>{busy ? 'Sending…' : submission ? 'Retry same send' : title}</button>
        </footer>
      </form>
    {/if}
  </div>
</div>

<style>
  .send-record-overlay { z-index: 180; padding: clamp(.5rem, 2vw, 1rem); }
  .send-record-dialog {
    display: flex; flex-direction: column; padding: 0; width: min(100%, 32rem);
    max-height: calc(100dvh - 2 * clamp(.5rem, 2vw, 1rem)); overflow: hidden;
    border: 1px solid var(--line); border-radius: var(--card-radius);
  }
  .dialog-head, .dialog-actions {
    flex: none; align-items: center; flex-wrap: wrap; gap: .5rem;
    margin: 0; padding: .75rem 1rem; background: var(--surface);
  }
  .dialog-head { border-bottom: 1px solid var(--line); }
  .dialog-head h2 { margin: 0; font-size: 1.15rem; line-height: 1.2; }
  .dialog-actions { justify-content: flex-end; border-top: 1px solid var(--line); }
  .dialog-actions .button { white-space: normal; }
  form { display: flex; flex-direction: column; min-height: 0; }
  .send-body {
    display: grid; align-content: start; gap: .85rem; min-height: 0; min-width: 0;
    padding: .95rem 1rem; overflow: auto; overscroll-behavior: contain;
  }
  .send-body p, .send-body h3 { margin: 0; overflow-wrap: anywhere; }
  .send-body p { font-size: .84rem; line-height: 1.45; }
  .subject, .selected-person { display: flex; align-items: center; gap: .65rem; }
  .subject { padding: .6rem .7rem; background: var(--surface-2); border-radius: var(--control-radius); }
  .subject > div, .selected-person > div { flex: 1; min-width: 0; }
  .subject-label, .selected-person small { display: block; color: var(--muted); font-size: .76rem; }
  .subject strong, .selected-person strong { display: block; font-size: .88rem; overflow-wrap: anywhere; }
  .subject-icon, .person-initial, .success-icon {
    display: grid; place-items: center; flex: none; border-radius: .5rem;
    background: var(--surface-raised); color: var(--primary-text);
  }
  .subject-icon { width: 2rem; height: 2rem; }
  .recipient, .message-label { display: grid; gap: .4rem; min-width: 0; }
  .recipient > label, .message-label > span { font-weight: 650; }
  .people-picker {
    min-width: 0; border: 1px solid var(--line); border-radius: var(--control-radius); overflow: hidden;
  }
  .person-search { display: flex; align-items: center; gap: .45rem; padding-inline: .65rem; color: var(--muted); }
  .person-search :global(svg), .picker-status :global(svg) { flex: none; }
  .person-search:focus-within { outline: 2px solid var(--primary); outline-offset: -2px; border-radius: inherit; }
  .person-search input { width: 100%; min-width: 0; padding: .6rem 0; background: transparent; border: 0; box-shadow: none; outline: none; }
  .people-list { display: grid; max-height: min(9.5rem, 27dvh); overflow: auto; border-top: 1px solid var(--line); }
  .people-list button {
    display: flex; align-items: center; gap: .55rem; border: 0; border-bottom: 1px solid var(--line);
    padding: .4rem .65rem; min-height: 2.45rem; background: transparent; color: var(--text);
    font: inherit; font-size: .87rem; text-align: start; cursor: pointer;
  }
  .people-list button:last-child { border-bottom: 0; }
  .people-list button:hover, .people-list button:focus-visible { background: var(--surface-2); }
  .people-list button:focus-visible { outline-offset: -2px; }
  .people-list button > span:last-child { min-width: 0; overflow-wrap: anywhere; }
  .person-initial { width: 1.6rem; height: 1.6rem; border-radius: 50%; background: var(--surface-2); font-size: .75rem; }
  .selected-person { flex-wrap: wrap; padding: .55rem .65rem; border: 1px solid var(--line); border-radius: var(--control-radius); }
  .selected-person .button { white-space: normal; }
  .picker-status { display: flex; align-items: center; gap: .4rem; padding: .6rem; color: var(--muted); }
  .people-picker .notice { padding: .65rem; }
  .message-label textarea { width: 100%; min-width: 0; resize: vertical; }
  .optional { font-weight: 400; color: var(--muted); }
  .access-note { color: var(--muted); }
  .notice { overflow-wrap: anywhere; }
  .success { display: flex; align-items: flex-start; }
  .success-icon { width: 2.2rem; height: 2.2rem; background: var(--surface-2); color: var(--success); }
  .success p { margin-top: .2rem; color: var(--muted); }
</style>
