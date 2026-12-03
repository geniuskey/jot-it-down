# 일단적어 · Jot It Down

<p><img src="resources/logo.svg" alt="일단적어 Jot It Down" width="400"></p>

> 일단 적어. 나중에 몇 글자면 찾아.

일단적어는 Windows용 개인 메모 앱입니다.

- **쓰기**: 어디서든 단축키 하나로 빈 메모창을 띄워 적습니다.
- **찾기**: 나중에 기억나는 글자 몇 개로 찾습니다. 단어 중간도 찾습니다(‘반도체열화상카메라’ ← ‘화상카’).
- **스티커 메모**: Windows 기본 스티커 메모처럼 바탕화면에 붙여 둡니다. 일곱 가지 색, 항상 위에 두기, 자리 기억. 붙여 둔 메모도 검색·AI·내보내기에 그대로 들어갑니다.
- **Markdown**: 본문을 Markdown으로 씁니다. 목록은 Enter로 이어지고, 할 일은 눌러서 체크합니다. 몰라도 적은 그대로 보입니다.
- **AI(선택)**: 집 Mac의 Ollama를 연결하면, 관련 있는 예전 메모를 이유와 함께 보여 주고 제목과 태그를 붙입니다.

| | |
| --- | --- |
| 새 메모 | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>N</kbd>, 저장은 <kbd>Ctrl</kbd>+<kbd>Enter</kbd> |
| 검색 | <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>F</kbd> |
| 데이터 | `%APPDATA%\JotItDown\data\jot.db` (이 PC에만 저장) |

설치, 단축키, Ollama 연결, 내보내기는 **[시작 안내](docs/GUIDE.md)**에 있습니다. 앱 안에서는 왼쪽 아래 ‘도움말’을 누르면 같은 안내가 나옵니다.

## 내려받기

[Releases](../../releases)에서 둘 중 하나를 받습니다.

- `JotItDown-Setup-<버전>.exe`: 설치본입니다. 사용자 계정에 설치되고 관리자 권한이 필요 없습니다.
- `JotItDown-<버전>-win-x64-portable.zip`: 압축을 풀어 바로 실행합니다.

코드 서명을 하지 않아서 처음 실행할 때 SmartScreen 경고가 뜹니다. ‘추가 정보’를 누른 다음 ‘실행’을 누르세요.

## 구조

| 부분 | 쓴 것 |
| --- | --- |
| 앱 | Tauri 2 (Rust, Windows는 WebView2). 창은 셋입니다: 새 메모, 검색, 메모 목록. 스티커 메모는 메모마다 창을 하나씩 그때그때 만들고, 어떤 스티커가 떠 있을지는 DB(`stickies`)가 정합니다. 트레이와 전역 단축키를 씁니다. |
| 화면 | Svelte 5, Vite. 앱과는 Tauri `invoke`(`rpc`·`shell`)와 이벤트로 주고받습니다. |
| 본문 | Markdown(markdown-it). HTML은 글자로 보이고, http(s) 링크만 기본 브라우저로 엽니다. 원문은 그대로 저장합니다. |
| 저장 | SQLite(rusqlite, 앱에 함께 빌드). 별도 런타임이 필요 없습니다. |
| 검색 | FTS5 `trigram` 색인으로 3글자 이상을 찾습니다. 1~2글자는 `instr`로 찾습니다. 모든 결과는 다시 한 번 확인하고 강조 위치를 계산합니다. |
| AI | Ollama `/api/embed`와 `/api/chat`(JSON schema)을 씁니다. 저장 뒤 메모마다 작업 하나를 대기열(`ai_jobs`)에 넣고 뒤에서 처리합니다. |

```
crates/
  jot-core/    DB, 검색, 메모·초안·태그, 내보내기, AI 작업자 (Tauri 의존 없음)
    src/ai/    Ollama 클라이언트, 후보 고르기(글자 겹침·임베딩), 프롬프트, 작업자
    tests/     cargo test: 검색, 메모, AI 파이프라인(가짜 Ollama), 내보내기
  jot-preview/ 브라우저 미리보기 서버 (개발용, axum)
src-tauri/     Tauri 앱: 창, 스티커 창, 트레이, 단축키, 명령(rpc·shell)
src/
  renderer/    Svelte 화면: Capture(새 메모), Search(검색), Main(목록·편집·설정), Sticky(스티커 메모)
  shared/      타입, RPC 정의, Markdown 한 줄 요약
resources/     아이콘·로고 원본(SVG). npm run icons 로 PNG·ICO를 다시 만든다
tests/
  renderer/    vitest: Markdown 보기·편집 도우미
  e2e/         Playwright + WebView2(CDP): 인수 시나리오 (Windows 전용)
```

### AI 처리 규칙

- 근거가 약하면 추천하지 않습니다. 관련 메모를 추천하려면 두 조건을 다 맞아야 합니다.
  - 후보 단계: 글자가 겹치거나, 임베딩 유사도에서 두드러져야 합니다.
  - 판단 단계: 글 모델이 후보마다 ‘관련/무관’과 공통점을 판단해, 공통점이 있다고 해야 합니다.
- 기존 태그는 본문에 나오거나 관련 메모가 가진 태그일 때만 다시 씁니다. 엉뚱한 태그가 퍼지지 않게 하려는 것입니다.
- 사용자가 지킨 것은 덮어쓰지 않습니다. 사용자 제목, 사용자가 뗀 태그, 숨긴 추천, 지운 메모가 그렇습니다.
- 결과는 메모의 `revision`이 같을 때만 반영합니다. 분석 중에 메모를 고쳤다면 결과를 버리고 다시 분석합니다.
- 연결이 끊기면 시도 횟수를 늘리지 않고 15초에서 5분 간격으로 다시 시도합니다. 같은 결과를 다시 반영해도 중복이 생기지 않습니다.

## 개발

Node 24 이상과 Rust(stable, [rustup](https://rustup.rs))가 필요합니다. Windows에는 Visual Studio C++ 빌드 도구가 있어야 합니다([Tauri 준비물](https://v2.tauri.app/start/prerequisites/)).

```sh
npm install
npm run dev                 # 개발 실행 (Vite + Tauri)
npm run check               # 타입 검사 (tsc + svelte-check)
npm test                    # vitest(화면) + cargo test(core·앱)
npm run test:e2e            # 빌드 후 앱 E2E (Windows 전용)
npm run dist:win            # Windows 설치본 → target/release/bundle/nsis/
npm run icons               # resources/*.svg 로 아이콘 다시 만들기
```

- 개발 중 데이터는 `JOT_DATA_DIR=<폴더>`로 다른 곳에 둘 수 있습니다.
- `npm run dev`는 macOS에서도 돌아갑니다(트레이·단축키 포함). Windows 설치본은 Windows에서 만듭니다.
- `main`에 푸시하면 GitHub Actions가 Windows에서 검사, 테스트, 빌드, E2E를 돌리고 설치본과 zip을 artifact로 올립니다. 태그(`v*`)를 푸시하면 Release도 만듭니다.

### 실제 Ollama로 확인

```sh
OLLAMA_URL=http://<mac>:11434 OLLAMA_CHAT=qwen3.8:27b-mlx npm run test:ollama   # core: 4개 주제, 관련/무관 판정
OLLAMA_E2E=1 OLLAMA_URL=http://<mac>:11434 npx playwright test tests/e2e/ai.spec.ts   # 앱 화면 (Windows)
```

### 브라우저 미리보기

```sh
npm run preview:web        # http://127.0.0.1:4310 (데이터: .data/web-preview)
```

앱 창 없이 같은 화면과 같은 core(Rust)를 브라우저에서 띄웁니다. 전역 단축키, 트레이, 파일 대화상자는 없습니다. 원격에서 볼 때는 `tailscale serve --bg --https=4310 http://127.0.0.1:4310`으로 tailnet에만 엽니다.
