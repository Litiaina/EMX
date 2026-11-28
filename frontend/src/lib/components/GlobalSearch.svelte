<script lang="ts">
  import { onDestroy, onMount, tick } from 'svelte';
  import Search from '@lucide/svelte/icons/search';
  import ModuleIcon from './ModuleIcon.svelte';
  import type { GlobalSearchModule, GlobalSearchResult } from '../api/domain';
  import { globalSearch } from '../api/workspace';

  let { onRequestOpen = () => {} }: { onRequestOpen?: () => void } = $props();
  const id = $props.id();
  const resultList = id + '-results';

  let query = $state('');
  type SearchOption = { key: string; moduleUid: string; recordUid?: string; icon: string; color: string; title: string; detail: string };
  let modules = $state<GlobalSearchModule[]>([]);
  let results = $state<GlobalSearchResult[]>([]);
  const options: SearchOption[] = $derived([
    ...modules.map(module => ({
      key: 'module:' + module.uid, moduleUid: module.uid, icon: module.icon, color: module.color,
      title: module.name, detail: 'Module',
    })),
    ...results.map(record => ({
      key: 'record:' + record.uid, moduleUid: record.module_uid, recordUid: record.uid,
      icon: record.icon, color: record.color, title: record.label, detail: record.module_name + ' · ' + record.context,
    })),
  ]);
  let open = $state(false);
  let loading = $state(false);
  let error = $state('');
  let selected = $state(-1);
  let input: HTMLInputElement;
  let timer: number | undefined;
  let pending: AbortController | undefined;

  function cancel() {
    clearTimeout(timer);
    pending?.abort();
    pending = undefined;
  }

  onDestroy(cancel);
  onMount(() => {
    const shortcut = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        onRequestOpen();
        window.requestAnimationFrame(() => {
          if (document.activeElement === input && !open) schedule(query);
          else input?.focus();
        });
      }
    };
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  });

  function close() {
    cancel();
    open = false;
    loading = false;
    error = '';
    modules = [];
    results = [];
    selected = -1;
  }

  function schedule(value: string) {
    close();
    const term = value.trim();
    if ([...term].length < 2) return;

    open = true;
    loading = true;
    const controller = new AbortController();
    pending = controller;
    timer = window.setTimeout(() => void search(term, controller), 280);
  }

  async function search(term: string, controller: AbortController) {
    try {
      const response = await globalSearch(term, 30, controller.signal);
      if (pending === controller) {
        modules = response.modules ?? [];
        results = response.results;
      }
    } catch (reason) {
      if (pending === controller) error = reason instanceof Error ? reason.message : 'Search failed.';
    } finally {
      if (pending === controller) {
        pending = undefined;
        loading = false;
      }
    }
  }

  function choose(result: SearchOption) {
    close();
    query = '';
    const record = result.recordUid ? `?record=${encodeURIComponent(result.recordUid)}` : '';
    location.hash = `module/${encodeURIComponent(result.moduleUid)}${record}`;
  }

  async function onSearchKey(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === 'Escape' && open) {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === 'Enter' && options[Math.max(selected, 0)]) {
      event.preventDefault();
      choose(options[Math.max(selected, 0)]);
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      if (!open && [...query.trim()].length >= 2) {
        event.preventDefault();
        schedule(query);
      } else if (options.length) {
        event.preventDefault();
        const step = event.key === 'ArrowDown' ? 1 : -1;
        selected = selected < 0 && step < 0
          ? options.length - 1
          : (selected + step + options.length) % options.length;
        await tick();
        document.getElementById(resultList + '-' + selected)?.scrollIntoView({ block: 'nearest' });
      }
    }
  }
</script>

<div class="global-search" class:open>
  <span aria-hidden="true"><Search size={15} /></span>
  <input
    bind:this={input}
    bind:value={query}
    oninput={(event) => schedule(event.currentTarget.value)}
    onfocus={() => schedule(query)}
    onblur={close}
    onkeydown={onSearchKey}
    type="search"
    role="combobox"
    aria-expanded={open}
    aria-controls={open ? resultList : undefined}
    aria-autocomplete="list"
    aria-activedescendant={selected >= 0 ? resultList + '-' + selected : undefined}
    placeholder="Search all modules…"
    aria-label="Search all modules"
    autocomplete="off"
    maxlength={200}
  />
  {#if open}
    <div class="global-search-results">
      <header><strong>Search across modules</strong></header>
      {#if loading}
        <p role="status" class="muted">Searching…</p>
      {:else if error}
        <p role="status" class="error-text">{error}</p>
      {:else if !options.length}
        <p role="status" class="muted">No modules or records match “{query.trim()}”.</p>
      {:else}
        <span class="sr-only" role="status">{options.length} {options.length === 1 ? 'result' : 'results'}</span>
      {/if}
      <div id={resultList} role="listbox" aria-label="Workspace search results" aria-busy={loading}>
        {#each options as result, index (result.key)}
          <button
            type="button"
            role="option"
            id={resultList + '-' + index}
            tabindex="-1"
            aria-selected={index === selected}
            onpointerdown={(event) => event.preventDefault()}
            onclick={() => choose(result)}
          >
            <span style:color={result.color}><ModuleIcon name={result.icon} size={16} /></span>
            <div><strong>{result.title}</strong><small>{result.detail}</small></div>
          </button>
        {/each}
      </div>
    </div>
  {/if}
</div>
