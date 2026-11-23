<script lang="ts">
  import ModuleIcon from '../ModuleIcon.svelte';
  import AccentPicker from '../AccentPicker.svelte';
  import { MODULE_ICON_OPTIONS } from '../../util/moduleIcons';

  let { icon = $bindable('file-text'), color = $bindable('#3768a6'), moduleName }:
    { icon?: string; color?: string; moduleName: string } = $props();
  const group = $props.id();
  const selected = $derived(MODULE_ICON_OPTIONS.find(item => item.value === icon));
</script>

<section class="module-look" aria-label="Module appearance">
  <div class="module-sample" style:--icon-color={color}>
    <span class="sample-icon"><ModuleIcon name={icon} size={22} /></span>
    <div><strong>{moduleName.trim() || 'New module'}</strong><small>Navigation preview · {selected?.label || 'Document'}</small></div>
  </div>
  <fieldset>
    <legend>Navigation icon</legend>
    <div class="icons">
      {#each MODULE_ICON_OPTIONS as option (option.value)}
        <label title={option.label}>
          <input class="sr-only" type="radio" name={group} value={option.value} bind:group={icon} />
          <span class="icon" aria-hidden="true"><ModuleIcon name={option.value} size={21} /></span>
          <span>{option.label}</span>
        </label>
      {/each}
    </div>
  </fieldset>
  <fieldset><legend>Module color</legend><AccentPicker bind:value={color} label="Module color" /></fieldset>
</section>

<style>
  .module-look { min-width: 0; display: grid; gap: .75rem; }
  .module-sample { display: flex; align-items: center; gap: .65rem; padding: .65rem .8rem; background: var(--surface-2); border: 1px solid var(--line); border-radius: var(--card-radius); overflow-wrap: anywhere; }
  .sample-icon { display: grid; place-items: center; flex: none; width: 2.4rem; height: 2.4rem; color: color-mix(in srgb, var(--icon-color) 67%, var(--text)); background: color-mix(in srgb, var(--icon-color) 15%, var(--surface)); border-radius: var(--control-radius); }
  small { display: block; color: var(--muted); }
  fieldset { min-width: 0; padding: .55rem .7rem .7rem; margin: 0; border: 1px solid var(--line); border-radius: var(--control-radius); }
  legend { color: var(--text-2); font-size: .82rem; font-weight: 650; }
  .icons { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 5rem), 1fr)); gap: .3rem; }
  .icons label { position: relative; display: grid; align-content: center; justify-items: center; gap: .22rem; padding: .38rem .2rem; min-height: 3rem; background: var(--surface); border: 1px solid var(--line); border-radius: var(--control-radius); cursor: pointer; text-align: center; font-size: .68rem; overflow-wrap: anywhere; }
  .icons label:hover { background: var(--surface-2); }
  .icons label:has(:checked) { border-color: var(--primary); color: var(--primary-text); background: color-mix(in srgb, var(--primary) 10%, var(--surface)); }
  .icons label:has(:focus-visible) { outline: 2px solid var(--primary); outline-offset: 2px; }
</style>
