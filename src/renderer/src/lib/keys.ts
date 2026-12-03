/** IME(한글 조합) 중에 들어온 키 입력인지. 조합 중 Enter 는 글자 확정이지 명령이 아니다. */
export function composing(e: KeyboardEvent): boolean {
  return e.isComposing || e.keyCode === 229;
}

/** Ctrl(맥은 ⌘ 도) */
export function mod(e: KeyboardEvent | MouseEvent): boolean {
  return e.ctrlKey || e.metaKey;
}

const CODE_KEYS: Record<string, string> = {
  Space: 'Space',
  Enter: 'Enter',
  Backquote: '`',
  Minus: '-',
  Equal: '=',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
  Insert: 'Insert',
  Delete: 'Delete',
  Home: 'Home',
  End: 'End',
  PageUp: 'PageUp',
  PageDown: 'PageDown',
};

/**
 * 키 입력을 단축키 문자열로(Electron 형식, 예: Control+Alt+N). 한글 자판이어도 물리 키(code)를 쓴다.
 * 조합 키 없이 누른 글자, 조합 키만 누른 경우는 null.
 */
export function toAccelerator(e: KeyboardEvent): string | null {
  let key: string | null = null;
  if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3);
  else if (/^Digit\d$/.test(e.code)) key = e.code.slice(5);
  else if (/^Numpad\d$/.test(e.code)) key = `num${e.code.slice(6)}`;
  else if (/^F([1-9]|1\d|2[0-4])$/.test(e.code)) key = e.code;
  else key = CODE_KEYS[e.code] ?? null;
  if (!key) return null;
  const mods: string[] = [];
  if (e.ctrlKey) mods.push('Control');
  if (e.altKey) mods.push('Alt');
  if (e.shiftKey) mods.push('Shift');
  if (e.metaKey) mods.push('Super');
  if (!mods.length && !/^F\d+$/.test(key)) return null;
  if (mods.length === 1 && mods[0] === 'Shift' && !/^F\d+$/.test(key)) return null;
  return [...mods, key].join('+');
}

export function formatAccelerator(acc: string, mac = false): string {
  if (!acc) return '';
  return acc
    .split('+')
    .map((k) => {
      if (k === 'Control' || k === 'Ctrl') return mac ? '⌃' : 'Ctrl';
      if (k === 'CommandOrControl' || k === 'CmdOrCtrl') return mac ? '⌘' : 'Ctrl';
      if (k === 'Alt' || k === 'Option') return mac ? '⌥' : 'Alt';
      if (k === 'Shift') return mac ? '⇧' : 'Shift';
      if (k === 'Super' || k === 'Meta' || k === 'Command' || k === 'Cmd') return mac ? '⌘' : 'Win';
      return k;
    })
    .join(mac ? '' : '+');
}
