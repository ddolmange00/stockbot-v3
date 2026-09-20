import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';

const target = document.getElementById('app');
if (!target) throw new Error('#app 엘리먼트를 찾지 못했다');

export default mount(App, { target });
