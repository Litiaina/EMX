<script lang="ts">
  import type { ColumnTone } from '../../api/domain';
  import { statusTones } from '../../util/readingPreferences';

  type StatusTone = Exclude<ColumnTone, 'auto'>;
  let { value = $bindable<StatusTone | undefined>(), name, disabled = false }:
    { value?: StatusTone; name: string; disabled?: boolean } = $props();
</script>

<div class="color-picker">
  <label>Badge color
    <select aria-label={`Badge color for ${name}`} value={value || ''} {disabled}
      onchange={event => value = (event.currentTarget.value || undefined) as StatusTone | undefined}>
      <option value="">Default</option>
      {#each statusTones as tone}<option value={tone}>{tone[0].toUpperCase()+tone.slice(1)}</option>{/each}
    </select>
  </label>
  <span class="column-value column-badge" data-tone={value || 'slate'}>{name || 'Preview'}</span>
</div>

<style>
  .color-picker { display: flex; align-items: end; flex-wrap: wrap; gap: .55rem; min-width: 0; }
  label { display: grid; gap: .25rem; min-width: min(100%, 8rem); }
  select { width: 100%; }
  span { align-self: end; margin-block-end: .32rem; }
</style>
