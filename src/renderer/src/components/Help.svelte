<script lang="ts">
  import { onMount } from 'svelte';
  import type { Settings } from '@shared/types.ts';
  import { isMac } from '../lib/bridge.ts';
  import { formatAccelerator } from '../lib/keys.ts';

  let { settings, onclose, onsettings }: { settings: Settings; onclose: () => void; onsettings: () => void } = $props();
  const modKey = isMac ? '⌘' : 'Ctrl';

  onMount(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onclose();
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });
</script>

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="sheet" role="dialog" aria-label="시작 안내">
    <header>
      <h2>시작 안내</h2>
      <button class="btn ghost" onclick={onclose}>닫기</button>
    </header>
    <p class="lead"><b>일단 적어. 나중에 몇 글자면 찾아.</b> 제목·폴더·태그를 고를 필요 없이 떠오른 대로 적으세요.</p>

    <h3>새 메모</h3>
    <ul>
      <li>어디서든 <kbd>{formatAccelerator(settings.shortcuts.capture, isMac)}</kbd> → 빈 입력창에 바로 적기</li>
      <li><kbd>{modKey}</kbd>+<kbd>Enter</kbd> 저장하고 닫기 · <kbd>Esc</kbd> 닫기</li>
      <li>쓰다가 닫아도 <b>초안</b>으로 남아요. 입력창 오른쪽 위 ‘초안’이나 왼쪽 목록의 ‘초안’에서 이어 쓰세요.</li>
      <li>한글 조합 중 <kbd>Enter</kbd>는 글자 확정일 뿐, 저장하지 않아요.</li>
    </ul>

    <h3>Markdown</h3>
    <ul>
      <li>
        <code># 제목</code> <code>- 목록</code> <code>1. 번호</code> <code>- [ ] 할 일</code> <code>**굵게**</code>
        <code>`코드`</code> <code>&gt; 인용</code>, 링크를 쓸 수 있어요. 몰라도 적은 줄바꿈 그대로 보여요.
      </li>
      <li>목록 줄에서 <kbd>Enter</kbd>를 누르면 다음 표시를 이어 주고, 빈 항목에서 한 번 더 누르면 목록이 끝나요.</li>
      <li>
        메모 목록 창에서는 적용된 모양으로 보여요. 글을 누르면 그 자리에서 고치고, <kbd>Esc</kbd>로 다시 보기. 할 일
        체크박스는 눌러서 체크해요. <kbd>{modKey}</kbd>+<kbd>E</kbd>로 편집/보기를 바꿔요.
      </li>
    </ul>

    <h3>스티커 메모</h3>
    <ul>
      <li>바탕화면에 포스트잇처럼 붙여 두는 메모예요. 트레이 메뉴 ‘새 스티커 메모’, 새 메모 창의 <kbd>{modKey}</kbd>+<kbd>Shift</kbd>+<kbd>Enter</kbd>, 메모의 ‘스티커로 띄우기’로 띄워요.</li>
      <li>적는 대로 저장돼요. 머리띠를 끌어 옮기고, 모서리를 끌어 크기를 바꿔요. 다음에 켜도 같은 자리에 떠요.</li>
      <li><code>+</code> 하나 더 · 핀 항상 위에 · <code>⋯</code> 색·삭제 · <code>×</code> 닫기(메모는 남아요). 왼쪽 ‘스티커 메모’에 모여 있어요.</li>
    </ul>

    <h3>검색</h3>
    <ul>
      <li>어디서든 <kbd>{formatAccelerator(settings.shortcuts.search, isMac)}</kbd> → 기억나는 글자 몇 개를 입력</li>
      <li>단어 중간도 찾아요: ‘반도체열화상카메라’는 ‘화상카’로 찾을 수 있어요. 영문 대소문자는 구분하지 않아요.</li>
      <li>띄어 쓰면 모든 조각이 들어 있는 메모만 보여요. <kbd>↑</kbd><kbd>↓</kbd>로 고르고 <kbd>Enter</kbd>로 열어요.</li>
      <li>메모 목록 창에서는 <kbd>{modKey}</kbd>+<kbd>F</kbd>로 같은 검색을 할 수 있어요.</li>
    </ul>

    <h3>AI 관련 메모 (선택)</h3>
    <ul>
      <li>
        Mac Studio 등에서 실행 중인 <b>Ollama</b>를 <button class="link" onclick={onsettings}>설정</button>에서 연결하면, 저장한
        메모와 관련 있는 예전 메모를 이유와 함께 보여 주고 제목·태그를 붙여요.
      </li>
      <li>
        다른 PC에서 접속하려면 Mac의 Ollama 설정에서 ‘Expose Ollama to the network’를 켜거나,
        <code>launchctl setenv OLLAMA_HOST 0.0.0.0:11434</code> 후 Ollama를 다시 켜세요. 주소는
        <code>http://&lt;Mac 주소&gt;:11434</code>예요.
      </li>
      <li>AI가 붙인 제목·태그는 고치거나 뗄 수 있고, 고친 내용은 다시 덮어쓰지 않아요. 메모 원문은 바꾸지 않아요.</li>
      <li>연결이 끊겨도 쓰기·검색은 그대로 되고, 다시 연결되면 기다리던 메모를 이어서 처리해요.</li>
    </ul>

    <h3>내보내기 · 데이터</h3>
    <ul>
      <li>설정 → 내보내기: 모든 메모를 Markdown(파일 하나 또는 메모별 파일)으로 저장해요. 작성·수정 시각과 태그가 함께 남아요.</li>
      <li>창을 닫아도 트레이에서 계속 실행돼요. 완전히 끄려면 트레이 아이콘 → 종료.</li>
    </ul>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(20 18 14 / 30%);
    display: flex;
    justify-content: flex-end;
    z-index: 20;
  }
  .sheet {
    width: min(620px, 100%);
    height: 100%;
    overflow-y: auto;
    background: var(--surface);
    box-shadow: var(--shadow);
    padding: 0 28px 40px;
  }
  header {
    position: sticky;
    top: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 18px 0 6px;
    background: var(--surface);
  }
  h2 {
    margin: 0;
    font-size: 19px;
  }
  h3 {
    margin: 22px 0 6px;
    font-size: 15px;
  }
  .lead {
    color: var(--text-2);
  }
  ul {
    margin: 0;
    padding-left: 20px;
    color: var(--text-2);
    line-height: 1.75;
  }
  code {
    font-family: var(--mono);
    font-size: 12px;
    background: var(--surface-2);
    padding: 1px 5px;
    border-radius: 4px;
  }
  .link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent-text);
    text-decoration: underline;
  }
</style>
