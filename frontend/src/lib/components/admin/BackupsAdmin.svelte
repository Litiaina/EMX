<script lang="ts">
  import { onMount } from 'svelte';
  import Archive from '@lucide/svelte/icons/archive';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import { createBackup, listBackups, type BackupStatus } from '../../api/backups';
  import { ApiError } from '../../api/client';
  import { operationUid } from '../../api/operation';
  import { updateActive } from '../../api/updates';
  import { requestConfirmation } from '../../confirmation';

  let status = $state<BackupStatus>();
  let problem = $state('');
  let connection = $state('');
  let pending = $state(false);
  let requested = $state('');
  let unconfirmed = $state(false);
  let refreshing = $state(false);
  let controller: AbortController | undefined;
  let disposed = false;
  let idleChecks = 0;
  let active = $derived(updateActive(status?.operation));
  let observed = $derived(active || Boolean(requested && !unconfirmed));

  async function refresh() {
    if (refreshing || disposed) return;
    refreshing = true;
    const request = controller = new AbortController();
    try {
      const result = await listBackups(request.signal);
      if (disposed) return;
      status = result;
      connection = '';
      if (requested && (result.operation?.uid === requested || result.history?.some(item => item.uid === requested))) {
        requested = '';
        unconfirmed = false;
      } else if (requested && !pending && !result.busy && ++idleChecks >= 2) {
        unconfirmed = true;
      }
    } catch (error) {
      if (!disposed) connection = error instanceof Error ? error.message : 'Backup status is unavailable.';
    } finally {
      refreshing = false;
    }
  }

  onMount(() => {
    void refresh();
    const poll = window.setInterval(() => {
      if (status?.configured || connection) void refresh();
    }, 3000);
    return () => { disposed = true; controller?.abort(); window.clearInterval(poll); };
  });

  async function queue() {
    if (!status?.configured || status.busy || pending || observed || connection) return;
    if (!requested && !await requestConfirmation({
      title: 'Create a workspace backup?',
      description: 'EMX and its N1 storage will pause while the worker captures and verifies the recovery point. Save any open work first.',
      confirmLabel: 'Create backup',
      tone: 'primary',
    })) return;
    if (disposed || pending || status?.busy) return;
    requested ||= operationUid();
    idleChecks = 0;
    unconfirmed = false;
    problem = '';
    pending = true;
    try {
      await createBackup(requested);
    } catch (error) {
      if (disposed) return;
      if (error instanceof ApiError && error.status >= 400 && error.status < 500) {
        problem = error.message;
        requested = '';
      }
    } finally {
      pending = false;
      void refresh();
    }
  }

  function when(value: number) {
    return new Date(value).toLocaleString();
  }
</script>

<section class="panel section-panel backups" aria-label="Workspace backups">
  <header>
    <div><h2>Workspace backups</h2><p class="muted">Recovery points pair the PostgreSQL archive with a snapshot from every enrolled N1 owner.</p></div>
    <div class="inline-actions">
      <button class="button" type="button" aria-label="Refresh backup status" title="Refresh status" disabled={refreshing} onclick={() => void refresh()}><RefreshCw size={16} /></button>
      {#if status?.configured}
        <button class="button primary" type="button" disabled={pending || observed || status.busy || !!connection} onclick={() => void queue()}><Archive size={16} /> {unconfirmed ? 'Resubmit backup' : 'Create backup'}</button>
      {/if}
    </div>
  </header>
  {#if observed || pending}
    <div class="notice" role="status"><strong>Backup in progress</strong><p>{status?.operation?.message ?? 'Waiting for the maintenance worker to confirm the request.'}</p><progress aria-label="Backup activity"></progress></div>
  {/if}
  {#if unconfirmed}<p class="notice warning" role="status">The worker hasn’t recorded this request. Resubmit it using the same operation ID.</p>{/if}
  {#if connection}<p class="notice warning" role="status">{observed ? 'Waiting to reconnect to EMX and confirm the backup result.' : connection}</p>{/if}
  {#if problem}<p class="notice error" role="alert">{problem}</p>{/if}
  {#if status?.configured}
    {#if status.scheduled_utc_hour != null}
      <p class="muted">Scheduled daily at {String(status.scheduled_utc_hour).padStart(2, '0')}:00 UTC.</p>
    {/if}
    {#if status.busy && !observed}<p class="muted" role="status">Another maintenance job is in progress.</p>{/if}
    {#if status.history?.length}
      <ul class="history" aria-label="Backup history">
        {#each status.history as item (item.uid)}
          <li>
            <div><strong>{item.phase === 'completed' ? 'Verified recovery point' : 'Backup failed'}</strong><time datetime={new Date(item.updated_at).toISOString()}>{when(item.updated_at)}</time></div>
            <p>{item.error ?? item.message}</p>
            <code>{item.phase === 'completed' ? `${item.uid}.recovery` : item.uid}</code>
          </li>
        {/each}
      </ul>
    {:else if !observed}
      <p class="muted">No recovery points have been recorded here yet.</p>
    {/if}
  {:else if status}
    <div class="notice"><strong>Operator recovery</strong><p>Ask the deployment operator to configure managed recovery or capture an offline recovery point using the EMX recovery tool.</p></div>
  {:else if !connection}
    <p class="muted" role="status">Loading backup status…</p>
  {/if}
</section>

<style>
  .backups { display: grid; gap: 1rem; min-width: 0; }
  .backups header, .history li > div { display: flex; align-items: center; justify-content: space-between; gap: .6rem; flex-wrap: wrap; }
  .backups h2, .backups p { margin: 0; }
  .backups header p, .notice p { margin-top: .35rem; }
  .backups progress { width: 100%; height: .45rem; margin-top: .6rem; accent-color: var(--primary); }
  .history { list-style: none; margin: 0; padding: 0; border: 1px solid var(--line); border-radius: var(--control-radius); }
  .history li { padding: .75rem; display: grid; gap: .35rem; overflow-wrap: anywhere; }
  .history li + li { border-top: 1px solid var(--line); }
  .history time, .history code { color: var(--muted); font-size: .875em; }
</style>
