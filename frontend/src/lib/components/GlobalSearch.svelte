<script lang="ts">
  import { onDestroy, onMount, tick } from 'svelte';
  import Search from '@lucide/svelte/icons/search';
  import ModuleIcon from './ModuleIcon.svelte';
  import type { GlobalSearchResult } from '../api/domain';
  import { globalSearch } from '../api/workspace';

  let { onRequestOpen = () => {} }: { onRequestOpen?: () => void } = $props();
  const id = $props.id();
  const resultList = id + '-results';

  let query = $state('');
  let results = $state<GlobalSearchResult[]>([]);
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
      if (pending === controller) results = response.results;
    } catch (reason) {
      if (pending === controller) error = reason instanceof Error ? reason.message : 'Search failed.';
    } finally {
      if (pending === controller) {
        pending = undefined;
        loading = false;
      }
    }
  }

  function choose(result: GlobalSearchResult) {
    close();
    query = '';
    location.hash = `module/${encodeURIComponent(result.module_uid)}?record=${encodeURIComponent(result.uid)}`;
  }

  async function onSearchKey(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === 'Escape' && open) {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === 'Enter' && results[selected]) {
      event.preventDefault();
      choose(results[selected]);
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      if (!open && [...query.trim()].length >= 2) {
        event.preventDefault();
        schedule(query);
      } else if (results.length) {
        event.preventDefault();
        const step = event.key === 'ArrowDown' ? 1 : -1;
        selected = selected < 0 && step < 0
          ? results.length - 1
          : (selected + step + results.length) % results.length;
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
      {:else if !results.length}
        <p role="status" class="muted">No accessible records match “{query.trim()}”.</p>
      {:else}
        <span class="sr-only" role="status">{results.length} {results.length === 1 ? 'result' : 'results'}</span>
      {/if}
      <div id={resultList} role="listbox" aria-label="Workspace search results" aria-busy={loading}>
        {#each results as result, index (result.uid)}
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
            <div><strong>{result.label}</strong><small>{result.module_name} · {result.context}</small></div>
          </button>
        {/each}
      </div>
    </div>
  {/if}
</div>
