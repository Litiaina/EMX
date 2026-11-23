export interface AppearanceScale {
  interfaceRatio: number;
  fontRatio: number;
}

// Default Origin palette. Deployment and personal branding can override it.
export const DEFAULT_APPEARANCE = {
  preset: 'origin', primary_color: '#39458e', sidebar_color: '#242a40',
  radius: 'subtle', density: 'normal', default_theme: 'light', content_width: 'wide',
  font_family: 'system', font_size_px: 16
};
export const APPEARANCE_PRESETS: Record<string, [string, string]> = {
  origin: [DEFAULT_APPEARANCE.primary_color, DEFAULT_APPEARANCE.sidebar_color],
  blue: ['#1d4ed8', '#0f172a'],
  emerald: ['#047857', '#064e3b'], violet: ['#6d28d9', '#2e1065'],
  amber: ['#b45309', '#451a03'], rose: ['#be123c', '#4c0519'], slate: ['#475569', '#0f172a'],
  teal: ['#0f766e', '#183933'], ocean: ['#036989', '#173445'], copper: ['#98532e', '#3b2821'],
  berry: ['#8b3a77', '#392338'], olive: ['#52641f', '#2e3422'], crimson: ['#b42318', '#452726']
};

export const appearancePalettes = Object.entries(APPEARANCE_PRESETS).map(([key, [accent, sidebar]]) => ({
  key, accent, sidebar, label: key === 'origin' ? 'Origin' : key[0].toUpperCase() + key.slice(1)
}));

export const workspaceFonts = [
  {value:'system',label:'System sans',stack:'Inter, ui-sans-serif, system-ui, sans-serif'},
  {value:'humanist',label:'Humanist sans',stack:'"Segoe UI", "Trebuchet MS", Arial, sans-serif'},
  {value:'verdana',label:'Verdana · wide letters',stack:'Verdana, Tahoma, sans-serif'},
  {value:'serif',label:'Georgia · serif',stack:'Georgia, Cambria, "Times New Roman", serif'},
  {value:'mono',label:'Monospace',stack:'ui-monospace, Consolas, "Liberation Mono", monospace'}
] as const;

export const cornerSizes: Readonly<Record<string,string>> = {
  square:'3px', subtle:'7px', rounded:'12px', soft:'18px'
};

export function workspaceFont(value?: string | null) {
  return workspaceFonts.find(font => font.value === value) ?? workspaceFonts[0];
}

export function textSize(value?: number | null) {
  return Math.min(32, Math.max(10, Number(value) || DEFAULT_APPEARANCE.font_size_px));
}

export function applyUiFont(value?: string | null) {
  const font = workspaceFont(value);
  document.documentElement.dataset.fontFamily = font.value;
  document.documentElement.style.setProperty('--workspace-font', font.stack);
}

export function appearanceScale(interfacePercent: number, fontPercent: number): AppearanceScale {
  const interfaceRatio = Math.min(1.6, Math.max(.85, Number(interfacePercent) / 100 || 1));
  const fontRatio = Math.min(2, Math.max(.625, Number(fontPercent) / 100 || 1));

  return {
    interfaceRatio,
    fontRatio
  };
}

export function validAccentColor(value: string | null | undefined): value is string {
  return typeof value === 'string' && /^#[0-9a-f]{6}$/i.test(value);
}

// Let the default product palette adapt to light/dark. Explicit organization or
// personal accents remain explicit; switching themes must never overwrite them.
export function applyPrimaryAccent(color: string, useThemeDefault: boolean) {
  const root = document.documentElement;
  if (useThemeDefault) {
    root.style.removeProperty('--primary');
    root.style.removeProperty('--on-primary');
  } else {
    root.style.setProperty('--primary', color);
    root.style.setProperty('--on-primary', primaryForeground(color));
  }
}

export function usesProductAccent(preset: string, color: string, personal?: string | null) {
  return !validAccentColor(personal) && preset === DEFAULT_APPEARANCE.preset && color.toLowerCase() === DEFAULT_APPEARANCE.primary_color;
}

export function primaryForeground(color: string): '#ffffff' | '#0f172a' {
  if (!validAccentColor(color)) return '#ffffff';
  const channels = [1, 3, 5].map((index) => Number.parseInt(color.slice(index, index + 2), 16) / 255);
  const luminance = channels
    .map((channel) => channel <= .04045 ? channel / 12.92 : ((channel + .055) / 1.055) ** 2.4)
    .reduce((sum, channel, index) => sum + channel * [.2126, .7152, .0722][index], 0);
  const whiteContrast = 1.05 / (luminance + .05);
  const darkLuminance = .008;
  const darkContrast = (luminance + .05) / (darkLuminance + .05);
  return darkContrast > whiteContrast ? '#0f172a' : '#ffffff';
}
