<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { ArrowDownToLine, ArrowLeft, ArrowRight, ArrowUp, Archive, ChevronRight, CircleHelp, Database, Eye, File, Folder, HardDrive, Home, Image, Info, MessageSquare, MoreHorizontal, RefreshCw, Search, Settings, X } from '@lucide/svelte';
  import { browseFiles, fileBrowserAccess, browserFileTicket, fileSourceLink, type BrowserFile, type BrowserEntry, type BrowserAccess } from '../api/fileBrowser';
  import FilesAccessDialog from './FilesAccessDialog.svelte';

  let { isAdmin = false, revision = 0, onAccessChanged = () => {} }: {
    isAdmin?: boolean;
    revision?: number;
    onAccessChanged?: () => void;
  } = $props();

  const sources = [
    { path: '', label: 'All files', icon: Home },
    { path: 'Records/', label: 'Record attachments', icon: Database },
    { path: 'Drive/', label: 'Drive', icon: HardDrive },
    { path: 'Collaboration/', label: 'Conversations', icon: MessageSquare },
    { path: 'Workspace assets/', label: 'Workspace assets', icon: Image }
  ];

  type Location = { prefix: string; query: string };
  const root: Location = { prefix: '', query: '' };
  let location = $state<Location>(root);
  let back = $state<Location[]>([]);
  let ahead = $state<Location[]>([]);
  let search = $state('');
  let includeVersions = $state(false);
  let sourceLabels = $state<Record<string, string>>({});
  let access = $state<BrowserAccess | null>(null);
  let entries = $state<BrowserEntry[]>([]);
  let cursor = $state('');
  let previousPages = $state<string[]>([]);
  let next = $state<string | null>(null);
  let selectedIds = $state<string[]>([]);
  let anchor = $state('');
  let detailsOpen = $state(true);
  let busy = $state(true);
  let transfer = $state(false);
  let error = $state('');
  let transferError = $state('');
  let notice = $state('');
  let settings = $state(false);
  let preview = $state<BrowserFile | null>(null);
  let previewUrl = $state('');
  let previewError = $state('');
  let previewDialog = $state<HTMLDialogElement>(null!);
  let menu = $state<HTMLDivElement>(null!);
  let context = $state<{ entry: BrowserEntry; x: number; y: number } | null>(null);
  let menuTrigger: HTMLElement | null = null;
  let controller: AbortController | undefined;
  let generation = 0;
  let previewGeneration = 0;
  let disposed = false;

  const pathParts = $derived(location.prefix.split('/').filter(Boolean));
  const activeSource = $derived(sources.find(source => source.path === (pathParts[0] ? pathParts[0] + '/' : '')) ?? sources[0]);
  const selected = $derived(entries.filter(entry => selectedIds.includes(entryKey(entry))));
  const selectedFiles = $derived(selected.flatMap(entry => entry.kind === 'file' ? [entry.file] : []));
  const single = $derived(selected.length === 1 ? selected[0] : null);
  const totalBytes = $derived(selectedFiles.reduce((total, item) => total + item.size, 0));
  const filesOnPage = $derived(entries.filter(entry => entry.kind === 'file'));
  const fullySelected = $derived(filesOnPage.length > 0 && filesOnPage.every(entry => selectedIds.includes(entryKey(entry))));
  const canArchive = $derived(!!access?.can_export && selectedFiles.length > 0 && selectedFiles.length === selected.length);
  const archiveTooLarge = $derived(totalBytes > 8 * 1024 ** 3);

  onMount(() => { void load(); });
  onDestroy(() => {
    disposed = true;
    controller?.abort();
    previewGeneration++;
  });
  let observedRevision = untrack(() => revision);
  $effect(() => {
    if (revision !== observedRevision) {
      observedRevision = revision;
      resetPage();
    }
  });

  function entryKey(entry: BrowserEntry) {
    return entry.kind === 'file' ? entry.file.id : entry.prefix;
  }
  function label(segment: string) {
    return sourceLabels[segment] ?? sources.find(source => source.path === segment + '/')?.label
      ?? ({ profile_photo: 'Profile photos', deployment_logo: 'Workspace logo', notification_sound: 'Notification sounds' } as Record<string, string>)[segment]
      ?? segment.replace(/ \[[0-9a-f-]{36}\]$/i, '');
  }
  function entryLabel(entry: BrowserEntry) {
    return entry.kind === 'file' ? entry.file.file_name : label(entry.name);
  }
  function pathLabel(path: string) {
    return path.split('/').filter(Boolean).map(label).join(' / ') || 'All files';
  }
  function size(bytes: number) {
    if (bytes < 1024) return `${bytes} B`;
    const unit = Math.min(4, Math.floor(Math.log(bytes) / Math.log(1024)));
    return `${(bytes / 1024 ** unit).toLocaleString(undefined, { maximumFractionDigits: 1 })} ${['B', 'KiB', 'MiB', 'GiB', 'TiB'][unit]}`;
  }

  async function load() {
    controller?.abort();
    const request = new AbortController();
    controller = request;
    const id = ++generation;
    busy = true;
    error = '';
    context = null;
    try {
      const permissions = await fileBrowserAccess(request.signal);
      if (id !== generation || disposed) return;
      access = permissions;
      if (!permissions.can_browse) {
        entries = [];
        selectedIds = [];
        next = null;
        sourceLabels = {};
        return;
      }
      const page = await browseFiles({
        ...location, q: location.query, source: '', history: includeVersions, cursor: cursor || undefined
      }, request.signal);
      if (id !== generation || disposed) return;
      access = { ...permissions, can_export: page.can_export, scope: page.scope };
      entries = page.entries;
      sourceLabels = { ...sourceLabels, ...page.labels };
      selectedIds = selectedIds.filter(key => entries.some(entry => entryKey(entry) === key));
      next = page.next_cursor;
    } catch (reason) {
      if (id !== generation || disposed || request.signal.aborted) return;
      entries = [];
      selectedIds = [];
      next = null;
      error = reason instanceof Error ? reason.message : 'Files could not be loaded.';
    } finally {
      if (id === generation && !disposed) busy = false;
    }
  }
  function clearSelection() {
    selectedIds = [];
    anchor = '';
    context = null;
  }
  function resetPage() {
    cursor = '';
    previousPages = [];
    next = null;
    entries = [];
    clearSelection();
    void load();
  }
  function applyLocation(target: Location) {
    location = target;
    search = target.query;
    notice = '';
    transferError = '';
    resetPage();
  }
  function navigate(prefix: string, query = '') {
    if (prefix === location.prefix && query === location.query) return;
    back = [...back, location];
    ahead = [];
    applyLocation({ prefix, query });
  }
  function goBack() {
    const target = back.at(-1);
    if (!target) return;
    ahead = [location, ...ahead];
    back = back.slice(0, -1);
    applyLocation(target);
  }
  function goForward() {
    const target = ahead[0];
    if (!target) return;
    back = [...back, location];
    ahead = ahead.slice(1);
    applyLocation(target);
  }
  function goUp() {
    const parts = pathParts.slice(0, -1);
    navigate(parts.length ? parts.join('/') + '/' : '');
  }
  function goPage(forward: boolean) {
    if (forward) {
      if (!next) return;
      previousPages = [...previousPages, cursor];
      cursor = next;
    } else {
      cursor = previousPages.at(-1) || '';
      previousPages = previousPages.slice(0, -1);
    }
    clearSelection();
    void load();
  }
  function select(entry: BrowserEntry, event: MouseEvent) {
    const key = entryKey(entry);
    if (event.shiftKey && entry.kind === 'file' && anchor) {
      const start = entries.findIndex(item => entryKey(item) === anchor);
      const end = entries.findIndex(item => entryKey(item) === key);
      if (start >= 0 && end >= 0) {
        selectedIds = entries.slice(Math.min(start, end), Math.max(start, end) + 1)
          .filter(item => item.kind === 'file').map(entryKey);
        detailsOpen = true;
        return;
      }
    }
    if ((event.ctrlKey || event.metaKey) && entry.kind === 'file') toggleFile(key, !selectedIds.includes(key));
    else selectedIds = [key];
    anchor = key;
    detailsOpen = true;
  }
  function toggleFile(key: string, checked: boolean) {
    const ids = selectedFiles.map(file => file.id).filter(id => id !== key);
    selectedIds = checked ? [...ids, key] : ids;
    anchor = key;
    detailsOpen = true;
  }
  function open(entry: BrowserEntry) {
    context = null;
    if (entry.kind === 'folder') navigate(entry.prefix);
    else void openPreview(entry.file);
  }
  function onNameKey(event: KeyboardEvent, entry: BrowserEntry) {
    if (event.key === 'Enter') {
      event.preventDefault();
      open(entry);
    } else if (event.key === 'ContextMenu' || event.shiftKey && event.key === 'F10') {
      event.preventDefault();
      void showMenu(entry, event.currentTarget as HTMLElement);
    }
  }
  async function showMenu(entry: BrowserEntry, trigger: HTMLElement, event?: MouseEvent) {
    event?.preventDefault();
    event?.stopPropagation();
    // Keep the current range if a selected file is right-clicked.
    if (!selectedIds.includes(entryKey(entry))) selectedIds = [entryKey(entry)];
    anchor = entryKey(entry);
    detailsOpen = true;
    menuTrigger = trigger;
    const box = trigger.getBoundingClientRect();
    context = { entry, x: event?.clientX ?? box.left, y: event?.clientY ?? box.bottom };
    await tick();
    if (!context || !menu) return;
    const bounds = menu.getBoundingClientRect();
    context = {
      ...context,
      x: Math.max(8, Math.min(context.x, innerWidth - bounds.width - 8)),
      y: Math.max(8, Math.min(context.y, innerHeight - bounds.height - 8))
    };
    menu.querySelector<HTMLElement>('button:not([disabled]), a')?.focus();
  }
  function closeMenu(restoreFocus = false) {
    if (!context) return;
    context = null;
    if (restoreFocus) menuTrigger?.focus();
  }
  async function download(ids: string[], archive = false) {
    if (transfer) return;
    transfer = true;
    context = null;
    transferError = '';
    notice = archive ? 'Requesting ZIP export…' : 'Requesting download…';
    try {
      const ticket = await browserFileTicket(ids, archive);
      if (disposed) return;
      const link = document.createElement('a');
      link.href = ticket.url;
      link.download = archive ? 'mx-origin-files.zip' : '';
      link.referrerPolicy = 'no-referrer';
      link.click();
      notice = archive
        ? 'ZIP requested. Wait for the archive in your browser’s downloads.'
        : 'Download sent to your browser. Check Downloads for progress.';
    } catch (reason) {
      notice = '';
      transferError = reason instanceof Error ? reason.message : 'The download could not be started.';
    } finally {
      if (!disposed) transfer = false;
    }
  }
  async function openPreview(file: BrowserFile) {
    const id = ++previewGeneration;
    preview = file;
    previewUrl = '';
    previewError = '';
    await tick();
    if (!previewDialog.open) previewDialog.showModal();
    try {
      const ticket = await browserFileTicket([file.id]);
      if (!disposed && id === previewGeneration) previewUrl = ticket.url + '?preview=true';
    } catch (reason) {
      if (!disposed && id === previewGeneration) previewError = reason instanceof Error ? reason.message : 'Preview unavailable.';
    }
  }
  function closePreview() {
    previewGeneration++;
    preview = null;
    previewUrl = '';
    previewError = '';
  }
</script>

<svelte:window onclick={() => closeMenu()} onkeydown={event => { if (event.key === 'Escape') closeMenu(true); }} onresize={() => closeMenu()} />

<section class="files-workspace" aria-labelledby="workspace-files-title">
  <header class="heading">
    <div><h1 id="workspace-files-title">Files</h1><p>Browse and export files from across your workspace.</p></div>
    {#if isAdmin}<button class="button" onclick={() => settings = true}><Settings size={16}/> Access settings</button>{/if}
  </header>

  {#if transferError}<div class="feedback error" role="alert">{transferError}</div>{/if}
  {#if notice}<div class="feedback" role="status">{notice}<button class="tool" aria-label="Dismiss download notice" onclick={() => notice = ''}><X size={16}/></button></div>{/if}

  {#if !access && busy}
    <p class="empty" role="status">Checking file access…</p>
  {:else if !access && error}
    <div class="empty" role="alert"><h2>Files couldn’t be opened</h2><p>{error}</p><button class="button" onclick={() => void load()}>Try again</button></div>
  {:else if !access?.can_browse}
    <div class="empty disabled">
      <Folder size={34}/>
      <h2>Files access is not enabled for this account</h2>
      {#if isAdmin}
        <p>Choose who can browse files and download ZIP archives.</p>
        <button class="button primary" onclick={() => settings = true}>Set up file access</button>
      {:else}
        <p>Ask an administrator for access to Files.</p>
      {/if}
    </div>
  {:else}
    <div class="explorer">
      <div class="address-row">
        <div class="navigation-buttons" aria-label="Folder navigation">
          <button class="tool" title="Back" aria-label="Back" disabled={!back.length} onclick={goBack}><ArrowLeft size={18}/></button>
          <button class="tool" title="Forward" aria-label="Forward" disabled={!ahead.length} onclick={goForward}><ArrowRight size={18}/></button>
          <button class="tool" title="Up one folder" aria-label="Up one folder" disabled={!location.prefix} onclick={goUp}><ArrowUp size={18}/></button>
          <button class="tool" title="Refresh folder" aria-label="Refresh folder" disabled={busy} onclick={resetPage}><RefreshCw size={17}/></button>
        </div>
        <nav class="breadcrumbs" aria-label="Folder path">
          <button aria-current={pathParts.length ? undefined : 'location'} onclick={() => navigate('')}><Home size={15}/> All files</button>
          {#each pathParts as part, index}
            <ChevronRight size={14} aria-hidden="true"/>
            <button aria-current={index === pathParts.length - 1 ? 'location' : undefined} onclick={() => navigate(pathParts.slice(0, index + 1).join('/') + '/')}>{label(part)}</button>
          {/each}
        </nav>
        <form class="search" onsubmit={event => { event.preventDefault(); navigate(location.prefix, search.trim()); }}>
          <Search size={16} aria-hidden="true"/>
          <input type="search" maxlength={120} aria-label="Search files in this location" placeholder={location.prefix ? 'Search this location' : 'Search all files'} bind:value={search}/>
          <button class="tool" type="submit" aria-label="Search" title="Search"><ArrowRight size={17}/></button>
        </form>
      </div>

      <div class="browser" class:with-inspector={detailsOpen}>
        <nav class="locations" aria-label="File locations">
          <h2>Locations</h2>
          {#each sources as source}
            <button class:current={source.path === activeSource.path} aria-current={source.path === activeSource.path ? 'location' : undefined} onclick={() => navigate(source.path)}>
              <source.icon size={18}/> <span>{source.label}</span>
            </button>
          {/each}
          <p>{access.scope === 'own' ? 'Own files only' : 'Files you can access'}</p>
        </nav>

        <div class="listing">
          <header class="listing-heading">
            <div>
              <h2>{location.query ? 'Search results' : pathParts.length ? label(pathParts[pathParts.length - 1]) : 'All files'}</h2>
              {#if location.query}<p>“{location.query}” in {pathLabel(location.prefix)}</p>{/if}
            </div>
            <div class="actions">
              {#if location.query}<button class="button" onclick={() => navigate(location.prefix)}>Clear search</button>{/if}
              {#if single}<button class="button" onclick={() => open(single!)} disabled={busy}>{single.kind === 'folder' ? 'Open folder' : 'Preview'}</button>{/if}
              {#if canArchive}
                <button class="button primary" disabled={busy || transfer || archiveTooLarge} onclick={() => void download(selectedFiles.map(file => file.id), true)}>
                  <Archive size={16}/> Export ZIP
                </button>
              {/if}
              <button class="tool" aria-label="Details pane" title="Details pane" aria-pressed={detailsOpen} onclick={() => detailsOpen = !detailsOpen}><Info size={18}/></button>
            </div>
          </header>

          {#if location.prefix.startsWith('Drive/') || location.query && !location.prefix}
            <label class="versions"><input type="checkbox" bind:checked={includeVersions} onchange={resetPage}/> Include past Drive versions</label>
          {/if}
          {#if archiveTooLarge && canArchive}<p class="selection-note">ZIP exports are limited to 8 GiB. Select fewer files.</p>{/if}

          <div class="files-table" aria-busy={busy} onscroll={() => closeMenu()}>
            {#if error}
              <div class="empty" role="alert"><h3>This location couldn’t be loaded</h3><p>{error}</p><button class="button" onclick={resetPage}>Try again</button></div>
            {:else if busy && !entries.length}
              <p class="empty" role="status">Loading files…</p>
            {:else if !entries.length}
              <div class="empty">
                {#if location.query}<Search size={30}/>{:else}<Folder size={32}/>{/if}
                <h3>{location.query ? 'No matching files' : 'No files here yet'}</h3>
                <p>{location.query ? 'Try a different name or search from All files.' : 'Files appear here when they’re added in a source workspace you can access.'}</p>
                {#if location.query}<button class="button" onclick={() => navigate(location.prefix)}>Clear search</button>{/if}
              </div>
            {:else}
              <table aria-label="Files and folders">
                <thead><tr>
                  <th class="select-column"><input type="checkbox" aria-label="Select all files on this page" checked={fullySelected} disabled={!filesOnPage.length || busy} onchange={event => { selectedIds = event.currentTarget.checked ? filesOnPage.map(entryKey) : []; anchor = ''; detailsOpen = true; }}/></th>
                  <th>Name</th><th class="size-column">Size</th><th class="date-column">Added</th><th class="menu-column"><span class="sr-only">Actions</span></th>
                </tr></thead>
                <tbody>
                  {#each entries as entry (entryKey(entry))}
                    {@const name = entryLabel(entry)}
                    {@const marked = selectedIds.includes(entryKey(entry))}
                    <tr class:marked oncontextmenu={event => void showMenu(entry, event.currentTarget, event)}>
                      <td>{#if entry.kind === 'file'}<input type="checkbox" aria-label={`Select ${name}`} checked={marked} onchange={event => toggleFile(entry.file.id, event.currentTarget.checked)}/>{/if}</td>
                      <td>
                        <button class="entry" onclick={event => select(entry, event)} ondblclick={() => open(entry)} onkeydown={event => onNameKey(event, entry)} title={name}>
                          {#if entry.kind === 'folder'}<Folder size={20} class="folder-icon"/>{:else}<File size={19} class="document-icon"/>{/if}
                          <span>{name}</span>
                        </button>
                        {#if entry.kind === 'file' && location.query}<small class="result-path">{pathLabel(entry.file.folder)}</small>{/if}
                        {#if entry.kind === 'file' && !entry.file.current_version}<small class="result-path">Past version</small>{/if}
                      </td>
                      <td class="size-column">{entry.kind === 'file' ? size(entry.file.size) : '—'}</td>
                      <td class="date-column">{entry.kind === 'file' ? new Date(entry.file.created_at).toLocaleDateString() : '—'}</td>
                      <td><button class="tool more" aria-label={`Actions for ${name}`} aria-expanded={context?.entry === entry} onclick={event => { event.stopPropagation(); if (context?.entry === entry) closeMenu(); else void showMenu(entry, event.currentTarget); }}><MoreHorizontal size={19}/></button></td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {/if}
          </div>
          <footer class="status-bar">
            <span>{selected.length ? `${selected.length} selected${selectedFiles.length ? ' · ' + size(totalBytes) : ''}` : `${entries.length} ${entries.length === 1 ? 'item' : 'items'}`}</span>
            {#if selected.length}<button class="tool" onclick={clearSelection}>Clear selection</button>{/if}
            {#if previousPages.length || next}
              <div class="pages"><button class="tool" disabled={!previousPages.length || busy} onclick={() => goPage(false)}>Previous</button><span>Page {previousPages.length + 1}</span><button class="tool" disabled={!next || busy} onclick={() => goPage(true)}>Next</button></div>
            {/if}
          </footer>
        </div>

        {#if detailsOpen}
          <aside class="inspector" aria-label="Selection details">
            <header><h2>Details</h2><button class="tool" aria-label="Close details pane" onclick={() => detailsOpen = false}><X size={16}/></button></header>
            {#if single}
              <div class="item-identity">
                {#if single.kind === 'folder'}<Folder size={27}/>{:else}<File size={27}/>{/if}
                <h3>{entryLabel(single)}</h3>
                <p>{single.kind === 'folder' ? 'Folder' : single.file.current_version ? 'Current version' : 'Past version'}</p>
              </div>
              {#if single.kind === 'file'}
                {@const file = single.file}
                <dl><dt>Location</dt><dd>{pathLabel(file.folder)}</dd><dt>Size</dt><dd>{size(file.size)}</dd><dt>Added</dt><dd>{new Date(file.created_at).toLocaleString()}</dd></dl>
                <div class="inspector-actions">
                  <button class="button" onclick={() => open(single!)}><Eye size={16}/> Preview</button>
                  <button class="button" disabled={transfer} onclick={() => void download([file.id])}><ArrowDownToLine size={16}/> Download file</button>
                  {#if fileSourceLink(file)}<a class="button" href={fileSourceLink(file)}>Open in {file.source === 'records' ? 'Records' : file.source === 'drive' ? 'Drive' : 'Collaboration'}</a>{/if}
                </div>
              {:else}
                <div class="inspector-actions"><button class="button primary" onclick={() => open(single!)}><Folder size={16}/> Open folder</button></div>
              {/if}
            {:else if selected.length}
              <div class="item-identity"><Archive size={27}/><h3>{selectedFiles.length} files selected</h3><p>{size(totalBytes)}</p></div>
              {#if !access.can_export}<p class="inspector-hint">Your role can download individual files. Ask an administrator for ZIP export access.</p>{/if}
            {:else}
              <div class="inspector-hint"><CircleHelp size={22}/><p>Select a file to see its details and download it. Double-click a folder to open it.</p></div>
            {/if}
          </aside>
        {/if}
      </div>
    </div>
  {/if}
</section>

{#if context}
  {@const entry = context.entry}
  <div class="context-menu" bind:this={menu} style:left={context.x + 'px'} style:top={context.y + 'px'} aria-label="File actions">
    <button class="tool" onclick={() => open(entry)}>{#if entry.kind === 'folder'}<Folder size={16}/> Open folder{:else}<Eye size={16}/> Preview{/if}</button>
    {#if entry.kind === 'file'}
      <button class="tool" disabled={transfer} onclick={() => void download([entry.file.id])}><ArrowDownToLine size={16}/> Download file</button>
      {#if canArchive}<button class="tool" disabled={transfer || archiveTooLarge} onclick={() => void download(selectedFiles.map(file => file.id), true)}><Archive size={16}/> Export selected ZIP</button>{/if}
      {@const source = fileSourceLink(entry.file)}
      {#if source}<a class="tool" href={source}>Open source</a>{/if}
    {/if}
  </div>
{/if}

{#if settings}
  <FilesAccessDialog onClose={() => settings = false} onChanged={() => { onAccessChanged(); applyLocation(root); }}/>
{/if}

{#if preview}
  <dialog class="file-preview" bind:this={previewDialog} onclose={closePreview} onclick={event => { if (event.target === previewDialog) { const rect = previewDialog.getBoundingClientRect(); if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) previewDialog.close(); } }} aria-labelledby="browser-preview-title">
    <header><div><h2 id="browser-preview-title">{preview.file_name}</h2><p>{size(preview.size)} · {preview.mime_type}</p></div><div class="actions"><button class="button" disabled={transfer} onclick={() => preview && void download([preview.id])}><ArrowDownToLine size={16}/> Download file</button><button class="tool" aria-label="Close file preview" onclick={() => previewDialog.close()}><X size={20}/></button></div></header>
    {#if transferError}<p class="feedback error" role="alert">{transferError}</p>{/if}
    {#if previewError}<p class="feedback error" role="alert">{previewError}</p>
    {:else if !previewUrl}<p role="status">Preparing preview…</p>
    {:else if preview.mime_type.startsWith('image/')}<img src={previewUrl} alt={preview.file_name} onerror={() => previewError = 'The image could not be opened. Download the original.'}/>
    {:else if preview.mime_type.startsWith('video/')}<video controls src={previewUrl} onerror={() => previewError = 'The video could not be opened. Download the original.'}><track kind="captions"/></video>
    {:else if preview.mime_type.startsWith('audio/')}<audio controls src={previewUrl} onerror={() => previewError = 'The audio could not be opened. Download the original.'}></audio>
    {:else if /\.(pdf|docx?|odt|rtf|xlsx?|ods|pptx?|odp|txt|csv)$/i.test(preview.file_name)}<iframe title={`Preview of ${preview.file_name}`} sandbox="" src={previewUrl}></iframe>
    {:else}<p>Preview is unavailable for this format. Download the file to open it.</p>{/if}
  </dialog>
{/if}

<style>
  .files-workspace { padding: clamp(.75rem, 2vw, 1.4rem); min-width: 0; }
  h1, h2, h3, p { margin: 0; }
  .heading, .listing-heading, .inspector header, .file-preview header, .status-bar, .feedback { display: flex; justify-content: space-between; align-items: center; gap: .65rem; }
  .heading { margin-bottom: 1rem; flex-wrap: wrap; }
  .heading h1 { font-size: 1.45rem; }
  .heading p, .listing-heading p, .locations p, .inspector p, .file-preview p, .empty p { color: var(--muted); line-height: 1.5; margin-top: .3rem; }
  .explorer { --highlight: color-mix(in srgb, var(--primary) 11%, var(--surface)); border: 1px solid var(--line); border-radius: .65rem; background: var(--surface); min-width: 0; }
  .address-row { display: grid; grid-template-columns: auto minmax(0, 1fr) minmax(11rem, 18rem); gap: .55rem; align-items: center; padding: .55rem; border-bottom: 1px solid var(--line); }
  .navigation-buttons, .breadcrumbs, .search, .actions, .pages { display: flex; align-items: center; gap: .25rem; min-width: 0; }
  .tool, .entry, .locations button, .breadcrumbs button { border: 1px solid transparent; border-radius: .35rem; background: transparent; color: inherit; font: inherit; cursor: pointer; }
  .tool { display: inline-flex; align-items: center; justify-content: center; gap: .4rem; padding: .4rem; min-height: 2rem; text-decoration: none; }
  .tool:hover:enabled, .tool[aria-pressed="true"], .breadcrumbs button:hover, .locations button:hover, .locations .current { background: var(--highlight, var(--surface-soft)); }
  .tool:disabled { opacity: .45; cursor: default; }
  .breadcrumbs { overflow-x: auto; background: var(--surface-soft); border: 1px solid var(--line); border-radius: .4rem; padding: .15rem; }
  .breadcrumbs button { display: inline-flex; align-items: center; gap: .35rem; padding: .35rem; white-space: nowrap; }
  .breadcrumbs :global(svg) { flex-shrink: 0; }
  .breadcrumbs [aria-current] { font-weight: 650; }
  .search { border: 1px solid var(--line); border-radius: .4rem; padding: 0 .2rem 0 .5rem; color: var(--muted); }
  .search input { flex: 1; width: 0; min-width: 0; border: 0; padding: .45rem .2rem; background: transparent; font: inherit; color: var(--text); }
  .browser { display: grid; grid-template-columns: 12rem minmax(0, 1fr); min-height: min(66dvh, 40rem); }
  .browser.with-inspector { grid-template-columns: 12rem minmax(0, 1fr) minmax(12rem, 17rem); }
  .locations, .inspector { min-width: 0; background: var(--surface-soft); padding: .7rem; }
  .locations { border-right: 1px solid var(--line); }
  .locations h2, .inspector h2 { font-size: .88rem; margin: .35rem .45rem .6rem; }
  .locations button { display: flex; align-items: center; text-align: left; gap: .58rem; padding: .55rem .45rem; width: 100%; overflow-wrap: anywhere; }
  .locations :global(svg), .entry :global(svg) { flex-shrink: 0; }
  .locations .current { color: var(--primary); font-weight: 650; }
  .locations p { font-size: .8rem; margin: 1rem .45rem; }
  .listing { min-width: 0; display: flex; flex-direction: column; }
  .listing-heading { flex-wrap: wrap; padding: .65rem .85rem; min-height: 3rem; }
  .listing-heading h2 { font-size: 1.07rem; overflow-wrap: anywhere; }
  .listing-heading p, .selection-note, .versions { font-size: .86rem; }
  .actions { flex-wrap: wrap; gap: .4rem; }
  .versions, .selection-note { display: flex; align-items: center; gap: .4rem; padding: 0 .85rem .6rem; }
  .files-table { flex: 1; max-height: 64dvh; overflow: auto; border-top: 1px solid var(--line); }
  table { border-collapse: separate; border-spacing: 0; width: 100%; font-size: .93rem; }
  th { position: sticky; z-index: 1; top: 0; background: var(--surface-soft); color: var(--muted); text-align: left; font-weight: 600; }
  td, th { padding: .44rem .55rem; border-bottom: 1px solid var(--line); vertical-align: middle; white-space: normal; }
  tr:hover td { background: var(--surface-soft); }
  tr.marked td { background: var(--highlight); }
  .select-column, .menu-column { width: 2.4rem; }
  .size-column, .date-column { white-space: nowrap; }
  .entry { display: flex; width: 100%; align-items: center; gap: .6rem; text-align: left; padding: .35rem .1rem; }
  .entry span { min-width: 0; overflow-wrap: anywhere; white-space: normal; }
  .entry :global(.folder-icon) { color: var(--primary); fill: color-mix(in srgb, var(--primary) 14%, transparent); }
  .entry :global(.document-icon) { color: var(--muted); }
  .result-path { display: block; color: var(--muted); font-size: .78rem; padding-left: 1.9rem; overflow-wrap: anywhere; }
  .status-bar { justify-content: flex-start; padding: .3rem .65rem; border-top: 1px solid var(--line); flex-wrap: wrap; color: var(--muted); font-size: .83rem; }
  .pages { margin-left: auto; }
  .inspector { border-left: 1px solid var(--line); }
  .inspector h2 { margin-bottom: .35rem; }
  .item-identity { padding: 1rem .35rem .55rem; overflow-wrap: anywhere; }
  .item-identity h3 { margin-top: .45rem; font-size: 1rem; }
  .inspector p, dl { font-size: .86rem; }
  dl { margin: .35rem; overflow-wrap: anywhere; }
  dt { margin-top: .65rem; color: var(--muted); }
  dd { margin: .16rem 0 0; }
  .inspector-actions { display: grid; gap: .4rem; margin: .9rem .35rem; }
  .inspector-actions .button { justify-content: flex-start; white-space: normal; }
  .inspector-hint { padding: 1rem .35rem; color: var(--muted); }
  .empty { text-align: center; padding: 2.6rem 1rem; overflow-wrap: anywhere; }
  .empty h2, .empty h3 { margin-top: .55rem; }
  .empty .button { margin-top: .8rem; }
  .disabled { border: 1px solid var(--line); border-radius: .6rem; background: var(--surface); }
  .feedback { padding: .65rem .8rem; border: 1px solid var(--line); border-radius: .4rem; margin-bottom: .6rem; overflow-wrap: anywhere; }
  .feedback.error { border-color: var(--danger, #b54345); }
  .context-menu { position: fixed; z-index: 100; display: grid; min-width: 11rem; max-width: calc(100vw - 1rem); padding: .3rem; border: 1px solid var(--line); border-radius: .45rem; background: var(--surface); color: var(--text); box-shadow: var(--shadow-popover); }
  .context-menu .tool { justify-content: flex-start; }
  .file-preview { width: min(70rem, calc(100vw - 1.5rem)); max-height: 90dvh; overflow: auto; box-sizing: border-box; color: var(--text); background: var(--surface); border: 1px solid var(--line); border-radius: .65rem; padding: 1rem; }
  .file-preview::backdrop { background: #0009; }
  .file-preview h2 { font-size: 1.11rem; overflow-wrap: anywhere; }
  .file-preview header { align-items: start; flex-wrap: wrap; padding-bottom: .65rem; border-bottom: 1px solid var(--line); }
  .file-preview iframe { width: 100%; height: 65dvh; border: 0; background: white; margin-top: .6rem; }
  .file-preview img, .file-preview video { display: block; max-width: 100%; max-height: 65dvh; margin: .6rem auto; object-fit: contain; }
  .file-preview audio { width: 100%; margin-top: 1rem; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0, 0, 0, 0); }
  @media (max-width: 1080px) {
    .browser.with-inspector { grid-template-columns: 10rem minmax(0, 1fr); }
    .browser { grid-template-columns: 10rem minmax(0, 1fr); }
    .inspector { grid-column: 2; border-left: 0; border-top: 1px solid var(--line); }
  }
  @media (max-width: 660px) {
    .address-row { grid-template-columns: auto minmax(0, 1fr); }
    .search { grid-column: 1 / -1; }
    .browser, .browser.with-inspector { grid-template-columns: minmax(0, 1fr); }
    .locations { display: flex; flex-wrap: wrap; gap: .25rem; border-right: 0; border-bottom: 1px solid var(--line); padding: .3rem; }
    .locations button { width: auto; min-width: 0; max-width: 100%; }
    .locations h2, .locations p, .date-column, .size-column { display: none; }
    table { table-layout: fixed; }
    .select-column, .menu-column { width: 2.15rem; box-sizing: border-box; }
    td, th { padding-inline: .3rem; }
    .inspector { grid-column: 1; }
  }
</style>
