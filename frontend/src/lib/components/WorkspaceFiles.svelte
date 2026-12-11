<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';
  import { tabPanel } from '../util/tabIndicator';
  import { ArrowDownToLine, ArrowLeft, ArrowRight, ArrowUp, Archive, ChevronRight, CircleHelp, Database, ExternalLink, Eye, File, FileSpreadsheet, FileText, Film, Folder, HardDrive, Home, Image, Info, LayoutGrid, List, MessageSquare, MoreHorizontal, Music, Pencil, RefreshCw, Search, Send, SlidersHorizontal, X } from '@lucide/svelte';
  import { browseFiles, recentBrowserFiles, renameBrowserAttachment, fileBrowserAccess, browserFileTicket, loadBrowserFilePreview, fileSourceLink, type BrowserFile, type BrowserFileKind, type BrowserEntry, type BrowserAccess } from '../api/fileBrowser';
  import FilePreview from './FilePreview.svelte';
  import FileSearchField from './FileSearchField.svelte';
  import RenameAttachmentDialog from './RenameAttachmentDialog.svelte';
  import SendRecordDialog from './SendRecordDialog.svelte';
  import { fileLinkHash } from '../api/fileLinks';
  import { floatingMenu } from '../util/floating';

  let { isAdmin = false, revision = 0 }: {
    isAdmin?: boolean;
    revision?: number;
  } = $props();

  const sources = [
    { path: '', label: 'All files', icon: Home },
    { path: 'Records/', label: 'Record attachments', icon: Database },
    { path: 'Drive/', label: 'Drive', icon: HardDrive },
    { path: 'Collaboration/', label: 'Conversations', icon: MessageSquare },
    { path: 'Workspace assets/', label: 'Workspace assets', icon: Image }
  ];

  const fileTypes: { value: BrowserFileKind; label: string }[] = [
    { value: '', label: 'View all' }, { value: 'document', label: 'Documents' },
    { value: 'spreadsheet', label: 'Spreadsheets' }, { value: 'pdf', label: 'PDFs' },
    { value: 'image', label: 'Images' }, { value: 'media', label: 'Media' },
  ];

  type Location = { prefix: string; query: string; kind: BrowserFileKind };
  const root: Location = { prefix: '', query: '', kind: '' };
  let location = $state<Location>(root);
  let back = $state<Location[]>([]);
  let ahead = $state<Location[]>([]);
  let search = $state('');
  let includeVersions = $state(false);
  let filtersOpen = $state(false);
  let shortcutsOpen = $state(false);
  let recentlyAdded = $state<BrowserFile[]>([]);
  let sourceLabels = $state<Record<string, string>>({});
  let access = $state<BrowserAccess | null>(null);
  let entries = $state<BrowserEntry[]>([]);
  let cursor = $state('');
  let previousPages = $state<string[]>([]);
  let next = $state<string | null>(null);
  let selectedIds = $state<string[]>([]);
  let anchor = $state('');
  let detailsOpen = $state(false);
  let layout = $state<'tiles' | 'list'>('list');
  let busy = $state(true);
  let transfer = $state(false);
  let error = $state('');
  let transferError = $state('');
  let notice = $state('');
  let renaming = $state<BrowserFile | null>(null);
  let sendingFile = $state<BrowserFile | null>(null);
  let preview = $state<BrowserFile | null>(null);
  let menu = $state<HTMLDivElement>(null!);
  let context = $state<{ entry: BrowserEntry; trigger: HTMLElement; pointerOffset?: { x: number; y: number } } | null>(null);
  let controller: AbortController | undefined;
  let generation = 0;
  let disposed = false;

  const pathParts = $derived(location.prefix.split('/').filter(Boolean));
  const atHome = $derived(!location.prefix && !location.query && !location.kind);
  const locationName = $derived(pathParts.length ? label(pathParts[pathParts.length - 1]) : 'All files');
  const selected = $derived(entries.filter(entry => selectedIds.includes(entryKey(entry))));
  const selectedFiles = $derived(selected.flatMap(entry => entry.kind === 'file' ? [entry.file] : []));
  const single = $derived(selected.length === 1 ? selected[0] : null);
  const totalBytes = $derived(selectedFiles.reduce((total, item) => total + item.size, 0));
  const filesOnPage = $derived(entries.filter(entry => entry.kind === 'file'));
  const fullySelected = $derived(filesOnPage.length > 0 && filesOnPage.every(entry => selectedIds.includes(entryKey(entry))));
  const canArchive = $derived(!!access?.can_export && selectedFiles.length > 0 && selectedFiles.length === selected.length);
  const archiveTooLarge = $derived(totalBytes > 8 * 1024 ** 3);

  onMount(() => {
    try {
      if (localStorage.getItem('mx-origin-files-layout') === 'tiles') layout = 'tiles';
    } catch { /* storage can be disabled */ }
    void load();
  });
  onDestroy(() => {
    disposed = true;
    controller?.abort();
  });
  let observedRevision = untrack(() => revision);
  $effect(() => {
    if (revision !== observedRevision) {
      observedRevision = revision;
      void load();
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

  function sourceName(file: BrowserFile) { return label(file.folder.split('/')[0]); }
  function fileFormat(file: BrowserFile) {
    const extension = file.file_name.match(/\.([a-z\d]{1,8})$/i)?.[1];
    return extension?.toUpperCase() || 'File';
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
        recentlyAdded = [];
        selectedIds = [];
        next = null;
        sourceLabels = {};
        return;
      }
      // Refresh the home shortcuts only on the first page.
      const latest = atHome && !cursor ? recentBrowserFiles(request.signal).catch(() => null) : null;
      const page = await browseFiles({
        prefix: location.prefix, q: location.query, kind: location.kind, flat: !location.prefix,
        source: '', history: includeVersions, cursor: cursor || undefined
      }, request.signal);
      if (id !== generation || disposed) return;
      access = { ...permissions, can_export: page.can_export, scope: page.scope };
      entries = page.entries;
      sourceLabels = { ...sourceLabels, ...page.labels };
      selectedIds = selectedIds.filter(key => entries.some(entry => entryKey(entry) === key));
      next = page.next_cursor;
      if (latest) void latest.then(result => {
        if (id === generation && !disposed) {
          recentlyAdded = result?.entries.flatMap(entry => entry.kind === 'file' ? [entry.file] : []) ?? [];
        }
      });
    } catch (reason) {
      if (id !== generation || disposed || request.signal.aborted) return;
      entries = [];
      recentlyAdded = [];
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
    recentlyAdded = [];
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
  function navigate(prefix: string, query = '', kind: BrowserFileKind = '') {
    if (prefix === location.prefix && query === location.query && kind === location.kind) return;
    back = [...back, location];
    ahead = [];
    applyLocation({ prefix, query, kind });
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
  function activate(entry: BrowserEntry, event: MouseEvent) {
    if (event.detail === 0 || (event instanceof PointerEvent && event.pointerType === 'touch')) {
      open(entry);
      return;
    }
    select(entry, event);
  }
  async function renameFile(name: string) {
    const file = renaming;
    if (!file?.rename_revision) return;
    const result = await renameBrowserAttachment(file, name);
    if (disposed) return;
    resetPage();
    notice = `Renamed to “${result.attachment.file_name}”.`;
  }
  function select(entry: BrowserEntry, event: MouseEvent) {
    const key = entryKey(entry);
    if (event.shiftKey && entry.kind === 'file' && anchor) {
      const start = entries.findIndex(item => entryKey(item) === anchor);
      const end = entries.findIndex(item => entryKey(item) === key);
      if (start >= 0 && end >= 0) {
        selectedIds = entries.slice(Math.min(start, end), Math.max(start, end) + 1)
          .filter(item => item.kind === 'file').map(entryKey);
        return;
      }
    }
    if ((event.ctrlKey || event.metaKey) && entry.kind === 'file') toggleFile(key, !selectedIds.includes(key));
    else selectedIds = [key];
    anchor = key;
  }
  function toggleFile(key: string, checked: boolean) {
    const ids = selectedFiles.map(file => file.id).filter(id => id !== key);
    selectedIds = checked ? [...ids, key] : ids;
    anchor = key;
  }
  function open(entry: BrowserEntry) {
    context = null;
    if (entry.kind === 'folder') navigate(entry.prefix);
    else preview = entry.file;
  }
  function onNameKey(event: KeyboardEvent, entry: BrowserEntry) {
    if (event.key === 'Enter') {
      event.preventDefault();
      open(entry);
    } else if (event.key === 'ContextMenu' || event.shiftKey && event.key === 'F10') {
      event.preventDefault();
      showMenu(entry, event.currentTarget as HTMLElement);
    }
  }
  function showMenu(entry: BrowserEntry, trigger: HTMLElement, event?: MouseEvent) {
    event?.preventDefault();
    event?.stopPropagation();
    const key = entryKey(entry);
    // Keep the current range if a selected file is right-clicked.
    if (!selectedIds.includes(key)) selectedIds = [key];
    anchor = key;
    const box = trigger.getBoundingClientRect();
    const pointerOffset = event ? { x: event.clientX - box.left, y: event.clientY - box.top } : undefined;
    context = { entry, trigger, pointerOffset };
  }
  function showPointerMenu(entry: BrowserEntry, event: MouseEvent & { currentTarget: HTMLElement }) {
    const trigger = event.currentTarget.querySelector<HTMLElement>('.more');
    if (trigger) showMenu(entry, trigger, event);
  }
  function closeMenu(restoreFocus = false) {
    if (!context) return;
    const trigger = context.trigger;
    context = null;
    if (restoreFocus) trigger.focus({ preventScroll: true });
  }
  async function download(ids: string[], archive = false, fromPreview = false) {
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
      if (fromPreview) throw reason;
      transferError = reason instanceof Error ? reason.message : 'The download could not be started.';
    } finally {
      if (!disposed) transfer = false;
    }
  }
  function tileIcon(entry: BrowserEntry) {
    if (entry.kind === 'folder') return Folder;
    const { mime_type: mime, file_name: name } = entry.file;
    if (mime.startsWith('image/')) return Image;
    if (mime.startsWith('video/')) return Film;
    if (mime.startsWith('audio/')) return Music;
    if (/\.(xlsx?|xlsm|ods|csv)$/i.test(name)) return FileSpreadsheet;
    if (/\.(pdf|docx?|odt|rtf|txt)$/i.test(name)) return FileText;
    return File;
  }
  function chooseLayout(nextLayout: 'tiles' | 'list') {
    layout = nextLayout;
    closeMenu();
    try { localStorage.setItem('mx-origin-files-layout', layout); } catch { /* storage can be disabled */ }
  }
  function toggleMenu(entry: BrowserEntry, event: MouseEvent & { currentTarget: HTMLButtonElement }) {
    event.stopPropagation();
    if (context?.entry === entry) closeMenu();
    else showMenu(entry, event.currentTarget);
  }
  function selectPage(event: Event & { currentTarget: HTMLInputElement }) {
    selectedIds = event.currentTarget.checked ? filesOnPage.map(entryKey) : [];
    anchor = '';
  }
</script>

<svelte:window onclick={event => { if (!(event.target instanceof Node) || !menu?.contains(event.target)) closeMenu(); }} onkeydown={event => { if (event.key === 'Escape') closeMenu(true); }} />

{#snippet fileSearch()}
  <div class="library-search">
    <FileSearchField bind:value={search} label="Search files in this location"
      placeholder={location.prefix ? 'Search this location' : 'Search files'} maxLength={120}
      onSearch={() => navigate(location.prefix, search.trim(), location.kind)}/>
  </div>
{/snippet}

<section class="files-workspace" aria-labelledby="workspace-files-title" inert={!!renaming}>
  <header class="heading">
    <div class="files-title"><span><Folder size={22} aria-hidden="true"/></span><h1 id="workspace-files-title">Files</h1></div>
    {#if access?.can_browse && atHome}
      <button class="button icon-only shortcut-toggle" type="button" aria-label="File locations and recently added" title="File locations and recently added" aria-expanded={shortcutsOpen} aria-controls="file-shortcuts" onclick={() => shortcutsOpen = !shortcutsOpen}><LayoutGrid size={17} aria-hidden="true"/></button>
    {/if}
    {#if access?.can_browse && !location.prefix}{@render fileSearch()}{/if}
  </header>

  {#if transferError}<div class="feedback error" role="alert">{transferError}</div>{/if}
  {#if notice}<div class="feedback" role="status">{notice}<button class="tool" aria-label="Dismiss file notice" onclick={() => notice = ''}><X size={16}/></button></div>{/if}

  {#if !access && busy}
    <p class="empty" role="status">Checking file access…</p>
  {:else if !access && error}
    <div class="empty" role="alert"><h2>Files couldn’t be opened</h2><p>{error}</p><button class="button" onclick={() => void load()}>Try again</button></div>
  {:else if !access?.can_browse}
    <div class="empty disabled">
      <Folder size={34}/>
      <h2>Files access is not enabled for this account</h2>
      {#if isAdmin}
        <a class="button primary" href="#admin?section=files-access">Open Files access in Administration</a>
      {:else}
        <p>Ask an administrator for access to Files.</p>
      {/if}
    </div>
  {:else}
    <div class="file-workspace-layout" class:library-home={atHome}>
    {#if atHome}
      <aside id="file-shortcuts" class="file-shortcuts" class:expanded={shortcutsOpen} aria-label="File shortcuts">
      <nav class="source-cards" aria-label="File locations">
        <h2>Locations</h2>
        {#each sources.slice(1) as source}
          <button type="button" onclick={() => navigate(source.path)}>
            <span class="source-icon"><source.icon size={19} strokeWidth={1.8}/></span>
            <strong>{source.label}</strong>
            <ChevronRight size={15} class="source-arrow" aria-hidden="true"/>
          </button>
        {/each}
      </nav>
    {#if recentlyAdded.length}
      <section class="recent-section" aria-labelledby="recent-files-title">
        <h2 id="recent-files-title">Recently added</h2>
        <div class="recent-grid">
          {#each recentlyAdded as file (file.id)}
            {@const Icon = tileIcon({ kind: 'file', file })}
            <button type="button" class="recent-file" title={file.file_name} onclick={() => preview = file}>
              <span class="file-glyph"><Icon size={19}/></span>
              <span class="file-text"><strong>{file.file_name}</strong><small>{size(file.size)} <span aria-hidden="true">·</span> {fileFormat(file)}</small></span>
              <ArrowRight size={15} class="recent-arrow" aria-hidden="true"/>
            </button>
          {/each}
        </div>
      </section>
    {/if}
      </aside>
    {/if}

    <section class="file-library" aria-labelledby="file-library-title"
      use:tabPanel={{index:0,key:location.prefix,childSelector:':scope .files-table'}}>
      <div class="library-heading">
        <h2 id="file-library-title">{locationName}</h2>
        <span>{access.scope === 'own' ? 'Your files' : 'Files you can access'}</span>
      </div>
      {#if pathParts.length || back.length || ahead.length}
        <div class="address-row">
          <div class="navigation-buttons" aria-label="Folder navigation">
            <button class="tool" title="Back" aria-label="Back" disabled={!back.length} onclick={goBack}><ArrowLeft size={17}/></button>
            <button class="tool" title="Forward" aria-label="Forward" disabled={!ahead.length} onclick={goForward}><ArrowRight size={17}/></button>
            <button class="tool" title="Up one folder" aria-label="Up one folder" disabled={!location.prefix} onclick={goUp}><ArrowUp size={17}/></button>
          </div>
          <nav class="breadcrumbs" aria-label="Folder path">
            <button aria-current={pathParts.length ? undefined : 'location'} onclick={() => navigate('')}><Home size={14}/> All files</button>
            {#each pathParts as part, index}
              <ChevronRight size={13} aria-hidden="true"/>
              <button aria-current={index === pathParts.length - 1 ? 'location' : undefined} onclick={() => navigate(pathParts.slice(0, index + 1).join('/') + '/')}>{label(part)}</button>
            {/each}
          </nav>
        </div>
      {/if}
      <div class="library-controls">
        <div class="file-command-slot">
          {#if selected.length}
            <div class="selection-actions" role="group" aria-label="File commands">
              <strong aria-live="polite">{selected.length} selected</strong>
              {#if single}
                <button class="tool" aria-label={single.kind === 'folder' ? 'Open folder' : 'Preview'} title={single.kind === 'folder' ? 'Open folder' : 'Preview'} onclick={() => single && open(single)} disabled={busy}>
                  {#if single.kind === 'folder'}<Folder size={17}/><span>Open folder</span>{:else}<Eye size={17}/><span>Preview</span>{/if}
                </button>
                {#if single.kind === 'file'}<button class="tool" aria-label="Download" title="Download" disabled={busy || transfer} onclick={() => single?.kind === 'file' && void download([single.file.id])}><ArrowDownToLine size={17}/><span>Download</span></button>{/if}
              {/if}
              {#if canArchive}
                <button class="tool" aria-label="Export ZIP" title={archiveTooLarge ? 'ZIP exports are limited to 8 GiB. Select fewer files.' : 'Export ZIP'} disabled={busy || transfer || archiveTooLarge} onclick={() => void download(selectedFiles.map(file => file.id), true)}><Archive size={17}/><span>Export ZIP</span></button>
              {/if}
              <button class="tool" aria-label="Details pane" title="Details pane" aria-pressed={detailsOpen} onclick={() => detailsOpen = !detailsOpen}><Info size={17}/><span>Details</span></button>
              <button class="tool" aria-label="Clear selection" title="Clear selection" onclick={clearSelection}><X size={16}/></button>
            </div>
          {:else}
            <div class="segments" role="group" aria-label="File type">
              {#each fileTypes as type}
                <button type="button" aria-pressed={location.kind === type.value} onclick={() => navigate(location.prefix, location.query, type.value)}>{type.label}</button>
              {/each}
            </div>
            <label class="compact-file-type">
              <span class="sr-only">File type</span>
              <select value={location.kind} onchange={event => navigate(location.prefix, location.query, event.currentTarget.value as typeof location.kind)}>
                {#each fileTypes as type}<option value={type.value}>{type.label}</option>{/each}
              </select>
            </label>
          {/if}
        </div>
        <div class="search-tools">
          {#if location.prefix}{@render fileSearch()}{/if}
          <button class="button" type="button" aria-expanded={filtersOpen} aria-controls="file-view-options" onclick={() => filtersOpen = !filtersOpen}><SlidersHorizontal size={16}/> Filters</button>
        </div>
      </div>
      {#if filtersOpen}
        <div class="listing-options" id="file-view-options">
          <div class="layout-toggle" role="group" aria-label="File layout">
            <button class="tool" aria-label="List" title="List" aria-pressed={layout === 'list'} onclick={() => chooseLayout('list')}><List size={17}/></button>
            <button class="tool" aria-label="Tiles" title="Tiles" aria-pressed={layout === 'tiles'} onclick={() => chooseLayout('tiles')}><LayoutGrid size={17}/></button>
          </div>
          <label><input type="checkbox" bind:checked={includeVersions} onchange={resetPage}/> Include past Drive versions</label>
          <button class="tool" title="Refresh folder" aria-label="Refresh folder" disabled={busy} onclick={resetPage}><RefreshCw size={16}/></button>
        </div>
      {/if}
      {#if location.query}
        <div class="query-status"><span>Results for “{location.query}”</span><button class="tool" onclick={() => navigate(location.prefix, '', location.kind)}>Clear search</button></div>
      {/if}

      <div class="browser" class:with-inspector={detailsOpen}>
        <div class="listing">
          <div class="files-table" aria-busy={busy}>
            {#if error}
              <div class="empty" role="alert"><h3>This location couldn’t be loaded</h3><p>{error}</p><button class="button" onclick={resetPage}>Try again</button></div>
            {:else if busy && !entries.length}
              <div class="empty loading-files" role="status"><span class="loader" aria-hidden="true"></span>Loading files…</div>
            {:else if !entries.length}
              <div class="empty">
                {#if location.query}<Search size={30}/>{:else}<Folder size={32}/>{/if}
                <h3>{location.query || location.kind ? 'No matching files' : 'No files here yet'}</h3>
                <p>{location.query ? 'Try a different name or search from All files.' : 'Files appear here when they’re added in a source workspace you can access.'}</p>
                {#if location.query}<button class="button" onclick={() => navigate(location.prefix)}>Clear search</button>{/if}
              </div>
            {:else if layout === 'tiles'}
              <ul class="tiles" aria-label="Files and folders">
                {#each entries as entry (entryKey(entry))}
                  {@const name = entryLabel(entry)}
                  {@const marked = selectedIds.includes(entryKey(entry))}
                  {@const Icon = tileIcon(entry)}
                  <li class:marked class:folder-tile={entry.kind === 'folder'} oncontextmenu={event => showPointerMenu(entry, event)}>
                    {#if entry.kind === 'file'}<input type="checkbox" aria-label={`Select ${name}`} checked={marked} onchange={event => toggleFile(entry.file.id, event.currentTarget.checked)}/>{/if}
                    <button class="tool more" aria-label={`Actions for ${name}`} aria-expanded={context?.entry === entry} onclick={event => toggleMenu(entry, event)}><MoreHorizontal size={18}/></button>
                    <button class="entry tile-entry" onclick={event => activate(entry, event)} ondblclick={() => open(entry)} onkeydown={event => onNameKey(event, entry)} aria-label={name} title={name}>
                      <span class="tile-icon"><Icon size={34} strokeWidth={1.5}/></span>
                      <span class="tile-name">{name}</span>
                    </button>
                    {#if entry.kind === 'file'}
                      <small class="tile-meta">{size(entry.file.size)}{!entry.file.current_version ? ' · Past version' : ''}</small>
                      {#if location.query}<small class="tile-meta">{pathLabel(entry.file.folder)}</small>{/if}
                    {/if}
                  </li>
                {/each}
              </ul>
            {:else}
              <table aria-label="Files and folders">
                <thead><tr>
                  <th class="select-column"><input type="checkbox" aria-label="Select all files on this page" checked={fullySelected} disabled={!filesOnPage.length || busy} onchange={selectPage}/></th>
                  <th>File name</th><th class="source-column">Location</th><th class="date-column">Added</th><th class="menu-column"><span class="sr-only">Actions</span></th>
                </tr></thead>
                <tbody>
                  {#each entries as entry (entryKey(entry))}
                    {@const name = entryLabel(entry)}
                    {@const marked = selectedIds.includes(entryKey(entry))}
                    {@const Icon = tileIcon(entry)}
                    <tr class:marked oncontextmenu={event => showPointerMenu(entry, event)}>
                      <td>{#if entry.kind === 'file'}<input type="checkbox" aria-label={`Select ${name}`} checked={marked} onchange={event => toggleFile(entry.file.id, event.currentTarget.checked)}/>{/if}</td>
                      <td>
                        <button class="entry" onclick={event => activate(entry, event)} ondblclick={() => open(entry)} onkeydown={event => onNameKey(event, entry)} aria-label={name} title={name}>
                          <span class="file-glyph" class:folder-glyph={entry.kind === 'folder'}><Icon size={19}/></span>
                          <span class="file-text"><strong>{name}</strong>
                            {#if entry.kind === 'file'}
                              <small>{size(entry.file.size)} <span aria-hidden="true">·</span> {fileFormat(entry.file)}{entry.file.current_version ? '' : ' · Past version'}</small>
                            {:else}<small>Folder</small>{/if}
                          </span>
                        </button>
                      </td>
                      <td class="source-column">
                        {#if entry.kind === 'file'}<span class="source-name" title={pathLabel(entry.file.folder)}>{sourceName(entry.file)}</span>{:else}—{/if}
                      </td>
                      <td class="date-column">{entry.kind === 'file' ? new Date(entry.file.created_at).toLocaleDateString() : '—'}</td>
                      <td><button class="tool more" aria-label={`Actions for ${name}`} aria-expanded={context?.entry === entry} onclick={event => toggleMenu(entry, event)}><MoreHorizontal size={19}/></button></td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {/if}
          </div>
          {#if archiveTooLarge && canArchive}<p class="selection-note">ZIP exports are limited to 8 GiB. Select fewer files.</p>{/if}
          <footer class="status-bar">
            {#if busy && !entries.length || error}<span></span>
            {:else}<span>{selected.length ? `${selected.length} selected${selectedFiles.length ? ' · ' + size(totalBytes) : ''}` : `${entries.length} ${entries.length === 1 ? 'item' : 'items'}`}</span>{/if}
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
                  {#if file.rename_revision}<button class="button" type="button" onclick={() => renaming = file}><Pencil size={16}/> Rename</button>{/if}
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
    </section>
    </div>
  {/if}
</section>

{#if context}
  {@const entry = context.entry}
  <div class="context-menu" bind:this={menu} role="group" aria-label="File actions"
    use:floatingMenu={{ anchor: context.trigger, pointerOffset: context.pointerOffset, close: () => closeMenu() }}>
    <button class="tool" onclick={() => open(entry)}>{#if entry.kind === 'folder'}<Folder size={16}/> Open folder{:else}<Eye size={16}/> Preview{/if}</button>
    {#if entry.kind === 'file'}
      <button class="tool" disabled={transfer} onclick={() => void download([entry.file.id])}><ArrowDownToLine size={16}/> Download file</button>
      <button class="tool" type="button" onclick={() => { sendingFile = entry.file; closeMenu(true); }}><Send size={16}/> Send file</button>
      {#if canArchive}<button class="tool" disabled={transfer || archiveTooLarge} onclick={() => void download(selectedFiles.map(file => file.id), true)}><Archive size={16}/> Export selected ZIP</button>{/if}
      {#if entry.file.rename_revision}<button class="tool" type="button" onclick={() => { renaming = entry.file; closeMenu(true); }}><Pencil size={16}/> Rename</button>{/if}
      {@const source = fileSourceLink(entry.file)}
      {#if source}<a class="tool" href={source} onclick={() => closeMenu()}><ExternalLink size={16}/> Open source</a>{/if}
    {/if}
  </div>
{/if}

{#if renaming}
  <RenameAttachmentDialog fileName={renaming.file_name} onRename={renameFile} onClose={() => renaming = null}/>
{/if}

{#if sendingFile}
  <SendRecordDialog file={{name: sendingFile.file_name, href: fileLinkHash(sendingFile.id)}} onClose={() => sendingFile = null}/>
{/if}

{#if preview}
  {@const file = preview}
  {#key file.id}
    <FilePreview fileName={file.file_name} fileReference={file.id} load={signal => loadBrowserFilePreview(file, signal)}
      onClose={() => preview = null} onDownloadOriginal={() => download([file.id], false, true)}/>
  {/key}
{/if}

<style>
  .files-workspace { container: files / inline-size; width: var(--workspace-content-width); min-width: 0; margin-inline: auto; padding: var(--page-inset, 1.8rem) 0 2.2rem; }
  h1, h2, h3, p { margin: 0; }
  .heading, .library-heading, .library-controls, .search-tools, .navigation-buttons, .breadcrumbs, .pages, .inspector header, .status-bar, .feedback { display: flex; align-items: center; gap: .55rem; min-width: 0; }
  .heading, .library-heading, .library-controls, .inspector header, .feedback { justify-content: space-between; flex-wrap: wrap; }
  .heading { gap: .8rem 1.2rem; margin-bottom: 1.1rem; }
  .heading h1 { font-size: var(--page-title, 1.65rem); letter-spacing: -.035em; line-height: 1.18; }
  .files-title { display: flex; align-items: center; gap: .65rem; min-width: 0; }
  .files-title > span { width: 2.55rem; height: 2.55rem; flex: none; display: grid; place-items: center; border-radius: var(--control-radius); color: var(--primary-text); background: color-mix(in srgb, var(--primary) 12%, var(--surface)); }
  .heading > .library-search { flex: 0 1 25rem; }
  .heading > .shortcut-toggle { display: none; }
  h2 { font-size: var(--section-title, 1.16rem); letter-spacing: -.02em; line-height: 1.25; }
  .file-workspace-layout { display: grid; grid-template-columns: minmax(0, 1fr); gap: 1rem; align-items: start; }
  .library-home { grid-template-columns: minmax(0, 1fr) minmax(13rem, 17.25rem); }
  .library-home .file-shortcuts { grid-column: 2; grid-row: 1; }
  .library-home .file-library { grid-column: 1; grid-row: 1; }
  .file-shortcuts { display: grid; gap: .85rem; min-width: 0; }
  .source-cards, .recent-section, .file-library { min-width: 0; border: 1px solid var(--line); border-radius: var(--card-radius); background: var(--surface); box-shadow: var(--workspace-shadow); }
  .source-cards, .recent-grid { display: grid; gap: .14rem; padding: .35rem; }
  .source-cards h2, .recent-section h2 { margin: 0; padding: .53rem .5rem; font-size: .97rem; }
  .recent-section h2 { padding: .78rem .85rem .24rem; }
  .source-cards button, .recent-file { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; min-width: 0; min-height: 2.65rem; gap: .55rem; padding: .36rem .45rem; border: 0; border-radius: var(--control-radius); background: transparent; color: var(--text); text-align: start; transition: background var(--motion-fast), color var(--motion-fast); }
  .source-cards button:hover, .recent-file:hover { background: var(--surface-2); color: var(--primary-text); }
  .source-cards strong { font-size: .84rem; font-weight: 640; overflow-wrap: anywhere; }
  .source-icon, .file-glyph { display: grid; flex: none; place-items: center; width: 2.25rem; height: 2.25rem; border-radius: .52rem; background: var(--surface-2); color: var(--text-2); }
  .source-icon, .recent-file .file-glyph { width: 1.85rem; height: 1.85rem; }
  .source-icon { background: color-mix(in srgb, var(--primary) 13%, var(--surface)); color: var(--primary-text); }
  .source-cards :global(.source-arrow), .recent-file :global(.recent-arrow) { flex: none; color: var(--muted); }
  .recent-file .file-text strong { font-size: .82rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .file-library { padding: .85rem; }
  .library-heading { margin-bottom: .64rem; }
  .library-heading > span { color: var(--muted); font-size: .8rem; }
  .library-controls { margin-bottom: .95rem; gap: .8rem; }
  .search-tools:has(.library-search) { flex: 0 1 23rem; }
  .search-tools > .button { flex: none; }
  .library-search { flex: 1; min-width: 0; }
  .address-row, .query-status, .listing-options { display: flex; align-items: center; gap: .6rem; min-width: 0; margin-bottom: .75rem; }
  .breadcrumbs { flex: 1; overflow: auto; scrollbar-width: thin; white-space: nowrap; }
  .breadcrumbs :global(svg) { flex: none; color: var(--muted); }
  .breadcrumbs button { display: inline-flex; flex: none; align-items: center; gap: .3rem; font-size: .82rem; padding: .3rem .35rem; }
  .breadcrumbs [aria-current] { font-weight: 650; }
  .tool, .entry, .breadcrumbs button { border: 1px solid transparent; border-radius: var(--control-radius); background: transparent; color: inherit; cursor: pointer; }
  .tool { min-height: 2rem; display: inline-flex; align-items: center; justify-content: center; gap: .35rem; padding: .3rem .43rem; text-decoration: none; font-size: .82rem; }
  .tool:hover:enabled, .tool[aria-pressed='true'], .breadcrumbs button:hover { background: var(--surface-2); color: var(--text); }
  .tool:disabled { opacity: .45; cursor: default; }
  .listing-options { padding: .45rem .6rem; border: 1px solid var(--line); border-radius: var(--card-radius); background: var(--surface); }
  .listing-options, .listing-options label, .layout-toggle { display: flex; align-items: center; flex-wrap: wrap; gap: .5rem; }
  .listing-options, .query-status, .selection-note { color: var(--muted); font-size: .83rem; overflow-wrap: anywhere; }
  .layout-toggle { gap: .05rem; padding-right: .4rem; border-right: 1px solid var(--line); }
  .file-command-slot { display: flex; align-items: center; flex: 1 1 0; min-width: 0; block-size: 2.6rem; container-type: inline-size; }
  .compact-file-type { display: none; }
  .file-command-slot > .segments { max-width: 100%; overflow-x: auto; flex-wrap: nowrap; white-space: nowrap; scrollbar-width: thin; }
  .selection-actions { display: flex; align-items: center; gap: .25rem; max-width: 100%; white-space: nowrap; overflow-x: auto; scrollbar-width: thin; }
  .selection-actions strong { margin-inline-end: .35rem; padding-inline: .5rem; color: var(--primary-text); font-size: .8rem; font-variant-numeric: tabular-nums; }
  .selection-actions > .tool { flex: none; gap: .35rem; }
  @container (max-width: 34rem) {
    .file-command-slot > .segments { display: none; }
    .compact-file-type {
      display: flex; align-items: center; gap: .65rem; min-width: 0;
      color: var(--text-2); font-size: calc(.84rem * var(--font-scale));
    }
    .compact-file-type select { min-width: 0; font: inherit; }
    .selection-actions .tool > span { display: none; }
  }
  .selection-note { margin: .5rem 0 0; }
  .browser { display: grid; grid-template-columns: minmax(0, 1fr); gap: .9rem; }
  .browser.with-inspector { grid-template-columns: minmax(0, 1fr) minmax(13rem, 16rem); }
  .listing, .files-table { min-width: 0; }
  .files-table { overflow: auto; overscroll-behavior-inline: contain; border: 1px solid var(--line); border-radius: var(--control-radius); }
  .files-table:has(.tiles) { border: 0; }
  table { width: 100%; border-collapse: separate; border-spacing: 0; font-size: .89rem; }
  th { color: var(--muted); background: var(--surface-2); text-align: left; font-size: .78rem; font-weight: 600; text-transform: none; letter-spacing: 0; }
  td, th { padding: .55rem .5rem; border: 0; vertical-align: middle; }
  td { border-bottom: 1px solid var(--line); }
  tbody tr:last-child td { border-bottom: 0; }
  tbody tr:nth-child(even) td { background: color-mix(in srgb, var(--surface-2) 45%, var(--surface)); }
  tbody tr td { transition: background-color var(--motion-fast) ease; }
  tbody tr:hover td { background: var(--surface-2); }
  tbody tr.marked td { background: color-mix(in srgb, var(--primary) 8%, var(--surface)); }
  .source-column { width: 23%; }
  .date-column { width: 15%; color: var(--muted); font-variant-numeric: tabular-nums; }
  .select-column, .menu-column { width: 2.15rem; }
  .source-name { color: var(--text-2); font-size: .82rem; overflow-wrap: anywhere; }
  .entry { display: flex; width: 100%; align-items: center; gap: .65rem; text-align: start; padding: .03rem; }
  .entry:hover strong { color: var(--primary-text); }
  .file-glyph.folder-glyph { background: color-mix(in srgb, var(--primary) 12%, var(--surface)); color: var(--primary-text); }
  .file-text { min-width: 0; display: grid; gap: .14rem; }
  .entry .file-text { flex: 1; }
  .file-text strong { white-space: normal; font-size: .88rem; font-weight: 650; line-height: 1.32; overflow-wrap: anywhere; }
  .file-text small, .tile-meta { color: var(--muted); font-size: .79rem; font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }
  .tiles { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(10.6rem, 100%), 1fr)); gap: .65rem; padding: 0; margin: 0; list-style: none; }
  .tiles li { position: relative; min-width: 0; padding: .5rem; border: 1px solid var(--line); border-radius: var(--card-radius); background: var(--surface); }
  .tiles li:hover { border-color: var(--line-strong); }
  .tiles li.marked { border-color: var(--primary); background: color-mix(in srgb, var(--primary) 8%, var(--surface)); }
  .tiles input, .tiles .more { position: absolute; top: .35rem; }
  .tiles input { left: .35rem; margin: .38rem; }
  .tiles .more { right: .35rem; }
  .entry.tile-entry { min-height: 6rem; padding: 1rem .25rem .25rem; flex-direction: column; gap: .5rem; text-align: center; }
  .tile-icon { display: grid; place-items: center; width: 2.75rem; height: 2.75rem; flex: none; border-radius: .55rem; background: var(--surface-2); color: var(--text-2); }
  .folder-tile .tile-icon { background: color-mix(in srgb, var(--primary) 12%, var(--surface)); color: var(--primary-text); }
  .tile-name { font-size: .88rem; line-height: 1.35; font-weight: 650; overflow-wrap: anywhere; }
  .tile-meta { display: block; text-align: center; }
  .status-bar { flex-wrap: wrap; justify-content: space-between; margin-top: .25rem; padding: .75rem .2rem; color: var(--muted); font-size: .82rem; }
  .pages { margin-left: auto; }
  .inspector { min-width: 0; align-self: start; padding: .7rem; border: 1px solid var(--line); border-radius: var(--card-radius); background: var(--surface-2); }
  .inspector h2, .item-identity h3 { font-size: .95rem; }
  .item-identity, .inspector-hint { padding: .85rem .2rem .45rem; overflow-wrap: anywhere; }
  .item-identity h3 { margin-top: .4rem; }
  .inspector p, dl { color: var(--muted); font-size: .84rem; line-height: 1.5; }
  dl { margin: .25rem; overflow-wrap: anywhere; }
  dt { margin-top: .55rem; }
  dd { margin: .1rem 0 0; color: var(--text); }
  .inspector-actions { display: grid; gap: .4rem; margin: .7rem .2rem .2rem; }
  .inspector-actions .button { justify-content: flex-start; white-space: normal; }
  .empty { text-align: center; padding: 2.8rem 1rem; overflow-wrap: anywhere; border: 1px solid var(--line); border-radius: var(--card-radius); background: var(--surface-2); }
  .empty h2, .empty h3, .empty p { margin-top: .45rem; }
  .empty p { color: var(--muted); }
  .empty .button { margin-top: .8rem; }
  .loading-files { display: flex; align-items: center; justify-content: center; gap: .6rem; color: var(--muted); }
  .loading-files .loader { width: 1.05rem; height: 1.05rem; flex: none; }
  .feedback { padding: .65rem .8rem; border: 1px solid var(--line); border-radius: var(--control-radius); background: var(--surface-2); margin-bottom: .7rem; overflow-wrap: anywhere; }
  .feedback.error { border-color: var(--danger); color: var(--danger); background: var(--danger-surface); }
  .context-menu {
    position: fixed; z-index: 150; display: grid; align-content: start; visibility: hidden;
    width: 12rem; overflow: auto; overscroll-behavior: contain; padding: .32rem;
    border: 1px solid var(--line); border-radius: var(--card-radius); background: var(--surface-raised);
    color: var(--text); box-shadow: var(--shadow-popover);
  }
  .context-menu .tool { justify-content: flex-start; padding-inline: .6rem; text-align: start; }
  .context-menu .tool :global(svg) { flex: none; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
  @media (max-width: 1100px) { .browser.with-inspector { grid-template-columns: minmax(0, 1fr); } }
  @container files (max-width: 52rem) {
    .library-home { grid-template-columns: minmax(0, 1fr); }
    .library-home :is(.file-shortcuts, .file-library) { grid-column: auto; grid-row: auto; }
    .source-cards { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .source-cards h2 { grid-column: 1 / -1; }
    .recent-grid { grid-auto-flow: column; grid-auto-columns: minmax(10rem, 1fr); overflow-x: auto; scrollbar-width: thin; }
  }
  @container files (max-width: 34rem) {
    .heading > .shortcut-toggle { display: inline-flex; }
    .file-shortcuts:not(.expanded) { display: none; }
  }
  @media (max-width: 660px) {
    .file-library { padding: .55rem; }
    .heading { margin-bottom: .85rem; }
    .heading > .library-search { flex: 1 1 100%; }
    .files-title > span { width: min(2.55rem, 44px); height: min(2.55rem, 44px); }
    .file-command-slot, .search-tools:has(.library-search) { flex: 1 1 100%; }
    .source-column, .date-column { display: none; }
    table { table-layout: fixed; }
    td, th { padding-inline: .22rem; }
    .entry { gap: .45rem; }
    .entry .file-glyph { width: 1.7rem; height: 1.7rem; }
  }
  @container files (max-width: 19rem) {
    .source-cards { grid-template-columns: minmax(0, 1fr); }
    .source-cards button { min-height: 2.15rem; }
  }
</style>
