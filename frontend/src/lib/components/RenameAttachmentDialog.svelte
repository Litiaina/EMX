<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { focusDialog } from '../util/focusDialog';

  let { fileName, onRename, onClose }: {
    fileName: string;
    onRename: (name: string) => Promise<void>;
    onClose: () => void;
  } = $props();

  const id = $props.id();
  let name = $state('');
  let busy = $state(false);
  let error = $state('');

  function initialize(input: HTMLInputElement) {
    name = fileName;
    // Select the basename so typing a replacement keeps the extension.
    const extension = name.lastIndexOf('.');
    queueMicrotask(() => input.setSelectionRange(0, extension > 0 ? extension : name.length));
  }

  function close() {
    if (!busy) onClose();
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const next = name.trim();
    if (busy || !next || next === fileName) return;
    busy = true;
    error = '';
    try {
      await onRename(next);
      onClose();
    } catch (reason) {
      error = reason instanceof Error ? reason.message : 'The attachment could not be renamed.';
    } finally {
      busy = false;
    }
  }
</script>

<div class="overlay rename-attachment-overlay" role="presentation" onclick={event => { if (event.target === event.currentTarget) close(); }}>
  <div class="dialog rename-attachment-dialog" role="dialog" aria-modal="true" aria-labelledby={id} tabindex="-1" use:focusDialog
    onkeydown={event => { if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); close(); } }}>
    <header class="dialog-head">
      <h2 {id}>Rename attachment</h2>
      <button class="icon-button" type="button" aria-label="Close rename dialog" disabled={busy} onclick={close}><X size={17} /></button>
    </header>
    <form onsubmit={submit}>
      <label>Filename<input use:initialize bind:value={name} disabled={busy} required maxlength="255" autocomplete="off" /></label>
      {#if error}<p class="notice error" role="alert">{error}</p>{/if}
      <div class="rename-actions">
        <button class="button" type="button" disabled={busy} onclick={close}>Cancel</button>
        <button class="button primary" type="submit" disabled={busy || !name.trim() || name.trim() === fileName}>{busy ? 'Renaming…' : 'Rename'}</button>
      </div>
    </form>
  </div>
</div>

<style>
  .rename-attachment-overlay { z-index: 120; }
  .rename-attachment-dialog { width: min(100%, 27rem); }
  .dialog-head { align-items: center; }
  h2 { margin: 0; font-size: var(--section-title); }
  form { display: grid; gap: .85rem; }
  .rename-actions { display: flex; justify-content: end; flex-wrap: wrap; gap: .45rem; }
</style>
