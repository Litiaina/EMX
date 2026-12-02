<script lang="ts">
  import AccentPicker from './AccentPicker.svelte';
  import { cornerSizes, textSize, workspaceFont, workspaceFonts } from '../util/appearance';
  import X from '@lucide/svelte/icons/x';
  import { focusDialog } from '../util/focusDialog';
  import type { DeploymentConfig } from '../api/domain';

  let {
    deployment,
    error,
    busy,
    loading,
    ready,
    onRetry,
    theme = $bindable(),
    accentColor = $bindable(),
    density = $bindable(),
    contentWidth = $bindable(),
    autoScale = $bindable(),
    scale = $bindable(),
    fontScale = $bindable(),
    fontFamily = $bindable(),
    radius = $bindable(),
    reducedMotion = $bindable(),
    autoRefresh = $bindable(),
    recommendedScale,
    onClose,
    onThemeChange,
    onAppearanceChange,
    onScaleChange,
    onSave
  }: {
    deployment: DeploymentConfig;
    error: string;
    busy: boolean;
    loading: boolean;
    ready: boolean;
    onRetry: () => Promise<void>;
    theme: string;
    accentColor: string;
    density: string;
    contentWidth: string;
    autoScale: boolean;
    scale: number;
    fontScale: number | null;
    fontFamily: string;
    radius: string;
    reducedMotion: boolean;
    autoRefresh: number;
    recommendedScale: () => number;
    onClose: () => void;
    onThemeChange: (theme: string) => void;
    onAppearanceChange: () => void;
    onScaleChange: () => void;
    onSave: () => Promise<void>;
  } = $props();

  const effectiveFont = $derived(workspaceFont(fontFamily || deployment.appearance.font_family));
  const effectiveSize = $derived(textSize(fontScale ?? deployment.appearance.font_size_px));
</script>

<svelte:window onkeydown={event => {
  if (event.key === 'Escape' && !event.defaultPrevented && !busy) {
    event.preventDefault();
    onClose();
  }
}}/>

<div class="overlay display-overlay" role="presentation" onclick={event => {
  if (event.currentTarget === event.target && !busy) onClose();
}}>
  <div class="dialog settings-dialog" role="dialog" aria-modal="true" aria-labelledby="display-settings-title" tabindex="-1" use:focusDialog>
    <header class="dialog-head">
      <div>
        <h2 id="display-settings-title">Display and refresh</h2>
      </div>
      <button class="icon-button" type="button" aria-label="Close" disabled={busy} onclick={onClose}><X size={19} /></button>
    </header>

    {#if error}<div class="notice error settings-error" role="alert">{error}</div>{/if}
    {#if loading}
      <p class="settings-feedback" role="status">Loading your preferences…</p>
    {:else if !ready}
      <div class="settings-feedback"><button class="button" type="button" onclick={() => void onRetry()}>Retry loading preferences</button></div>
    {:else}
      <form class="display-form" aria-busy={busy} onsubmit={event => { event.preventDefault(); void onSave(); }}>
        <div class="display-fields" inert={busy}>
          <section class="display-section" aria-labelledby="display-appearance">
            <h3 id="display-appearance">Appearance</h3>
            <div class="display-pair">
              <label>Theme<select bind:value={theme} onchange={() => onThemeChange(theme)}>
                <option value="">Workspace default</option><option value="light">Light</option><option value="dark">Dark</option><option value="system">Use system setting</option>
              </select></label>
              <label>Corner style<select bind:value={radius}><option value="">Workspace default</option>
                {#each Object.keys(cornerSizes) as shape}<option value={shape}>{shape[0].toUpperCase()+shape.slice(1)}</option>{/each}
              </select></label>
              <label>Density<select bind:value={density} onchange={onAppearanceChange}><option value="">Workspace default</option><option value="compact">Compact</option><option value="normal">Normal</option><option value="comfortable">Comfortable</option></select></label>
              <label>Content width<select bind:value={contentWidth} onchange={onAppearanceChange}><option value="">Workspace default</option><option value="standard">Standard</option><option value="wide">Wide</option><option value="full">Full width</option></select></label>
            </div>
            <fieldset class="personal-accent">
              <legend>Accent color</legend>
              <AccentPicker bind:value={accentColor} fallback={deployment.appearance.primary_color} inherit />
            </fieldset>

            <h3>Motion and refresh</h3>
            <label class="checkbox"><input type="checkbox" bind:checked={reducedMotion} onchange={onAppearanceChange} /> Reduce animation and motion</label>
            <label>Automatic data refresh<select bind:value={autoRefresh}><option value={0}>Live updates only</option><option value={30}>Every 30 seconds</option><option value={60}>Every minute</option><option value={300}>Every 5 minutes</option><option value={900}>Every 15 minutes</option></select></label>
          </section>

          <section class="display-section" aria-labelledby="display-reading">
            <h3 id="display-reading">Text and interface size</h3>
            <label>Interface font<select bind:value={fontFamily}><option value="">Workspace default</option>{#each workspaceFonts as font}<option value={font.value}>{font.label}</option>{/each}</select></label>
            <div class="text-size-presets" role="group" aria-label="Text size presets">
              <button class="button" type="button" aria-pressed={fontScale == null} onclick={() => { fontScale = null; onScaleChange(); }}>Use administrator text size</button>
              {#each [[16,'Standard'],[20,'Large'],[24,'Extra large'],[32,'200%']] as [size,name]}
                <button class="button" type="button" aria-pressed={fontScale === size} onclick={() => { fontScale = Number(size); onScaleChange(); }}>{name}</button>
              {/each}
            </div>
            <label>Base text size<input class="font-size-input" type="number" min="10" max="32" step="1" value={fontScale ?? ''} placeholder={`Administrator · ${effectiveSize}px`} oninput={event => { fontScale = event.currentTarget.valueAsNumber || null; onScaleChange(); }} /><small>Choose 10–32 px. Leave blank to inherit the workspace size.</small></label>
            <div class="text-size-preview" style:font-family={effectiveFont.stack}><strong>Text preview</strong><span>Name · Request · Status</span></div>
            <label class="checkbox"><input type="checkbox" bind:checked={autoScale} onchange={onScaleChange} /> Automatically fit the interface to this screen</label>
            <label>Interface size: {autoScale ? `${recommendedScale()}% recommended` : `${scale}%`}<input type="range" min="85" max="160" step="5" bind:value={scale} disabled={autoScale} oninput={onScaleChange} /><small>Adjusts the spacing and size of controls.</small></label>
          </section>
        </div>
        <footer class="dialog-actions">
          <button class="button" type="button" disabled={busy} onclick={onClose}>Cancel</button>
          <button class="button primary" type="submit" aria-label={busy ? undefined : 'Save preferences'} disabled={busy}>{busy ? 'Saving…' : 'Save'}</button>
        </footer>
      </form>
    {/if}
  </div>
</div>

<style>
  .display-overlay { --display-inset: clamp(12px, 3vw, 18px); padding: var(--display-inset); }
  .settings-dialog {
    container: display-settings / inline-size;
    display: flex;
    flex-direction: column;
    width: min(100%, 52rem);
    min-width: 0;
    max-height: calc(100dvh - 2 * var(--display-inset));
    padding: 0;
    overflow: hidden;
  }
  .settings-dialog > .dialog-head {
    flex: none;
    align-items: center;
    gap: .45rem;
    padding: var(--display-inset);
    border-bottom: 1px solid var(--line);
  }
  .settings-dialog h2 { margin: 0; font-size: 1.12rem; line-height: 1.2; }
  .settings-dialog .dialog-head > button { flex: none; }
  .settings-error { margin: .75rem 1.1rem 0; overflow-wrap: anywhere; }
  .settings-feedback { margin: 0; padding: 1rem 1.1rem; }
  .display-form { display: flex; flex-direction: column; min-height: 0; }
  .display-fields { display: grid; gap: 1rem; min-height: 0; padding: var(--display-inset); overflow-y: auto; overscroll-behavior: contain; }
  .display-section { display: grid; align-content: start; gap: .85rem; min-width: 0; }
  .display-section + .display-section { border-top: 1px solid var(--line); padding-top: 1rem; }
  .display-section h3 { margin: 0; color: var(--text); font-size: .92rem; }
  .display-section h3:not(:first-child) { margin-top: .25rem; }
  .display-section label, .display-section select { min-width: 0; }
  .display-section select { width: 100%; }
  .display-pair { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 10.5rem), 1fr)); gap: .7rem; }
  .personal-accent { min-width: 0; margin: 0; padding: .7rem; }
  .personal-accent legend { padding-inline: .25rem; font-size: .78rem; font-weight: 650; }
  .text-size-presets { display: flex; flex-wrap: wrap; gap: .4rem; }
  .text-size-presets [aria-pressed='true'] { border-color: var(--primary); color: var(--primary-text); background: color-mix(in srgb, var(--primary) 9%, var(--surface)); }
  .text-size-preview { display: grid; gap: .2rem; min-width: 0; padding: .65rem .7rem; border-radius: var(--control-radius); background: var(--surface-2); overflow-wrap: anywhere; }
  .text-size-preview strong { font-size: 1rem; }
  .text-size-preview span { color: var(--muted); font-size: .85rem; }
  .display-fields input[type="range"] { width: 100%; min-height: 1.55rem; padding: 0; border: 0; background: transparent; }
  .display-section .checkbox { display: flex; align-items: start; gap: .55rem; line-height: 1.45; }
  .display-section .checkbox input { flex: none; margin-top: .15em; }
  .settings-dialog .dialog-actions {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    justify-content: end;
    gap: .5rem;
    padding: var(--display-inset);
    border-top: 1px solid var(--line);
    background: var(--surface);
  }
  @container display-settings (min-width: 40rem) {
    .display-fields { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 1.25rem; }
    .display-section + .display-section { border-top: 0; border-inline-start: 1px solid var(--line); padding: 0 0 0 1.25rem; }
  }
  @media (max-width: 36em) {
    .settings-dialog .dialog-actions { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .settings-dialog .dialog-actions button { padding-inline: .35rem; }
  }
</style>
