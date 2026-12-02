<script lang="ts">
  import { onMount } from 'svelte';
  import { ApiError } from '../api/client';
  import { browserFileTicket, loadBrowserFilePreview } from '../api/fileBrowser';
  import { resolveFileLink, type LinkedFile } from '../api/fileLinks';
  import { focusDialog } from '../util/focusDialog';
  import FilePreview from './FilePreview.svelte';
  import SearchFilePreview from './SearchFilePreview.svelte';

  let {id, onClose}: {id: string; onClose: () => void} = $props();
  let file = $state<LinkedFile>();
  let error = $state('');
  const request = new AbortController();

  async function load() {
    error = '';
    try {
      const resolved = await resolveFileLink(id, request.signal);
      if (!request.signal.aborted) file = resolved;
    } catch (reason) {
      if (request.signal.aborted) return;
      error = reason instanceof ApiError && [403, 404].includes(reason.status)
        ? 'This file is unavailable or your account no longer has access.'
        : 'EMX could not open the link. Try again.';
    }
  }

  async function downloadAsset() {
    const ticket = await browserFileTicket([id], false, request.signal);
    const link = document.createElement('a');
    link.href = ticket.url;
    link.download = file?.file_name ?? '';
    link.click();
  }

  onMount(() => {
    void load();
    return () => request.abort();
  });
</script>

<svelte:window onkeydown={event => {
  if (!file && event.key === 'Escape') { event.preventDefault(); onClose(); }
}} />

{#if file}
  {@const selected = file}
  {#if selected.source === 'assets'}
    <FilePreview fileName={selected.file_name} fileReference={id}
      load={signal => loadBrowserFilePreview({ ...selected, id }, signal)} onDownloadOriginal={downloadAsset} {onClose} />
  {:else}
    <SearchFilePreview file={selected} locationHref="" fixedVersion {onClose} />
  {/if}
{:else}
  <div class="overlay preview-overlay">
    <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="linked-file-title" tabindex="-1" use:focusDialog>
      <h2 id="linked-file-title">File link</h2>
      {#if error}<p role="alert">{error}</p>{:else}<p role="status">Opening file…</p>{/if}
      <div class="inline-actions">
        <button class="button" type="button" onclick={onClose}>Close</button>
        {#if error}<button class="button primary" type="button" onclick={() => void load()}>Retry</button>{/if}
      </div>
    </div>
  </div>
{/if}
