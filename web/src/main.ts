import { createApp } from 'vue';
import { createPinia } from 'pinia';
import App from './App.vue';
import router from './router';
import { useThemeStore } from './stores/theme';
import { initLocale } from './i18n';
import './styles/main.css';

const app = createApp(App);
const pinia = createPinia();

app.use(pinia);
useThemeStore(pinia).apply();
initLocale();
app.use(router);

app.mount('#app');
