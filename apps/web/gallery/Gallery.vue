<script setup>
import { ref } from 'vue';
import { VButton, VIconButton, VNavIconButton, VInputText, VTextarea, VMultiSelect, VSelect, VTag, VMessage, VToggleSwitch,
  VDialog, VContextMenu, VPopover, VPickerPopover, VChipGroup, VToggleButton, VBadge, VCheckbox, VProgressBar,
  VTabs, VSelectButton, VMenu, VListbox, VRowButton, VRowList, VMiddleTruncate, vTooltip } from '@ui/kit';
import { Bell, Folder, FileText, X } from '../src/shared/ui/icons';
import Catalog from './Catalog.vue';
import MobileNav from '../src/widgets/mobile-nav/ui/MobileNav.vue';
import RuleSwitch from '../src/widgets/rule-canvas/ui/RuleSwitch.vue';
import DiffLines from '../src/widgets/rule-canvas/ui/DiffLines.vue';
import ChatFindBar from '../src/widgets/conversation/ui/ChatFindBar.vue';
import RichContent from '../src/shared/ui/rich-content/RichContent.vue';
import MermaidView from '../src/shared/ui/rich-content/MermaidView.vue';
import UiInput from '../src/shared/ui/UiInput.vue';
import Skeleton from '../src/shared/ui/Skeleton.vue';
import SidePane from '../src/shared/ui/SidePane.vue';
import SettingsJsonEditor from '../src/shared/ui/SettingsJsonEditor.vue';
import SettingLabel from '../src/shared/ui/SettingLabel.vue';
import SettingField from '../src/shared/ui/SettingField.vue';
import SectionToggle from '../src/shared/ui/SectionToggle.vue';
import PersonName from '../src/shared/ui/PersonName.vue';
import PersonAvatar from '../src/shared/ui/PersonAvatar.vue';
import PersonLabel from '../src/shared/ui/PersonLabel.vue';
import MultiFilterSelect from '../src/shared/ui/MultiFilterSelect.vue';
import DialogActions from '../src/shared/ui/DialogActions.vue';
import BackBar from '../src/shared/ui/BackBar.vue';
import ConfirmPopover from '../src/shared/ui/ConfirmPopover.vue';
import Avatar from '../src/shared/ui/Avatar.vue';
import BrandMark from '../src/shared/ui/BrandMark.vue';
import ActionMenu from '../src/shared/ui/ActionMenu.vue';
import HarnessIcon from '../src/shared/ui/HarnessIcon.vue';
import ErrorInline from '../src/shared/ui/ErrorInline.vue';
import LanguageSwitch from '../src/shared/ui/LanguageSwitch.vue';
import JumpToLatest from '../src/shared/ui/jump-to-latest/JumpToLatest.vue';
import ExplorerTree from '../src/shared/ui/explorer-tree/ExplorerTree.vue';
import ImageViewer from '../src/shared/ui/rich-content/ImageViewer.vue';
import Highlighted from '../src/widgets/search/ui/Highlighted.vue';
import SearchEmpty from '../src/widgets/search/ui/SearchEmpty.vue';
import InspectorSection from '../src/widgets/session-inspector/ui/InspectorSection.vue';
import FormField from '../src/widgets/rule-canvas/ui/FormField.vue';
import SessionLocation from '../src/widgets/project-tree/ui/SessionLocation.vue';
import AttachmentChip from '../src/entities/session/ui/AttachmentChip.vue';
import StatusChip from '../src/entities/jira-issue/ui/StatusChip.vue';
import PriorityMark from '../src/entities/jira-issue/ui/PriorityMark.vue';
import TypeIcon from '../src/entities/jira-issue/ui/TypeIcon.vue';
import StatusIcon from '../src/entities/session/ui/StatusIcon.vue';
import StatusDot from '../src/entities/session/ui/StatusDot.vue';
import PlanStrip from '../src/entities/session/ui/PlanStrip.vue';
import ContextMeter from '../src/entities/session/ui/ContextMeter.vue';

const options = [{ label:'Все', value:'all', count:12 }, { label:'Активные', value:'active', count:3 }, { label:'Архив', value:'archive' }];
const items = [{ label:'Переименовать' }, { label:'Удалить', danger:true }];
const person = { name:'Анна Соколова', username:'anna', avatar_url:null };
const choice = ref('all');
const many = ref(['active']);
const enabled = ref(true);
const rule = ref(true);
const expanded = ref(false);
const find = ref(false);
const query = ref('Berth');
const index = ref(0);
const dialog = ref(false);
const image = ref(false);
const menu = ref();
const context = ref();
const popover = ref();
const picker = ref();
const confirm = ref();
const text = ref('Berth');
const nodes = [{ id:'src', kind:'folder', label:'src', icon:Folder, defaultExpanded:true,
  children:[{ id:'main', kind:'file', label:'main.ts', icon:FileText }] }];
</script>

<template>
  <Catalog>
    <template #MobileNav><div style="width:100%"><MobileNav /></div></template>
    <template #RuleSwitch><RuleSwitch :rule="{status:rule?'live':'off'}" :busy="false" @toggle="rule=$event" /><RuleSwitch :rule="{status:'pending'}" :busy="false" /></template>
    <template #DiffLines><DiffLines :lines="[{sign:'-',text:'enabled: false'},{sign:'+',text:'enabled: true'}]" test-id="changes" /></template>
    <template #ChatFindBar>
      <VButton v-if="!find" label="Поиск по чату" @click="find=true" />
      <ChatFindBar v-else v-model="query" :index="index" :total="4" @step="index=(index+$event+4)%4" @close="find=false" />
    </template>
    <template #RichContent><RichContent markdown="**Berth** · Путь к файлу `src/main.ts`" /></template>
    <template #MermaidView><div style="width:100%"><MermaidView source="graph LR; Web-->Hub; Hub-->Daemon" /></div></template>
    <template #VButton>
      <VButton label="Создать" /><VButton size="small" severity="secondary" label="Отмена" />
      <VButton text severity="danger" label="Удалить" /><VButton disabled label="Сохранить" />
      <VButton loading label="Запуск" />
    </template>
    <template #VIconButton>
      <VIconButton label="Закрыть"><X :size="14" /></VIconButton><VIconButton label="Уведомления"><Bell :size="14" /></VIconButton><VIconButton label="Удалить" severity="danger" disabled><X :size="14" /></VIconButton>
    </template>
    <template #VNavIconButton>
      <div v-for="width in [44,64]" :key="width" :style="{ width: width+'px' }">
        <VNavIconButton label="Уведомления" :count="12"><Bell :size="18" /></VNavIconButton>
      </div>
    </template>
    <template #VInputText><VInputText v-model="text" /><VInputText invalid placeholder="Обязательное поле" /></template>
    <template #VTextarea><VTextarea rows="2" placeholder="Напишите сообщение" /></template>
    <template #VMultiSelect><VMultiSelect v-model="many" :options="options" option-label="label" option-value="value" /></template>
    <template #VSelect><VSelect v-model="choice" :options="options" option-label="label" option-value="value" /></template>
    <template #VTag><VTag value="Готово" severity="success" /><VTag value="Ожидание" severity="warn" /></template>
    <template #VMessage><VMessage severity="info">Изменения сохранены</VMessage><VMessage severity="error">Нет связи</VMessage></template>
    <template #VToggleSwitch><VToggleSwitch v-model="enabled" aria-label="Звук" /><VToggleSwitch disabled /></template>
    <template #VDialog>
      <VButton label="Открыть диалог" @click="dialog=true" />
      <VDialog v-model:visible="dialog" modal header="Новый проект"><VInputText placeholder="Имя проекта" />
        <template #footer><DialogActions @confirm="dialog=false" @cancel="dialog=false" /></template>
      </VDialog>
    </template>
    <template #VContextMenu>
      <VButton label="Контекстное меню" @click="context.show($event)" @contextmenu.prevent="context.show($event)" />
      <VContextMenu ref="context" :model="items" />
    </template>
    <template #VPopover><VButton label="Подробнее" @click="popover.toggle($event)" /><VPopover ref="popover">Три активные сессии</VPopover></template>
    <template #VPickerPopover>
      <VButton label="Выбрать" @click="picker.toggle($event)" />
      <VPickerPopover ref="picker"><VListbox v-model="choice" :options="options" label="Сессии" @update:model-value="picker.hide()" /></VPickerPopover>
    </template>
    <template #VChipGroup><VChipGroup v-model="choice" label="Сессии" test-id="chips" :options="options" /></template>
    <template #VToggleButton><VToggleButton v-model="enabled" on-label="Включено" off-label="Выключено" /></template>
    <template #VBadge><VBadge :value="3" /><VBadge :value="123" :max="99" severity="warn" /><VBadge dot severity="success" /></template>
    <template #VCheckbox><VCheckbox v-model="enabled" label="Показывать архив" /><VCheckbox disabled label="Скрыто" /></template>
    <template #VProgressBar><div style="width:100%"><VProgressBar :value="64" label="Загрузка" /></div></template>
    <template #VTabs><VTabs v-model="choice" :options="options" label="Сессии" test-id="tabs" /></template>
    <template #VSelectButton><VSelectButton v-model="choice" :options="options" label="Сессии" /></template>
    <template #VMenu><VButton label="Действия" @click="menu.toggle($event)" /><VMenu ref="menu" :model="items" /></template>
    <template #VListbox><VListbox v-model="choice" :options="options" label="Сессии" filter /></template>
    <template #VRowButton><VRowButton active><template #leading><Folder :size="16" /></template>Проекты</VRowButton></template>
    <template #VRowList><VRowList style="width:100%"><VRowButton v-for="o in options" :key="o.value" :active="choice===o.value" @click="choice=o.value">{{ o.label }}</VRowButton></VRowList></template>
    <template #VMiddleTruncate><div style="width:180px"><VMiddleTruncate text="berth/apps/web/src/widgets/conversation/ui/ChatComposer.vue" /></div></template>
    <template #vTooltip><VButton v-tooltip="'Создать сессию'" label="Наведите курсор" /></template>
    <template #UiInput><UiInput v-model="text" /><UiInput v-model="enabled" type="checkbox" /></template>
    <template #Skeleton><div style="width:100%"><Skeleton :rows="3" /></div></template>
    <template #SidePane><div style="display:flex;width:100%;height:90px"><SidePane storage-key="gallery.width" :default-width="190">Панель проекта</SidePane></div></template>
    <template #SettingsJsonEditor><SettingsJsonEditor name="example.json" text='{"enabled":true}' :save="() => null" /></template>
    <template #SettingField><div style="width:100%"><SettingField label="Уведомления" details="Сообщать о завершении сессий"><VToggleSwitch v-model="enabled" aria-label="Уведомления" /></SettingField></div></template>
    <template #SettingLabel><SettingLabel label="Уведомления" details="Сообщать о завершении сессий" /></template>
    <template #SectionToggle><SectionToggle label="Проекты" :expanded="expanded" @click="expanded=!expanded" /></template>
    <template #PersonName><PersonName :person="person" /></template>
    <template #PersonAvatar><PersonAvatar :person="person" /></template>
    <template #PersonLabel><div style="width:160px"><PersonLabel :person="person" /></div></template>
    <template #MultiFilterSelect><MultiFilterSelect v-model="many" :options="options" /></template>
    <template #DialogActions><DialogActions focus="none" confirm-label="Создать" cancel-label="Отмена" /></template>
    <template #BackBar><BackBar title="Настройки" /></template>
    <template #ConfirmPopover><VButton label="Удалить" severity="danger" @click="confirm.show($event.currentTarget)" /><ConfirmPopover ref="confirm" question="Удалить проект?" @confirm="confirm.hide()" /></template>
    <template #Avatar><Avatar id="a" name="Анна Соколова" /><Avatar small id="b" name="Борис" /></template>
    <template #BrandMark><BrandMark size="28px" /><BrandMark size="48px" /></template>
    <template #ActionMenu><ActionMenu testid="actions" label="Действия" remove-label="Удалить" /></template>
    <template #HarnessIcon><HarnessIcon v-for="name in ['claude','codex','gemini']" :key="name" :harness="name" :size="24" /></template>
    <template #ErrorInline><ErrorInline message="Не удалось загрузить список проектов" /></template>
    <template #LanguageSwitch><LanguageSwitch /></template>
    <template #JumpToLatest><JumpToLatest unseen /></template>
    <template #ExplorerTree><div style="height:100px;width:100%"><ExplorerTree :nodes="nodes" storage-key="gallery.tree" label="Файлы" /></div></template>
    <template #ImageViewer><VButton label="Открыть изображение" @click="image=true" /><ImageViewer v-if="image" src="/favicon.svg" alt="Berth" :origin="null" @close="image=false" /></template>
    <template #Highlighted><Highlighted :segments="[{text:'apps/web/'},{text:'src',match:true}]" /></template>
    <template #SearchEmpty><SearchEmpty query="project" can-widen /></template>
    <template #InspectorSection><InspectorSection title="Проект" meta="main" testid="inspector">Berth</InspectorSection></template>
    <template #FormField><FormField label="Имя" :errors="['Заполните поле']"><VInputText invalid /></FormField></template>
    <template #SessionLocation><SessionLocation name="Проверка интерфейса" where="berth / main" running /></template>
    <template #AttachmentChip><AttachmentChip label="preview.png" removable /></template>
    <template #StatusChip><StatusChip status="В работе" category="in_progress" /><StatusChip status="Готово" category="done" /></template>
    <template #PriorityMark><PriorityMark priority="High" /><PriorityMark priority="Low" /></template>
    <template #StatusIcon><StatusIcon v-for="tone in ['running','feedback','finished','crashed','idle','ended','pending']" :key="tone" :tone="tone" /></template>
    <template #StatusDot><StatusDot v-for="s in ['running','needs_feedback','finished','terminated','fresh']" :key="s" :status="s" :unseen="s==='finished'" alive /></template>
    <template #PlanStrip><div style="width:100%"><PlanStrip :plan="[{text:'Собрать галерею',state:'done'},{text:'Провести аудит',state:'doing'},{text:'Согласовать план',state:'todo'}]" start-open /></div></template>
    <template #ContextMeter><ContextMeter :fill="{used:120000,size:200000}" /><ContextMeter :fill="{used:184000,size:200000}" bar /></template>
    <template #TypeIcon><TypeIcon type="Bug" /><TypeIcon type="Task" /></template>
  </Catalog>
</template>
