<script lang="ts">
  import { onMount } from 'svelte';
  import Search from '@lucide/svelte/icons/search';
  import Blocks from '@lucide/svelte/icons/blocks';
  import Table2 from '@lucide/svelte/icons/table-2';
  import FileText from '@lucide/svelte/icons/file-text';
  import MessagesSquare from '@lucide/svelte/icons/messages-square';
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right';
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import MapPin from '@lucide/svelte/icons/map-pin';
  import SearchFilePreview from './SearchFilePreview.svelte';
  import X from '@lucide/svelte/icons/x';
  import ModuleIcon from './ModuleIcon.svelte';
  import { searchWorkspace } from '../api/workspace';
  import type { WorkspaceSearchFile, WorkspaceSearchResponse, WorkspaceSearchScope } from '../api/domain';
  import type { Component } from 'svelte';

  type Category = Exclude<WorkspaceSearchScope, 'all'>;
  type Hit = {
    uid: string; title: string; location: string; href: string;
    context?: string | null; moduleIcon?: string; color?: string; file?: WorkspaceSearchFile;
  };

  const categories: {id: Category; label: string; icon: Component<{size?: number}>}[] = [
    {id: 'modules', label: 'Modules', icon: Blocks},
    {id: 'records', label: 'Records', icon: Table2},
    {id: 'files', label: 'Files', icon: FileText},
    {id: 'messages', label: 'Messages', icon: MessagesSquare},
  ];

  const previewSize = 5;
  const pageSize = 20;
  let field: HTMLInputElement;
  let controller: AbortController | undefined;
  let draft = $state('');
  let query = $state('');
  let scope = $state<WorkspaceSearchScope>('all');
  let page = $state(1);
  let response = $state<WorkspaceSearchResponse>();
  let loading = $state(false);
  let error = $state('');
  let preview = $state<{file: WorkspaceSearchFile; href: string}>();

  const limit = $derived(scope === 'all' ? previewSize : pageSize);
  const groups = $derived(makeGroups(response));
  const count = $derived(groups.reduce((total, group) => total + Math.min(group.items.length, limit), 0));
  const hasNext = $derived(groups.some((group) => group.items.length > limit));
  const contentLimited = $derived(response && (!response.content_search.pdf || !response.content_search.image_ocr || !response.content_search.pdf_ocr));
  const termTooShort = $derived(query.length > 0 && [...query].length < 2);

  function recordLink(module: string, record?: string | null, attachments = false) {
    return `#module/${encodeURIComponent(module)}${record ? `?record=${encodeURIComponent(record)}${attachments ? '&attachments=1' : ''}` : ''}`;
  }

  function messageLink(channel: string, message?: string | null) {
    const params = new URLSearchParams({channel});
    if (message) params.set('message', message);
    return `#collaboration?${params}`;
  }

  function makeGroups(data: WorkspaceSearchResponse | undefined) {
    const byCategory: Record<Category, Hit[]> = {
      modules: data?.modules.map((m) => ({
        uid: m.uid, title: m.name, location: 'Module', href: recordLink(m.uid), moduleIcon: m.icon, color: m.color,
      })) ?? [],
      records: data?.results.map((r) => ({
        uid: r.uid, title: r.label, location: r.module_name, href: recordLink(r.module_uid, r.uid),
        context: r.context, moduleIcon: r.icon, color: r.color,
      })) ?? [],
      files: data?.files.map((f) => ({
        uid: f.uid, title: f.file_name, file: f,
        location: f.section ? `${f.location} / ${f.section}` : f.location,
        href: f.module_uid && f.record_uid
          ? recordLink(f.module_uid, f.record_uid, true)
          : f.drive_uid ? `#drive?item=${encodeURIComponent(f.drive_uid)}&locate=1`
          : messageLink(f.channel_uid ?? '', f.message_uid),
        context: f.context,
      })) ?? [],
      messages: data?.messages.map((m) => ({
        uid: m.uid, title: m.sender_name, location: m.channel_name,
        href: messageLink(m.channel_uid, m.uid), context: m.context,
      })) ?? [],
    };
    return categories.filter((item) => scope === 'all' || item.id === scope)
      .map((item) => ({ ...item, items: byCategory[item.id] }));
  }

  function searchLink(next: WorkspaceSearchScope, term: string, number = 1) {
    const params = new URLSearchParams();
    if (term) params.set('q', term);
    if (next !== 'all') params.set('scope', next);
    if (number > 1) params.set('page', String(number));
    return `#search${params.size ? `?${params}` : ''}`;
  }

  async function run() {
    preview = undefined;
    controller?.abort();
    controller = undefined;
    error = '';
    response = undefined;
    loading = false;
    if ([...query].length < 2) return;
    loading = true;
    const active = new AbortController();
    controller = active;
    try {
      const result = await searchWorkspace(query, scope, limit + 1, (page - 1) * pageSize, active.signal);
      if (!active.signal.aborted) response = result;
    } catch (reason) {
      if (!active.signal.aborted) error = reason instanceof Error ? reason.message : 'Search is temporarily unavailable.';
    } finally {
      if (!active.signal.aborted) loading = false;
    }
  }

  function syncHash() {
    const [route, raw] = location.hash.replace(/^#\/?/, '').split('?');
    if (route !== 'search') return;
    const params = new URLSearchParams(raw);
    const candidate = categories.find(({id}) => id === params.get('scope'));
    draft = query = (params.get('q') || '').trim().slice(0, 200);
    scope = candidate?.id ?? 'all';
    const rawPage = Number(params.get('page'));
    page = candidate && Number.isSafeInteger(rawPage) && rawPage > 1 ? Math.min(rawPage, 5001) : 1;
    void run();
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    const href = searchLink(scope, draft.trim());
    if (location.hash === href) void run();
    else location.hash = href;
  }

  function clear() {
    if (query) location.hash = searchLink(scope, '');
    draft = '';
    field?.focus();
  }

  onMount(() => {
    syncHash();
    if (!query) field?.focus();
    window.addEventListener('hashchange', syncHash);
    return () => {
      controller?.abort();
      window.removeEventListener('hashchange', syncHash);
    };
  });
</script>

<section class:landing={!query} class="search-page" aria-labelledby="workspace-search-title">
  <header>
    <h1 id="workspace-search-title">Search workspace</h1>
    {#if !query}<p>Find modules, records, files, and messages across EMX.</p>{/if}
    <form role="search" aria-label="Search workspace" onsubmit={submit}>
      <div class="search-field">
        <span aria-hidden="true"><Search size={22}/></span>
        <input id="workspace-search-input" type="search" aria-label="Search terms" placeholder="Search by name, keyword, or text inside a file" maxlength="200" autocomplete="off" bind:value={draft} bind:this={field}/>
        {#if draft}<button class="clear" type="button" onclick={clear} aria-label="Clear search"><X size={18}/></button>{/if}
      </div>
      <button class="button primary" type="submit">Search</button>
    </form>
  </header>

  {#if query}
    <nav aria-label="Search categories">
      <a class:active={scope === 'all'} aria-current={scope === 'all' ? 'page' : undefined} href={searchLink('all', query)}><Search size={16}/> All</a>
      {#each categories as category (category.id)}
        <a class:active={scope === category.id} aria-current={scope === category.id ? 'page' : undefined} href={searchLink(category.id, query)}><category.icon size={16}/> {category.label}</a>
      {/each}
    </nav>
    <div class="results" aria-busy={loading}>
      {#if loading}
        <p class="feedback" role="status">Searching for “{query}”…</p>
      {:else if error}
        <div class="feedback" role="alert"><p>{error}</p><button class="button secondary" type="button" onclick={run}>Try again</button></div>
      {:else if termTooShort}
        <p class="feedback" role="status">Enter at least two characters to search.</p>
      {:else if response}
        {#if count === 0}
          <div class="feedback empty" role="status">
            <h2>No results for “{query}”</h2>
            <p>Try a different spelling, fewer words, or a file name. Newly uploaded files can take time to become searchable by content.</p>
          </div>
        {:else}
          <p class="summary" role="status">{count}{hasNext && scope === 'all' ? '+' : ''} {count === 1 && !hasNext ? 'match' : 'matches'} shown for “{query}”</p>
        {/if}
        {#if contentLimited && (scope === 'all' || scope === 'files')}
          <p class="availability">
            {#if !response.content_search.image_ocr && !response.content_search.pdf}
              Image OCR and PDF indexing are unavailable on this server.
            {:else if !response.content_search.image_ocr || !response.content_search.pdf_ocr}
              OCR is limited on this server. Some images or scanned PDFs may only appear by file name.
            {/if}
          </p>
        {/if}
        {#each groups.filter((group) => group.items.length) as group (group.id)}
          <section class="result-group" aria-labelledby={`search-group-${group.id}`}>
            <h2 id={`search-group-${group.id}`}>{group.label}</h2>
            <ul>
              {#each group.items.slice(0, limit) as item (item.uid)}
                <li class:file-hit={!!item.file}>
                  {#snippet hitContent()}
                    <span class="hit-icon" style:--result-accent={item.color ?? 'var(--primary-text)'} aria-hidden="true">
                      {#if item.moduleIcon}<ModuleIcon name={item.moduleIcon} size={20}/>{:else}<group.icon size={20}/>{/if}
                    </span>
                    <span class="hit-details">
                      <small>{item.location}</small>
                      <strong>{item.title}</strong>
                      {#if item.context}<span class="snippet">{item.context}</span>{/if}
                    </span>
                  {/snippet}
                  {#if item.file}
                    {@const file = item.file}
                    <button class="hit file-open" type="button" aria-label={`Open ${item.title}`} onclick={() => preview = {file, href: item.href}}>
                      {@render hitContent()}
                    </button>
                    <a class="file-location" href={item.href} aria-label={`Go to location of ${item.title}`}><MapPin size={15}/> Go to location</a>
                  {:else}
                    <a class="hit" href={item.href}>
                      {@render hitContent()}
                      <span class="hit-arrow" aria-hidden="true"><ArrowUpRight size={16}/></span>
                    </a>
                  {/if}
                </li>
              {/each}
            </ul>
            {#if scope === 'all' && group.items.length > limit}
              <a class="more" href={searchLink(group.id, query)}>More {group.label.toLowerCase()} <ChevronRight size={16}/></a>
            {/if}
          </section>
        {/each}
        {#if scope !== 'all' && (page > 1 || hasNext)}
          <div class="pages" role="navigation" aria-label="Search results pages">
            {#if page > 1}<a class="button secondary" href={searchLink(scope, query, page - 1)}><ChevronLeft size={16}/> Previous</a>{/if}
            <span>Page {page}</span>
            {#if hasNext && page < 5001}<a class="button secondary" href={searchLink(scope, query, page + 1)}>Next <ChevronRight size={16}/></a>{/if}
          </div>
        {/if}
      {/if}
    </div>
  {/if}
</section>

{#if preview}<SearchFilePreview file={preview.file} locationHref={preview.href} onClose={() => preview = undefined}/>{/if}

<style>
  .search-page { width: min(100%, 58rem); margin: 0 auto; padding: clamp(1.1rem, 4vh, 2.5rem) clamp(.2rem, 2vw, 1rem) 3rem; color: var(--text); }
  .search-page.landing { padding-top: clamp(2.5rem, 15vh, 9rem); }
  header { display: grid; gap: .7rem; }
  .landing header { text-align: center; }
  h1 { margin: 0; font-size: calc(clamp(1.65rem, 3vw, 2.5rem) * var(--font-scale, 1)); line-height: 1.15; letter-spacing: -.035em; }
  p { margin: 0; }
  header p, .summary, .feedback p { color: var(--muted); }
  form { display: flex; gap: .55rem; align-items: stretch; margin-top: .35rem; }
  form > .button { min-height: 3.3rem; padding-inline: clamp(.75rem, 3vw, 1.25rem); }
  .search-field { display: flex; flex: 1; min-width: 0; gap: .65rem; align-items: center; padding: 0 .85rem; color: var(--muted); border: 1px solid var(--line); background: var(--surface); border-radius: var(--control-radius, .6rem); }
  .search-field:focus-within { border-color: var(--primary-text); box-shadow: 0 0 0 2px color-mix(in srgb, var(--primary-text) 23%, transparent); }
  .search-field > span, .clear { display: grid; place-items: center; flex: none; }
  .search-field input, .search-field input:focus { min-width: 0; width: 100%; padding: .65rem 0; border: 0; background: transparent; box-shadow: none; outline: none; font-size: calc(1rem * var(--font-scale, 1)); color: var(--text); }
  input::-webkit-search-cancel-button { appearance: none; }
  .clear { color: var(--muted); background: transparent; border: 0; padding: .3rem; cursor: pointer; }
  .clear:hover { color: var(--text); }
  nav { display: flex; gap: clamp(.15rem, 2vw, 1rem); overflow-x: auto; border-bottom: 1px solid var(--line); margin: 1.2rem 0 1rem; }
  nav a { display: inline-flex; align-items: center; gap: .4rem; flex: none; padding: .7rem .5rem; border-bottom: 2px solid transparent; color: var(--muted); }
  nav a:hover, nav a.active { color: var(--primary-text); }
  nav a.active { border-bottom-color: currentColor; font-weight: 660; }
  a { text-decoration: none; }
  .results { display: grid; gap: 1.1rem; }
  .summary, .availability { overflow-wrap: anywhere; font-size: calc(.9rem * var(--font-scale, 1)); }
  .availability { color: var(--muted); }
  .feedback { display: grid; gap: .65rem; justify-items: start; padding: .95rem 0; overflow-wrap: anywhere; }
  .empty { padding-block: 1.6rem; }
  h2 { margin: 0; font-size: calc(1rem * var(--font-scale, 1)); }
  .result-group { display: grid; gap: .45rem; }
  ul { list-style: none; margin: 0; padding: 0; border: 1px solid var(--line); border-radius: var(--control-radius, .6rem); overflow: hidden; }
  li + li { border-top: 1px solid var(--line); }
  .hit { display: grid; min-width: 0; grid-template-columns: auto minmax(0, 1fr) auto; align-items: start; gap: .8rem; padding: .85rem; color: var(--text); background: var(--surface); transition: background-color 140ms ease; }
  .file-hit { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: start; background: var(--surface); }
  .file-open { border: 0; text-align: left; cursor: pointer; grid-template-columns: auto minmax(0, 1fr); }
  .file-location { display: inline-flex; align-items: center; gap: .3rem; margin: .7rem .85rem .5rem .25rem; padding: .35rem .45rem; color: var(--primary-text); }
  .file-location:hover { text-decoration: underline; background: var(--surface-2); }
  .hit:hover, .hit:focus-visible { background: var(--surface-2); }
  .hit:focus-visible { outline-offset: -3px; }
  .hit-icon { display: grid; place-items: center; width: 2.3rem; height: 2.3rem; border-radius: .55rem; color: var(--result-accent); background: color-mix(in srgb, var(--result-accent) 10%, var(--surface)); }
  .hit-details { display: grid; gap: .13rem; min-width: 0; overflow-wrap: anywhere; }
  .hit-details small, .snippet, .hit-arrow { color: var(--muted); }
  .hit-details strong { font-size: calc(1.04rem * var(--font-scale, 1)); }
  .hit:hover strong { color: var(--primary-text); text-decoration: underline; }
  .hit-arrow { padding-top: .25rem; }
  .more, .pages, .pages a { display: inline-flex; gap: .35rem; align-items: center; }
  .more { width: fit-content; padding: .45rem .05rem; color: var(--primary-text); }
  .pages { gap: .75rem; }
  @media (max-width: 480px) {
    nav { gap: 0; }
    nav a { gap: .2rem; padding-inline: .42rem; }
    nav a :global(svg) { display: none; }
    .search-field { gap: .4rem; padding-inline: .5rem; }
    .hit { gap: .55rem; padding: .65rem; }
    .file-hit { grid-template-columns: minmax(0, 1fr); }
    .file-location { justify-self: start; margin: 0 .65rem .45rem; }
  }
  @media (prefers-reduced-motion: reduce) { .hit { transition: none; } }
</style>
