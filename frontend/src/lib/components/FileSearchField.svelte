<script lang="ts">
  import Search from '@lucide/svelte/icons/search';
  import ArrowRight from '@lucide/svelte/icons/arrow-right';

  let { value = $bindable(''), label, placeholder = 'Search files', submitLabel = 'Search', maxLength, onSearch }: {
    value?: string;
    label: string;
    placeholder?: string;
    submitLabel?: string;
    maxLength?: number;
    onSearch?: () => void;
  } = $props();
</script>

<form class="file-search" class:live-search={!onSearch} onsubmit={event => { event.preventDefault(); onSearch?.(); }}>
  <Search size={16} aria-hidden="true"/>
  <input type="search" aria-label={label} {placeholder} maxlength={maxLength} bind:value autocomplete="off"/>
  {#if onSearch}<button type="submit" aria-label={submitLabel} title={submitLabel}><ArrowRight size={16} aria-hidden="true"/></button>{/if}
</form>

<style>
  .file-search {
    display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center;
    gap: .45rem; min-width: 0; min-height: 2.4rem; margin: 0; padding-inline-start: .65rem;
    color: var(--muted); background: var(--surface); border: 1px solid var(--line-strong);
    border-radius: var(--control-radius);
  }
  .file-search:has(input:focus) { outline: 2px solid var(--primary); outline-offset: 1px; }
  .file-search.live-search { grid-template-columns: auto minmax(0, 1fr); padding-inline-end: .65rem; }
  .file-search input {
    display: block; min-width: 0; width: 100%; padding: .45rem 0; font: inherit; font-size: .86rem;
    color: var(--text); background: transparent; border: 0; border-radius: 0;
    box-shadow: none; outline: none;
  }
  .file-search input::placeholder { color: var(--muted); }
  .file-search button {
    align-self: stretch; display: grid; place-items: center; min-width: 2.3rem; padding: .4rem;
    color: var(--text-2); background: transparent; border: 0; border-inline-start: 1px solid var(--line);
    border-radius: 0 var(--control-radius) var(--control-radius) 0; cursor: pointer;
  }
  .file-search button:hover { background: var(--surface-2); }
  .file-search button:focus-visible { outline-offset: -3px; }
</style>
