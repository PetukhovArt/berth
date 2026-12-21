import { createApp } from 'vue';
import { installUiKit } from '../src/shared/ui/kit';
import '../src/app/styles/app.css';
import '../src/shared/ui/motion/statusAnimation.css';
import { kitLocale } from '../src/app/kitLocale';
import Gallery from './Gallery.vue';
import { useI18n } from '../src/shared/lib/i18n/i18n';

useI18n().setLocale('ru');
const app = createApp(Gallery);
installUiKit(app, kitLocale);
app.mount('#app');
