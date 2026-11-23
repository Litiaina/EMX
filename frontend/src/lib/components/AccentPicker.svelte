<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import { appearancePalettes, primaryForeground } from '../util/appearance';

  let { value = $bindable(''), fallback = '#39458e', inherit = false, label = 'Accent color' }:
    { value?: string; fallback?: string; inherit?: boolean; label?: string } = $props();
  const chosen = $derived(appearancePalettes.find(palette => palette.accent === value));
</script>

<div class="accent-picker" role="group" aria-label={label}>
  <div class="swatches">
    {#if inherit}
      <button class="inherit" type="button" onclick={() => value = ''} aria-pressed={!value}>Use administrator default</button>
    {/if}
    {#each appearancePalettes as palette (palette.key)}
      <button type="button" aria-label={`Use ${palette.label.toLowerCase()} color`}
        title={`${palette.label} · ${palette.accent}`} aria-pressed={value === palette.accent}
        style:--swatch={palette.accent} style:--swatch-text={primaryForeground(palette.accent)}
        onclick={() => value = palette.accent}>
        {#if value === palette.accent}<Check size={15} />{/if}
      </button>
    {/each}
  </div>
  <label class="custom"><input type="color" aria-label={`Custom ${label.toLowerCase()}`} value={value || fallback}
    oninput={event => value = event.currentTarget.value} /> Custom color</label>
  <small>{value ? `${chosen?.label || 'Custom'} · ${value}` : `Administrator default · ${fallback}`}</small>
</div>

<style>
  .accent-picker { display: grid; gap: .5rem; min-width: 0; }
  .swatches { display: flex; flex-wrap: wrap; align-items: center; gap: .4rem; }
  button { display: inline-grid; place-items: center; width: 1.9rem; height: 1.9rem; border: 1px solid var(--line-strong); border-radius: .42rem; color: var(--swatch-text); background: var(--swatch); }
  button[aria-pressed='true'] { outline: 2px solid var(--primary-text); outline-offset: 2px; }
  .inherit { width: auto; height: auto; min-height: 1.9rem; padding: .2rem .5rem; font-size: .8rem; color: var(--text); background: var(--surface-2); }
  .custom { display: flex; align-items: center; gap: .5rem; }
  input[type='color'] { width: 2.25rem; min-height: 1.85rem; padding: .13rem; }
  small { color: var(--muted); }
</style>
