<script lang="ts">
  import { issueRecordAttachmentPreviewTicket } from '../api/workspace';
  import type { FileAttachment } from '../api/domain';

  let { name, recordUid, file }: { name: string; recordUid: string; file?: FileAttachment } = $props();
  let anchor = $state<HTMLElement>();
  let url = $state('');
  const initials = $derived(name.trim().split(/\s+/).slice(0, 2).map(word => Array.from(word)[0] ?? '').join('').toLocaleUpperCase() || '·');

  $effect(() => {
    const element = anchor;
    const record = recordUid;
    const attachment = file?.uid;
    url = '';
    if (!element || !attachment) return;

    const request = new AbortController();
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry?.isIntersecting || request.signal.aborted) return;
      observer.disconnect();
      void issueRecordAttachmentPreviewTicket(record, attachment, request.signal)
        .then(ticket => { if (!request.signal.aborted) url = ticket.url; })
        .catch(() => { /* The record initials remain visible. */ });
    }, { rootMargin: '150px' });
    observer.observe(element);
    return () => {
      request.abort();
      observer.disconnect();
    };
  });
</script>

<span class="record-photo" aria-hidden="true" bind:this={anchor}>
  <span>{initials}</span>
  {#if url}
    <img src={url} alt="" decoding="async" onerror={() => url = ''} />
  {/if}
</span>

<style>
  .record-photo {
    position: relative;
    display: inline-grid;
    place-items: center;
    flex: none;
    inline-size: var(--record-photo-size, 2.5rem);
    aspect-ratio: 1;
    overflow: hidden;
    border-radius: var(--control-radius);
    background: var(--surface-3);
    color: var(--text-2);
    font-size: .78rem;
    font-weight: 650;
  }
  img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
</style>
