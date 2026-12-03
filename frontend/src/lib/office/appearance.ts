import { apiJson, hasAuthTokens } from '../api/client';
import type { DeploymentResponse, PreferencesResponse } from '../api/domain';
import { DEFAULT_APPEARANCE, usesProductAccent, validAccentColor, applyPrimaryAccent, applyUiFont, cornerSizes, textSize, workspaceFont } from '../util/appearance';
import { applyBrandIcon } from '../util/branding';

const KEY = 'mx_office_appearance';
interface OfficeAppearance { theme:'light'|'dark'|'system'; accent:string; fontPercent:number; fontFamily?:string; radius?:string; reducedMotion:boolean; logo:string }
function officeTheme(value: unknown): OfficeAppearance['theme'] | undefined {
  if (value === 'light' || value === 'dark' || value === 'system') return value;
}
function valid(value: unknown): OfficeAppearance | null {
  if (!value || typeof value !== 'object') return null;
  const item = value as Partial<OfficeAppearance>;
  if (!['light','dark','system'].includes(item.theme || '') || typeof item.accent !== 'string' || (item.accent && !validAccentColor(item.accent)) || typeof item.logo !== 'string' || item.logo.length > 4096 || typeof item.fontPercent !== 'number' || !Number.isFinite(item.fontPercent) || item.fontPercent < 62.5 || item.fontPercent > 200 || typeof item.reducedMotion !== 'boolean') return null;
  return item as OfficeAppearance;
}
export function rememberOfficeAppearance(): void {
  const root = document.documentElement;
  const snapshot = valid({ theme:root.dataset.theme || 'light', accent:root.style.getPropertyValue('--primary').trim(), fontPercent:parseFloat(root.style.fontSize) || 100, fontFamily:root.dataset.fontFamily, radius:Object.keys(cornerSizes).find(key=>cornerSizes[key]===root.style.getPropertyValue('--corner-radius')), reducedMotion:root.dataset.reducedMotion === 'true', logo:document.querySelector<HTMLLinkElement>('link[rel="icon"]')?.href || '' });
  try { if (snapshot) sessionStorage.setItem(KEY, JSON.stringify(snapshot)); } catch { /* Storage restrictions must never stop opening a file. */ }
}
function apply(snapshot: OfficeAppearance): void {
  const root = document.documentElement;
  root.dataset.theme = snapshot.theme; root.dataset.reducedMotion = String(snapshot.reducedMotion);
  root.style.fontSize = `${snapshot.fontPercent}%`;
  applyPrimaryAccent(snapshot.accent, !snapshot.accent);
  applyUiFont(snapshot.fontFamily);
  root.style.setProperty('--corner-radius', cornerSizes[snapshot.radius || ''] || cornerSizes.subtle);
  applyBrandIcon(snapshot.logo);
}
export function initializeOfficeAppearance(launchTheme: string | null = null): void {
  const inheritedTheme = officeTheme(launchTheme);
  let cached:OfficeAppearance|null = null;
  try { cached = valid(JSON.parse(sessionStorage.getItem(KEY) || 'null')); } catch { /* Invalid or unavailable cache: use product defaults. */ }
  let legacyTheme: OfficeAppearance['theme'] | undefined;
  try { legacyTheme = officeTheme(sessionStorage.getItem('mx_office_theme')); } catch { /* Optional legacy hint. */ }
  const theme = inheritedTheme ?? cached?.theme ?? legacyTheme ?? 'light';
  apply({ accent:'',fontPercent:100,reducedMotion:false,logo:'', ...cached, theme });
  // Refresh independently of document loading. Offline/cached editors must not
  // wait for these requests or lose their appearance when the LAN is down.
  void Promise.allSettled([
    apiJson<DeploymentResponse>('/mx/v1/deployment/config', {maxAttempts:1,timeoutMs:5000}, false),
    hasAuthTokens() ? apiJson<PreferencesResponse>('/mx/v1/account/preferences', {maxAttempts:1,timeoutMs:5000}) : Promise.resolve(null)
  ]).then(([deploymentResult, preferencesResult]) => {
    const deployment = deploymentResult.status === 'fulfilled' ? deploymentResult.value.config : null;
    const preferences = preferencesResult.status === 'fulfilled' ? preferencesResult.value?.preferences : null;
    if (!deployment && !preferences) return;
    const appearance = deployment?.appearance || DEFAULT_APPEARANCE;
    const accent = validAccentColor(preferences?.accent_color) ? preferences.accent_color : appearance.primary_color;
    const preferredTheme=preferences?.theme || (deployment?appearance.default_theme:cached?.theme) || 'light';
    const snapshot:OfficeAppearance = {
      theme:preferredTheme==='dark'||preferredTheme==='system'?preferredTheme:'light',
      accent:usesProductAccent(appearance.preset, appearance.primary_color, preferences?.accent_color) ? '' : accent,
      fontPercent:textSize(preferences?.font_size_px ?? (preferences?.font_scale_percent == null ? appearance.font_size_px : 16*preferences.font_scale_percent/100))/16*100,
      fontFamily:workspaceFont(preferences?.font_family || appearance.font_family).value,
      radius:preferences?.radius || appearance.radius,
      reducedMotion:preferences?.reduced_motion ?? cached?.reducedMotion ?? false,
      logo:deployment?.branding.logo_url ?? cached?.logo ?? ''
    };
    // If one service failed, preserve the known effective personal appearance.
    if (!preferences && cached) { snapshot.theme=cached.theme;snapshot.accent=cached.accent;snapshot.fontPercent=cached.fontPercent;snapshot.fontFamily=cached.fontFamily;snapshot.radius=cached.radius; }
    if (!deployment && !validAccentColor(preferences?.accent_color) && cached) snapshot.accent=cached.accent;
    if (!deployment && cached && preferences) {
      if (!preferences.theme) snapshot.theme=cached.theme;
      if (!preferences.font_family) snapshot.fontFamily=cached.fontFamily;
      if (!preferences.radius) snapshot.radius=cached.radius;
      if (preferences.font_size_px == null && preferences.font_scale_percent == null) snapshot.fontPercent=cached.fontPercent;
    }
    // A theme chosen in the workspace can be newer than the saved preferences.
    // Keep the launch theme even when the asynchronous preferences arrive.
    if (inheritedTheme) snapshot.theme = inheritedTheme;
    apply(snapshot);
    try { sessionStorage.setItem(KEY,JSON.stringify(snapshot)); } catch { /* Non-fatal. */ }
  });
}
