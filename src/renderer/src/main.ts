import { mount } from 'svelte';
import './app.css';
import Capture from './views/Capture.svelte';
import Main from './views/Main.svelte';
import Search from './views/Search.svelte';
import Sticky from './views/Sticky.svelte';
import { isWeb, platform, view } from './lib/bridge.ts';

document.documentElement.dataset.view = view;
document.documentElement.dataset.platform = platform;

// 데스크톱 앱: 입력란과 선택한 글자에서만 기본 오른쪽 클릭 메뉴(잘라내기·복사·붙여넣기)를 쓴다.
// 그 밖의 곳에서는 뒤로·새로고침 같은 브라우저 메뉴가 뜨지 않게 한다.
if (!isWeb) {
  document.addEventListener('contextmenu', (e) => {
    const el = e.target as HTMLElement | null;
    const editable = el?.closest('input, textarea, [contenteditable="true"]');
    if (!editable && !document.getSelection()?.toString()) e.preventDefault();
  });
}

const target = document.getElementById('app')!;
const component = view === 'capture' ? Capture : view === 'search' ? Search : view === 'sticky' ? Sticky : Main;
mount(component, { target });
