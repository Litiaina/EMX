<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text';
  import FileSpreadsheet from '@lucide/svelte/icons/file-spreadsheet';
  import ImageIcon from '@lucide/svelte/icons/image';
  import Film from '@lucide/svelte/icons/film';
  import Music from '@lucide/svelte/icons/music';
  import Link2 from '@lucide/svelte/icons/link-2';
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right';
  import { fileLinkId, resolveFileLink, type LinkedFile } from '../api/fileLinks';
  import { drivePreview, driveSize } from '../api/drive';
  import { issueMessageFilePreviewTicket, issueRecordAttachmentPreviewTicket } from '../api/workspace';
  import { browserFileTicket } from '../api/fileBrowser';

  let { href }: { href: string } = $props();
  let file = $state<LinkedFile>();
  let thumbnail = $state('');
  let unavailable = $state(false);
  const name = $derived(file?.file_name || (unavailable ? 'File unavailable' : 'Open file'));
  const mime = $derived(file && 'mime_type' in file ? file.mime_type.toLowerCase() : '');
  const type = $derived(mime.startsWith('image/') ? 'Image' : mime.startsWith('video/') ? 'Video' : mime.startsWith('audio/') ? 'Audio'
    : mime === 'application/pdf' ? 'PDF' : /\.(xlsx?|ods|csv)$/i.test(name) ? 'Spreadsheet' : 'Document');
  const Icon = $derived(!file ? Link2 : type === 'Image' ? ImageIcon : type === 'Video' ? Film
    : type === 'Audio' ? Music : type === 'Spreadsheet' ? FileSpreadsheet : FileText);

  function observe(node: HTMLElement, link: string) {
    const controller = new AbortController();
    const { signal } = controller;
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return;
      observer.disconnect();
      const id = fileLinkId(link);
      if (id) void load(id, signal);
    }, { rootMargin: '160px 0px' });
    observer.observe(node);
    return { destroy() { observer.disconnect(); controller.abort(); } };
  }

  async function load(id: string, signal: AbortSignal) {
    try {
      const result = await resolveFileLink(id, signal);
      if (signal.aborted) return;
      file = result;
      // Use small raster originals as thumbnails. Large images and formats
      // that need rendering keep their type icon until the file is opened.
      if (!('mime_type' in result) || !/^image\/(png|jpeg|gif|webp|avif)$/i.test(result.mime_type)
          || !result.size || result.size > 3 * 1024 * 1024) return;
      const ticket = result.source === 'records' && result.record_uid
        ? await issueRecordAttachmentPreviewTicket(result.record_uid, result.file_uid, signal)
        : result.source === 'drive' && result.drive_uid
          ? await drivePreview({ uid: result.drive_uid, name: result.original_file_name || result.file_name }, result.file_uid, signal)
          : result.source === 'collaboration'
            ? await issueMessageFilePreviewTicket(result.file_uid, signal)
            : await browserFileTicket([id], false, signal).then(({ url }) => ({ url: url + '?preview=true' }));
      if (!signal.aborted) thumbnail = ticket.url;
    } catch {
      if (!signal.aborted && !file) unavailable = true;
    }
  }
</script>

<a class="linked-file-card" {href} title={name} aria-label={file ? `Open ${name}` : name} use:observe={href}>
  <span class="file-visual" class:has-image={thumbnail}>
    {#if thumbnail}<img src={thumbnail} alt="" loading="lazy" decoding="async" referrerpolicy="no-referrer" onerror={() => thumbnail = ''}/>
    {:else}<Icon size={21} aria-hidden="true"/>{/if}
  </span>
  <span class="file-label">
    <strong>{name}</strong>
    <small>{file ? `${type}${typeof file.size === 'number' ? ` · ${driveSize(file.size)}` : ''}` : unavailable ? 'Access may be required' : 'Shared file'}</small>
  </span>
  <ArrowUpRight size={16} aria-hidden="true"/>
</a>

<style>
  .linked-file-card{display:flex;align-items:center;gap:.65rem;inline-size:min(100%,24rem);min-inline-size:0;padding:.5rem;border:1px solid var(--line);border-radius:var(--card-radius);background:var(--surface);color:var(--text);text-decoration:none;transition:border-color var(--motion-fast),background-color var(--motion-fast)}
  .linked-file-card:hover,.linked-file-card:focus-visible{border-color:var(--primary);background:var(--surface-raised)}
  .file-visual{display:grid;place-items:center;flex:none;width:3.15rem;height:3.15rem;border-radius:var(--control-radius);color:var(--primary-text);background:color-mix(in srgb,var(--primary) 9%,var(--surface-2));overflow:hidden}
  .file-visual.has-image img{width:100%;height:100%;object-fit:cover}
  .file-label{flex:1;min-width:0;display:grid;gap:.15rem;font-size:.87em}
  .file-label strong{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .file-label small{color:var(--muted);white-space:normal}
  .linked-file-card > :global(svg){flex:none;color:var(--muted)}
</style>
