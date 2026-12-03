// 메인 프로세스(core)와 화면(renderer)이 함께 쓰는 타입.

export type TitleSource = 'ai' | 'user' | null;
export type TagSource = 'ai' | 'user';

/** 메모별 AI 처리 상태. off = AI 꺼짐. */
export type MemoAiState = 'off' | 'pending' | 'running' | 'done' | 'failed';

/** 스티커 메모 색(Windows 스티커 메모와 같은 일곱 가지). */
export type StickyColor = 'yellow' | 'green' | 'pink' | 'purple' | 'blue' | 'gray' | 'charcoal';

/** 메모가 스티커 메모이면 붙는 정보. */
export interface StickyRef {
  color: StickyColor;
  /** 바탕화면에 떠 있는지(닫아도 색과 자리는 남는다). */
  open: boolean;
  onTop: boolean;
}

/** 스티커 창 상태. x, y 는 화면 물리 좌표, w, h 는 논리 크기. 없으면 앱이 정한다. */
export interface Sticky {
  memoId: number;
  color: StickyColor;
  open: boolean;
  onTop: boolean;
  x: number | null;
  y: number | null;
  w: number | null;
  h: number | null;
  title: string;
}

export interface TagRef {
  id: number;
  name: string;
  source: TagSource;
}

export interface MemoSummary {
  id: number;
  /** AI가 붙였거나 사용자가 직접 적은 제목. 없으면 null(화면은 첫 줄을 쓴다). */
  title: string | null;
  titleSource: TitleSource;
  /** 본문 앞부분(공백 정리). */
  preview: string;
  createdAt: number;
  updatedAt: number;
  tags: TagRef[];
  ai: MemoAiState;
  relatedCount: number;
  sticky: StickyRef | null;
}

export interface Memo extends MemoSummary {
  body: string;
  revision: number;
}

export interface RelatedMemo {
  id: number;
  title: string | null;
  preview: string;
  reason: string;
  createdAt: number;
}

export interface MemoDetail {
  memo: Memo;
  related: RelatedMemo[];
  aiError: string | null;
}

/** 검색 결과 조각. h = 일치 부분, br = 줄바꿈 표시. */
export interface Segment {
  t: string;
  h?: boolean;
  br?: boolean;
}

export interface SearchHit {
  id: number;
  title: string | null;
  firstLine: string;
  segments: Segment[];
  matchCount: number;
  createdAt: number;
  updatedAt: number;
  tags: TagRef[];
}

export interface Draft {
  id: string;
  body: string;
  createdAt: number;
  updatedAt: number;
}

export interface TagInfo {
  id: number;
  name: string;
  count: number;
}

export interface AiSettings {
  enabled: boolean;
  baseUrl: string;
  chatModel: string;
  /** 비우면 임베딩 없이 글자 겹침으로만 후보를 고른다. */
  embedModel: string;
}

export interface Settings {
  shortcuts: { capture: string; search: string };
  launchAtLogin: boolean;
  ai: AiSettings;
}

export type SettingsPatch = {
  shortcuts?: Partial<Settings['shortcuts']>;
  launchAtLogin?: boolean;
  ai?: Partial<AiSettings>;
};

export type AiConnState = 'off' | 'idle' | 'working' | 'offline' | 'needs-setup';

export interface AiStatus {
  enabled: boolean;
  state: AiConnState;
  pending: number;
  failed: number;
  running: number | null;
  lastError: string | null;
  lastErrorAt: number | null;
  nextRetryAt: number | null;
}

export interface OllamaModel {
  name: string;
  sizeGb: number;
  embedding: boolean;
}

export interface AiTestResult {
  ok: boolean;
  version?: string;
  models: OllamaModel[];
  error?: string;
}

export interface AppInfo {
  version: string;
  dataDir: string;
  dbPath: string;
  memoCount: number;
}

export interface ExportResult {
  path: string;
  count: number;
}

export type CoreEvent =
  | { type: 'memos-changed'; ids?: number[] }
  | { type: 'drafts-changed' }
  | { type: 'ai-status'; status: AiStatus }
  | { type: 'memo-ai-updated'; id: number }
  | { type: 'settings-changed'; settings: Settings };

/** core.dispatch 로 부를 수 있는 메서드와 인자·반환 타입. */
export interface RpcMethods {
  'memo.create': { args: { body: string; draftId?: string | null }; result: Memo };
  'memo.get': { args: { id: number }; result: MemoDetail | null };
  'memo.update': { args: { id: number; body: string }; result: Memo };
  'memo.delete': { args: { id: number }; result: null };
  'memo.restore': { args: { id: number }; result: null };
  'memo.list': {
    args: { tagId?: number | null; sticky?: boolean; limit?: number; offset?: number };
    result: { items: MemoSummary[]; total: number };
  };
  'memo.setTitle': { args: { id: number; title: string | null }; result: Memo };
  'memo.addTag': { args: { id: number; name: string }; result: Memo };
  'memo.removeTag': { args: { id: number; tagId: number }; result: Memo };
  'memo.hideRelated': { args: { id: number; relatedId: number }; result: null };
  search: { args: { query: string; limit?: number; tagId?: number | null; sticky?: boolean }; result: SearchHit[] };
  'tag.list': { args: Record<string, never>; result: TagInfo[] };
  'sticky.create': {
    args: { body: string; color?: StickyColor; onTop?: boolean; x?: number; y?: number; w?: number; h?: number };
    result: Memo;
  };
  'sticky.open': { args: { memoId: number; color?: StickyColor }; result: Sticky };
  'sticky.update': {
    args: { memoId: number; color?: StickyColor; open?: boolean; onTop?: boolean; x?: number; y?: number; w?: number; h?: number };
    result: Sticky;
  };
  'sticky.remove': { args: { memoId: number }; result: null };
  'sticky.get': { args: { memoId: number }; result: Sticky | null };
  'sticky.list': { args: { open?: boolean }; result: Sticky[] };
  'draft.save': { args: { id: string; body: string }; result: Draft | null };
  'draft.get': { args: { id: string }; result: Draft | null };
  'draft.list': { args: Record<string, never>; result: Draft[] };
  'draft.delete': { args: { id: string }; result: null };
  'settings.get': { args: Record<string, never>; result: Settings };
  'settings.update': { args: SettingsPatch; result: Settings };
  'ai.status': { args: Record<string, never>; result: AiStatus };
  'ai.test': { args: { baseUrl: string }; result: AiTestResult };
  'ai.retry': { args: { id?: number }; result: AiStatus };
  'ai.reanalyzeAll': { args: Record<string, never>; result: AiStatus };
  'export.markdown': { args: { mode: 'single' | 'folder'; path: string }; result: ExportResult };
  'app.info': { args: Record<string, never>; result: AppInfo };
}

export type RpcMethod = keyof RpcMethods;
export type RpcArgs<M extends RpcMethod> = RpcMethods[M]['args'];
export type RpcResult<M extends RpcMethod> = RpcMethods[M]['result'];

export type RpcErrorCode = 'EMPTY' | 'NOT_FOUND' | 'INVALID' | 'INTERNAL';

export interface RpcErrorPayload {
  code: RpcErrorCode;
  message: string;
}

export type RpcResponse<T> = { ok: true; value: T } | { ok: false; error: RpcErrorPayload };

/** 창(셸)에 요청하는 동작. 브라우저 미리보기에서는 흉내만 낸다. */
export interface ShellActions {
  hide: { args: { reason?: 'saved' | 'closed' }; result: null };
  openCapture: { args: { draftId?: string | null }; result: null };
  openSearch: { args: Record<string, never>; result: null };
  openMain: { args: { memoId?: number | null; query?: string | null; view?: 'drafts' | 'settings' | 'help' | null }; result: null };
  exportMarkdown: { args: { mode: 'single' | 'folder' }; result: ExportResult | null };
  shortcutStatus: { args: Record<string, never>; result: ShortcutStatus };
  openDataDir: { args: Record<string, never>; result: null };
  /** 메모 안 링크를 기본 브라우저로 연다(http·https·mailto 만). */
  openExternal: { args: { url: string }; result: null };
  quit: { args: Record<string, never>; result: null };
  /** 빈 스티커 메모를 띄운다. 스티커 창에서 부르면 그 옆에. */
  newSticky: { args: { color?: StickyColor }; result: null };
  /** 메모를 스티커로 띄운다(이미 떠 있으면 앞으로). */
  openSticky: { args: { memoId: number }; result: null };
  /** (스티커 창) 처음 적은 글로 메모를 만들고 이 창에 잇는다. */
  stickyCreate: { args: { body: string; color: StickyColor; onTop: boolean }; result: Memo };
  /** (스티커 창) 창을 닫는다. 메모는 남는다. */
  stickyClose: { args: Record<string, never>; result: null };
  stickyOnTop: { args: { onTop: boolean }; result: null };
  /** (스티커 창) 화면이 준비되었다: 창을 보인다. */
  stickyReady: { args: Record<string, never>; result: null };
}

export interface ShortcutStatus {
  capture: { accelerator: string; registered: boolean; error?: string };
  search: { accelerator: string; registered: boolean; error?: string };
}

export type ShellAction = keyof ShellActions;

/** 셸이 창으로 보내는 신호. */
export type WindowSignal =
  | { type: 'capture-open'; draftId?: string | null; fresh: boolean }
  | { type: 'capture-close-requested' }
  | { type: 'search-open' }
  | { type: 'sticky-close-requested' }
  | { type: 'main-open'; memoId?: number | null; query?: string | null; view?: 'drafts' | 'settings' | 'help' | null };
