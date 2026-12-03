import { mount } from 'svelte';
import './app.css';
import Capture from './views/Capture.svelte';
import Main from './views/Main.svelte';
import Search from './views/Search.svelte';
import { platform, view } from './lib/bridge.ts';

document.documentElement.dataset.view = view;
document.documentElement.dataset.platform = platform;

const target = document.getElementById('app')!;
const component = view === 'capture' ? Capture : view === 'search' ? Search : Main;
mount(component, { target });
