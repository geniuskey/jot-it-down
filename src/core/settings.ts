import type { Settings, SettingsPatch } from '../shared/types.ts';
import { RpcError } from './errors.ts';

export const DEFAULT_SETTINGS: Settings = {
  shortcuts: { capture: 'Control+Alt+N', search: 'Control+Alt+F' },
  launchAtLogin: false,
  ai: { enabled: false, baseUrl: 'http://localhost:11434', chatModel: '', embedModel: '' },
};

export function mergeSettings(stored: unknown): Settings {
  const s = (stored && typeof stored === 'object' ? stored : {}) as Partial<Settings>;
  return {
    shortcuts: { ...DEFAULT_SETTINGS.shortcuts, ...(s.shortcuts ?? {}) },
    launchAtLogin: typeof s.launchAtLogin === 'boolean' ? s.launchAtLogin : DEFAULT_SETTINGS.launchAtLogin,
    ai: { ...DEFAULT_SETTINGS.ai, ...(s.ai ?? {}) },
  };
}

/** "mac-studio:11434" 처럼 적어도 http:// 를 붙이고 끝 / 를 뗀다. */
export function normalizeBaseUrl(raw: string): string {
  let s = raw.trim();
  if (!s) return DEFAULT_SETTINGS.ai.baseUrl;
  if (!/^https?:\/\//i.test(s)) s = `http://${s}`;
  let url: URL;
  try {
    url = new URL(s);
  } catch {
    throw new RpcError('INVALID', `Ollama 주소를 읽을 수 없습니다: ${raw}`);
  }
  return url.toString().replace(/\/+$/, '');
}

const ACCELERATOR = /^(?:(?:Command|Cmd|Control|Ctrl|CommandOrControl|CmdOrCtrl|Alt|Option|AltGr|Shift|Super|Meta)\+)+[^+\s]+$|^F(?:[1-9]|1\d|2[0-4])$/;

export function applyPatch(current: Settings, patch: SettingsPatch): Settings {
  const next: Settings = {
    shortcuts: { ...current.shortcuts, ...(patch.shortcuts ?? {}) },
    launchAtLogin: patch.launchAtLogin ?? current.launchAtLogin,
    ai: { ...current.ai, ...(patch.ai ?? {}) },
  };
  for (const key of ['capture', 'search'] as const) {
    const acc = String(next.shortcuts[key] ?? '').trim();
    if (!ACCELERATOR.test(acc)) throw new RpcError('INVALID', `단축키 형식이 올바르지 않습니다: ${acc || '(비어 있음)'}`);
    next.shortcuts[key] = acc;
  }
  if (next.shortcuts.capture.toLowerCase() === next.shortcuts.search.toLowerCase()) {
    throw new RpcError('INVALID', '새 메모와 검색에 같은 단축키를 쓸 수 없습니다.');
  }
  next.ai.enabled = Boolean(next.ai.enabled);
  next.ai.baseUrl = normalizeBaseUrl(String(next.ai.baseUrl ?? ''));
  next.ai.chatModel = String(next.ai.chatModel ?? '').trim();
  next.ai.embedModel = String(next.ai.embedModel ?? '').trim();
  next.launchAtLogin = Boolean(next.launchAtLogin);
  return next;
}
