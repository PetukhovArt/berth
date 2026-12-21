import catalog from 'virtual:catalog';

const offsets = { template: 'start', style: 'styleStart', script: 'scriptStart' };
const tpl = re => ({ scope: 'template', re });
const css = re => ({ scope: 'style', re });
const js = re => ({ scope: 'script', re });
const rule = (test, scope = 'style') => ({ scope, test });
const has = (body, ...parts) => parts.every(part => body.replace(/\s+/g, ' ').includes(part));

export const kinds = {
  1: 'Общая реализация есть',
  2: 'Переиспользовать существующий',
  3: 'Выделить общий компонент',
  4: 'Унифицировать часть',
  5: 'Различия обоснованы',
};
export const statuses = { plan: 'План', progress: 'В работе', done: 'Готово', keep: 'Оставить' };
export const levels = ['Tokens', 'Primitives', 'Composite', 'Layouts', 'Widgets', 'Screens'];

export const groups = [
  {
    title: 'Несуществующие токены', target: '--vr-color-warning', level: 'Tokens', kind: 4, status: 'done', priority: 1,
    copy: [css(/var\(--vr-(?:color-warning|font-size-md)\)/g)],
    reason: 'Стили ссылаются на токены, которых нет в ui-tokens. Браузер отбрасывает такое свойство, поэтому предупреждение в голосовых настройках не окрашено, а заголовок в ExtensionsPanel наследует размер. У outline-кнопок переменные --vr-button-outline-* заданы только в тёмной теме.',
    plan: 'Сделано: --vr-color-warning заменён на --vr-status-feedback, --vr-font-size-md на --vr-font-size-title. Переменные button-outline заданы только для тёмной темы намеренно: светлая тема стилизуется отдельным правилом. Правило unknown-token для checks.mjs предложено пользователю, файл защищён от правок. Исходный план: Заменить на --vr-color-danger или статусный цвет предупреждения и --vr-font-size-sm. Добавить светлые значения button-outline или убрать ссылку в светлой теме. В checks.mjs ловить var(--vr-…) без определения.',
  },
  {
    title: 'Размеры иконок', target: 'icon-size', level: 'Tokens', kind: 3, status: 'done', priority: 2,
    copy: [tpl(/:size="(?:10|11|13|15|17)"/g)],
    reason: 'В шаблонах 13 разных размеров иконок. Основные 12, 14 и 16 px. Размеры 10, 11, 13, 15 и 17 px дают неровную оптическую сетку в соседних строках. Кнопка «Назад» в разных шапках получает 16, 18 и 22 px.',
    plan: 'Сделано: все размеры приведены к шкале 12/14/16/20 (10 и 11 → 12, 13 → 14, 15 и 17 → 16, 18 → 16, 22 → 20). Отдельные токены не вводились: иконки lucide принимают число, а не CSS-значение. Исходный план: Ввести шкалу --vr-size-icon-xs/sm/md/lg (12/14/16/20). Привести нечётные размеры к ближайшему шагу экран за экраном. Для иконок внутри VButton брать размер из обёртки.',
  },
  {
    title: 'size="small" по умолчанию', target: 'VMessage', base: 'VMessage', level: 'Primitives', kind: 2, status: 'done', priority: 3,
    copy: [tpl(/<VMessage\b[^>]*size="small"[^>]*>/g), tpl(/<V(?:InputText|Select)\b[^>]*size="small"[^>]*>/g)],
    reason: 'VMessage почти всегда получает size="small". VInputText и VSelect уже маленькие по умолчанию через withControlSize, поэтому атрибут на них лишний.',
    plan: 'Сделано: VMessage обёрнут в withControlSize, 209 лишних size="small" удалены. Исходный план: Обернуть VMessage в withControlSize в packages/ui-kit/src/index.ts. Удалить size="small" у VMessage, VInputText и VSelect. Визуально изменений нет.',
  },
  {
    title: 'Слои z-index', target: 'z-index', level: 'Tokens', kind: 3, status: 'done', priority: 4,
    copy: [css(/z-index:\s*(?:900|1000|1100|2000)\b/g)],
    reason: 'Оверлеи палитр, просмотрщика изображений и тостов задают числа 900–2000 локально. Порядок слоёв с PrimeVue не задан явно.',
    plan: 'Сделано: токены --vr-z-panel/overlay/toast/modal (900/1000/1100/2000), 9 мест переведены. Исходный план: Добавить токены --vr-z-overlay, --vr-z-toast, --vr-z-modal и использовать их вместе с настройкой zIndex PrimeVue.',
  },
  {
    title: 'Кнопка-иконка', target: 'VIconButton', base: 'VButton', level: 'Primitives', kind: 3, status: 'done', priority: 5,
    copy: [tpl(/<VButton\b(?![^>]*\s:?label=)(?=[^>]*\btext\b)(?=[^>]*severity="secondary")[^>]*>\s*<template #icon>/g)],
    used: [tpl(/<VIconButton\b[^>]*>/g), tpl(/<VNavIconButton\b[^>]*>/g)],
    demos: ['VIconButton', 'VButton', 'VNavIconButton'],
    reason: 'Около ста кнопок повторяют text, severity="secondary", size="small", слот иконки и одинаковые v-tooltip и aria-label. Где-то подсказка расходится с aria-label, где-то её нет.',
    plan: 'Сделано: VIconButton в ui-kit (label = aria-label и подсказка, tip для другого текста подсказки), 102 кнопки из 123 переведены, включая кнопки удаления с severity="danger". Оставлены: кнопки шапки телефона и окна Tauri (крупный размер без size="small"), переключатели с текстом и aria-expanded, триггеры выбора с подписью. Исходный план: Добавить VIconButton в ui-kit с prop label (aria-label и подсказка) и слотом иконки. Размер, вид и область нажатия на сенсорном экране задать в обёртке. Переводить файлы группами по экранам.',
  },
  {
    title: 'Действия при наведении', target: 'vr-reveal', level: 'Primitives', kind: 4, status: 'done', priority: 6,
    copy: [rule((sel, body) => /:hover|:focus-within/.test(sel) && has(body, 'opacity: 1'))],
    reason: 'vr-reveal в ui-kit только показывает кнопки на сенсорном экране. Скрытие и показ при наведении каждый файл пишет сам, и правила для :focus-within различаются.',
    plan: 'Сделано: .vr-reveal скрыт по умолчанию, показывается при наведении и фокусе на .vr-reveal-host, на сенсорном экране виден всегда. Переведены SessionRow, Ended/Archived/ArchivedExternal, Inbox, Channels, JiraIssues, ExplorerTree, RewindAction (хозяин — сообщение в ChatFeed). Оставлены якоря заголовков и кнопка копирования в RichContent: это HTML из рендера Markdown, у них своё состояние data-state. Исходный план: Перенести в ui-kit полный паттерн: .vr-reveal скрыт, пока строка-хозяин не под курсором и не в фокусе. На сенсорном экране кнопка видна всегда. Удалить локальные opacity и :hover.',
  },
  {
    title: 'Индикатор загрузки', target: 'Spinner', level: 'Composite', kind: 3, status: 'done', priority: 7,
    copy: [css(/@keyframes spin\b/g)],
    used: [tpl(/<Skeleton\b[^>]*\/>/g)],
    demos: ['Skeleton'],
    reason: 'Восемь файлов объявляют одинаковый @keyframes spin. Глобальный status-spin уже есть в statusAnimation.css и учитывает отключение анимации.',
    plan: 'Сделано: вместо компонента общий класс .vr-spin в ui-kit, 8 локальных @keyframes удалены. Исходный план: Выделить Spinner в shared/ui: LoaderCircle и status-spin, prop size. Заменить локальные .spin. Skeleton оставить для загрузки содержимого.',
  },
  {
    title: 'Обрезка в одну строку', target: 'vr-truncate', base: 'VMiddleTruncate', level: 'Primitives', kind: 4, status: 'done', priority: 8,
    copy: [rule((sel, body) => has(body, 'text-overflow: ellipsis') && has(body, 'white-space: nowrap'))],
    used: [tpl(/<VMiddleTruncate\b[^>]*\/>/g), tpl(/class="[^"]*\bvr-truncate\b[^"]*"/g)],
    demos: ['VMiddleTruncate', 'PersonName'],
    reason: 'Связка ellipsis и nowrap повторяется больше чем в ста правилах в 92 файлах. Для путей уже есть VMiddleTruncate.',
    plan: 'Сделано: .vr-truncate в components.css, 109 локальных правил в 82 файлах заменены классом. Оставлены 14 правил внутри составных селекторов, медиа-запросов и состояний. Исходный план: Добавить .vr-truncate в components.css. Для путей и веток проверить замену на VMiddleTruncate. Обрезка не должна заменять подсказку с полным текстом.',
  },
  {
    title: 'Сенсорная высота строк', target: '--vr-row-min', level: 'Tokens', kind: 5, status: 'keep', priority: 9,
    copy: [css(/min-height:\s*var\(--vr-size-(?:row-)?touch\)/g)],
    reason: 'Токен --vr-row-min уже переключается в режиме phone. Часть файлов снова задаёт сенсорную высоту в собственном :root[data-vr-viewport="phone"].',
    plan: 'Оставить: --vr-row-min равен 40 px, а большинство правил задают 44 px (--vr-size-touch) для кнопок и пунктов навигации либо меняют вместе с высотой и раскладку. Чипы NewSessionForm и NewSessionTarget сбрасывают height. Исходный план: Заменить на min-height: var(--vr-row-min) или max(…, var(--vr-row-min)) без отдельного правила для phone.',
  },
  {
    title: 'Скрытие на телефоне', target: 'vr-wide-only', level: 'Layouts', kind: 2, status: 'done', priority: 10,
    copy: [rule((sel, body) => sel.includes("data-vr-viewport='phone'") && /^\s*display:\s*none;?\s*$/.test(body))],
    used: [tpl(/class="[^"]*\bvr-(?:wide|phone)-only\b[^"]*"/g)],
    reason: 'В ui-kit есть vr-wide-only и vr-phone-only. Часть экранов прячет элементы локальным display: none для phone.',
    plan: 'Сделано: InboxSection, DiffView, WorkspaceMenu, NewSessionForm, SettingsView, MermaidView, FirstRun переведены на vr-wide-only. Оставлены правила с условием (PlanStrip data-open, ChangeRequestView data-compact), чужая разметка (DockArea dockview, SessionHeader :deep, HubUsage thead). Исходный план: Заменить локальные правила классом из ui-kit там, где скрывается целый элемент.',
  },
  {
    title: 'Ошибка с повтором', target: 'ErrorInline', base: 'ErrorInline', level: 'Composite', kind: 2, status: 'done', priority: 11,
    copy: [tpl(/<VMessage\b[^>]*severity="error"[^>]*>\s*<span class="error-row">(?:(?!<\/VMessage>)[\s\S])*?common\.retry[\s\S]*?<\/VMessage>/g),
      tpl(/<VMessage\b[^>]*>(?:(?!<\/VMessage>)[\s\S])*?common\.retry[\s\S]*?<\/VMessage>/g)],
    used: [tpl(/<ErrorInline\b[^>]*\/>/g)],
    demos: ['ErrorInline', 'VMessage'],
    reason: 'В Jira, Confluence, HubAdminPanel и ModelAccessPanel повторяются сообщение, перенос текста и кнопка «Повторить». SearchNotes уже использует общий компонент.',
    plan: 'Сделано: четыре блока Jira и Confluence заменены на ErrorInline. HubAdminPanel и ModelAccessPanel оставлены: у них сообщение и кнопка в разных строках, другой смысл. Исходный план: Заменить блоки на ErrorInline. Передать message, сохранить data-testid и обработчик retry. Для HubAdminPanel добавить busy. Внешний отступ задавать в месте использования.',
  },
  {
    title: 'Строка настройки', target: 'SettingField', base: 'SettingLabel', level: 'Composite', kind: 3, status: 'done', priority: 12,
    copy: [tpl(/<div\b[^>]*class="row vr-field"[^>]*>(?:(?!<\/div>)[\s\S])*?<SettingLabel\b[^>]*\/>/g)],
    used: [tpl(/<SettingField\b[^>]*>/g)],
    demos: ['SettingField', 'SettingLabel', 'VToggleSwitch'],
    reason: 'Сетка vr-field и SettingLabel общие, разметка строки и её CSS скопированы в восемь файлов. Строки голосовых настроек без нижней границы, остальные с ней. Отступ между подписью и описанием 4 или 8 px.',
    plan: 'Сделано: SettingField в shared/ui, переведены SettingRow, DockLayoutRow, UpdatesPanel, ThemePaletteRow, VoiceCleanupSection. Оставлены ModelRatesRow, SshMachineRow и VoiceSettingsPanel: у них несколько контролов в строке и своя сетка. Исходный план: Выделить SettingField в shared/ui: label, details, fieldId, settingKey через props, контрол через слот. Границу и отступы задать один раз. Начать с SettingRow и DockLayoutRow.',
  },
  {
    title: 'Поле формы с подписью', target: 'FormField', base: 'FormField', level: 'Composite', kind: 4, status: 'done', priority: 13,
    copy: [tpl(/<label\b[^>]*class="field[^"]*"[^>]*>/g)],
    used: [tpl(/<FormField\b[^>]*>/g), tpl(/class="[^"]*\bvr-form-field\b[^"]*"/g)],
    demos: ['FormField'],
    reason: 'FormField лежит в widgets/rule-canvas, поэтому остальные формы собирают подпись над полем вручную. В одних файлах подпись приглушённая и мелкая, в других обычная. Ошибки поля есть только у FormField.',
    plan: 'Сделано: общий класс .vr-form-field в ui-kit (колонка, подпись мелким приглушённым шрифтом). 43 формы с <label class="field"> и FormField из rule-canvas используют его, 11 локальных правил .field удалены. Неявная связь подписи с полем через <label> сохранена, компонент не нужен. Строчные поля RouterPanel (field inline) оставлены. Исходный план: Перенести FormField в shared/ui без изменения API. Заменить label.field в настройках провайдеров, коннекторов, ChatBridge, GitStep и FactoryProjectDialog. Привести стиль подписи к одному варианту.',
  },
  {
    title: 'Пустое состояние', target: 'EmptyState', base: 'SearchEmpty', level: 'Composite', kind: 3, status: 'done', priority: 14,
    copy: [rule(sel => /\.empty(?:-msg)?\b/.test(sel) && !/\.empty\s+\S/.test(sel))],
    used: [tpl(/<SearchEmpty\b[^>]*\/>/g)],
    demos: ['SearchEmpty'],
    reason: 'Около двадцати локальных классов .empty. Отступы 4, 6, 8 шагов или 40 px, выравнивание по центру или по левому краю, размер текста sm, xs или унаследованный. Одинаковые по смыслу пустые списки выглядят по-разному.',
    plan: 'Сделано: вместо компонента общий класс .vr-empty в ui-kit (цвет, размер, центр) в 9 файлах. Пустые состояния списков с выравниванием по левому краю и SearchEmpty с действиями оставлены: у них другая раскладка. Исходный план: Выделить EmptyState в shared/ui: текст через слот, иконка и действие через слоты, вариант inline для списков и центрированный для панелей. SearchEmpty собрать поверх него.',
  },
  {
    title: 'Кнопки в поповере', target: 'DialogActions', base: 'DialogActions', level: 'Composite', kind: 2, status: 'done', priority: 15,
    copy: [rule((sel, body) => /\.(?:actions|buttons|copy-actions|publish-buttons)\b/.test(sel) && has(body, 'justify-content: flex-end'))],
    used: [tpl(/<DialogActions\b[^>]*>/g)],
    demos: ['DialogActions', 'ConfirmPopover'],
    reason: 'Поповеры шапки сессии, GitStep и ShareButton строят свой ряд кнопок. «Отмена» там текстовая, в диалогах контурная. На телефоне размер кнопок не увеличивается.',
    plan: 'Сделано: DialogActions в GitStepButton, CodexProfilePicker, CheckpointsButton, CheckpointsSection, RouteButton, TaskNoteButton, TaskNoteSection, FactoryProjectDialog. «Очистить» передаётся через слот start, в формах с полем ввода focus=none. Оставлены ShareButton (нет отмены, две равные кнопки), ConfirmPopover (свой компактный ряд), ProfileRouteButton (кнопка подтверждения скрывается), DraftBar и ResumePicker (не ряд подтверждения). Исходный план: Использовать DialogActions в поповерах. Кнопку «Очистить» передавать через слот start. Проверить фокус по Esc и Enter.',
  },
  {
    title: 'Аватар и имя', target: 'PersonLabel', base: 'PersonAvatar', level: 'Composite', kind: 3, status: 'done', priority: 16,
    copy: [tpl(/<span\b[^>\n]*class="person"[^>\n]*>(?:(?!<\/span>)[\s\S])*?<PersonAvatar\b[^>\n]*\/>(?:(?!<\/span>)[\s\S])*?<\/span>/g)],
    used: [tpl(/<PersonName\b[^>]*\/>/g), tpl(/<PersonLabel\b[^>]*>/g)],
    demos: ['PersonLabel', 'PersonAvatar', 'PersonName', 'Avatar'],
    reason: 'Карточки Jira и запросов на изменение повторяют пару аватар и имя. Автор отчёта в JiraIssueView выводится текстом без обрезки и подсказки. Аватар Jira реализован отдельно и не показывает инициалы при ошибке загрузки.',
    plan: 'Сделано: PersonLabel в shared/ui (аватар через слот avatar, имя через PersonName с обрезкой и подсказкой). ChangeRequestView и JiraIssueView переведены, автор отчёта Jira теперь обрезается и имеет подсказку. Jira PersonAvatar только загружает адрес и отдаёт его общему PersonAvatar, поэтому при ошибке загрузки показываются инициалы. Исходный план: Jira PersonAvatar передаёт загруженный адрес в shared PersonAvatar. Выделить PersonLabel со слотом аватара. Заменить текст автора отчёта.',
  },
  {
    title: 'Оболочка палитры', target: 'PalettePanel', level: 'Composite', kind: 3, status: 'done', priority: 17,
    copy: [tpl(/<div class="overlay"[^>]*>\s*<div class="panel vr-sheet"/g)],
    reason: 'CommandPalette и SearchPalette дословно повторяют затемнение, панель 620 px, строку поиска 46 px, список и подвал, около 80 строк CSS в каждом. HotSwitcher рисует ту же панель иначе: 640 px, отступ 14vh, радиус lg и другое затемнение.',
    plan: 'Сделано: PalettePanel в shared/ui (затемнение, панель 620 px, строка поиска через слот search, подвал через слот footer, BackBar на телефоне, анимация palette). CommandPalette, SearchPalette и HotSwitcher переведены, HotSwitcher получил тот же размер, отступ, радиус, затемнение и анимацию. Около 190 строк CSS удалено. Исходный план: Выделить PalettePanel в shared/ui: label, placeholder и модель запроса через props, список и подвал через слоты, клавиши через события. Логику выбора оставить в виджетах.',
  },
  {
    title: 'Обёртка поля ввода', target: 'UiInput', base: 'UiInput', level: 'Composite', kind: 5, status: 'done', priority: 18,
    used: [tpl(/<UiInput\b[^>]*>/g)],
    demos: ['UiInput', 'VInputText'],
    reason: 'В приложении UiInput используется только как текстовое поле с focus(). Ветка VCheckbox нужна лишь галерее.',
    plan: 'Сделано: ветка с флажком удалена (ни одно место её не использует). UiInput теперь только VInputText с методом focus, 13 строк вместо 33. Исходный план: Удалить ветку флажка. После выделения PalettePanel оставить поле внутри него или заменить на VInputText.',
  },
  {
    title: 'Вложенные строки дерева', target: 'tree-row', base: 'VRowButton', level: 'Widgets', kind: 4, status: 'done', priority: 19,
    copy: [rule((sel, body) => sel.trim() === '.line' && has(body, 'height: max(28px, var(--vr-row-min))'))],
    used: [tpl(/<VRowButton\b[^>]*>/g)],
    demos: ['VRowButton', 'VRowList'],
    reason: 'EndedRow, ArchivedRow и ArchivedExternalRow повторяют строку 28 px и кнопки 22 px с показом при наведении. Отступ слева 24 px у двух и 20 px у третьей. Поведение строк различается.',
    plan: 'Сделано: общий storedRow.css (строка 28 px, кнопки 22 px, ошибка) подключён через <style scoped src> в EndedRow, ArchivedRow и ArchivedExternalRow. Отступ слева выровнен до 24 px. Поведение строк осталось в компонентах. Исходный план: Оставить три компонента. Строку и кнопку действия вынести в общий класс project-tree или слот trailing у VRowButton. Выровнять отступ.',
  },
  {
    title: 'Карточка в настройках', target: 'vr-card', level: 'Composite', kind: 3, status: 'done', priority: 20,
    copy: [rule((sel, body) => /\.card\b/.test(sel) && has(body, 'background: var(--vr-color-surface-muted)'))],
    reason: 'ConnectorsPanel, AiAccounts и ConnectorErrors рисуют одинаковую приглушённую карточку с радиусом lg.',
    plan: 'Сделано: класс .vr-card в components.css. ConnectorsPanel, AiAccounts и ConnectorErrors используют его, у ConnectorErrors свой отступ и теперь общая рамка. Исходный план: Добавить класс vr-card в components.css. Компонент не нужен.',
  },
  {
    title: 'Узкая боковая панель', target: 'sidebar narrow', base: 'SidePane', level: 'Layouts', kind: 5, status: 'keep', priority: 21,
    copy: [css(/@container [\w-]+ \(max-width: 195px\)/g)],
    used: [tpl(/<SidePane\b[^>]*>/g)],
    demos: ['SidePane'],
    reason: 'Порог 195 px повторён в пяти контейнерных запросах. CSS не позволяет взять его из переменной.',
    plan: 'Оставить: пять запросов меряют разные контейнеры (inbox, дерево файлов, список сессий, панель фильтров), ExplorerTree используется и вне боковой панели. Атрибут data-narrow через ResizeObserver добавил бы JS-код ради одной цифры, а CSS не умеет брать порог @container из переменной. Исходный план: Объявить один контейнер боковой панели и порог в одном месте. Вариант: SidePane выставляет data-narrow по ширине, а потомки используют этот атрибут.',
  },
  {
    title: 'Среда Tauri', target: 'isDesktop', level: 'Screens', kind: 2, status: 'done', priority: 22,
    copy: [js(/'__TAURI_INTERNALS__' in window/g)],
    reason: 'WorkspaceView определяет Tauri сам, хотя bridge.ts уже экспортирует isDesktop.',
    plan: 'Сделано: WorkspaceView использует isDesktop из bridge.ts. Исходный план: Импортировать isDesktop из bridge.ts. Определение ширины оставить в useIsPhone.',
  },
  {
    title: 'Импорт мимо kit', target: 'VMultiSelect', base: 'VMultiSelect', level: 'Primitives', kind: 2, status: 'done', priority: 23,
    copy: [js(/from '@ui\/kit'/g)],
    used: [tpl(/<MultiFilterSelect\b[^>]*\/>/g)],
    demos: ['VMultiSelect', 'MultiFilterSelect'],
    reason: 'shared/ui/kit.ts не экспортирует VMultiSelect, поэтому MultiFilterSelect импортирует @ui/kit напрямую.',
    plan: 'Сделано: VMultiSelect добавлен в shared/ui/kit.ts, MultiFilterSelect импортирует оттуда. Исходный план: Добавить VMultiSelect в shared/ui/kit.ts и поменять импорт.',
  },
  {
    title: 'Страницы коннекторов', target: 'ConnectorPage', base: 'ConnectorPage', level: 'Layouts', kind: 1, status: 'keep', priority: 24,
    used: [tpl(/<ConnectorPage\b[^>]*>/g)],
    reason: 'JiraView и ConfluenceView передают заголовок, параметры списка и содержимое через props и слоты.',
    plan: 'Оставить отдельные страницы. Общую шапку и панели менять в ConnectorPage.',
  },
  {
    title: 'Список и детали', target: 'vr-master-detail', css: 'packages/ui-kit/src/responsive.css:111–139', level: 'Layouts', kind: 1, status: 'keep', priority: 25,
    used: [tpl(/<div\b[^>]*class="[^"]*\bvr-master-detail\b[^"]*"[^>]*>/g)],
    reason: 'SettingsView, AgentsView, DiffView и ConnectorPage используют один адаптивный CSS. Панели и переходы различаются.',
    plan: 'Сохранить правило. Сравнить «Назад» и видимость панелей в Web, Tauri и мобильном Web.',
  },
  {
    title: 'Flex-раскладки', target: 'flex-stack', level: 'Layouts', kind: 5, status: 'keep', priority: 26,
    copy: [rule((sel, body) => has(body, 'display: flex') && has(body, 'flex-direction: column') && /gap: var\(--vr-space-[123]\)/.test(body) && body.split(';').filter(s => s.trim()).length <= 3)],
    reason: 'Колонка с gap повторяется в десятках файлов. Это базовая раскладка, а не визуальный паттерн. Класс-утилита сократит CSS, но разнесёт раскладку между шаблоном и стилем.',
    plan: 'Не объединять. Сокращать вместе с выделением компонентов из групп выше.',
  },
];

function hitsFor(item, matcher) {
  const text = item[matcher.scope];
  if (!text) return [];
  const base = item[offsets[matcher.scope]] ?? 1;
  const line = index => base + text.slice(0, index).split('\n').length - 1;
  if (matcher.re) return Array.from(text.matchAll(matcher.re), m => ({ line: line(m.index), code: m[0] }));
  return Array.from(text.matchAll(/([^{}]+)\{([^{}]*)\}/g), m => ({ m, sel: m[1].trim() }))
    .filter(({ m, sel }) => !sel.startsWith('@') && matcher.test(sel, m[2]))
    .map(({ m, sel }) => ({ line: line(m.index + m[0].indexOf(sel)), code: sel + ' {' + m[2].replace(/\s+/g, ' ') + '}' }));
}

export function shared(item) {
  return item.layer === 'kit' || item.layer === 'shared' || item.name === 'ConnectorPage';
}

export const marks = new Map();
for (const group of groups) {
  group.rows = [];
  for (const item of catalog) {
    if (item.name === 'Gallery') continue;
    const own = item.name === group.base || item.name === group.target;
    for (const [kind, list] of [['copy', own ? null : group.copy], ['used', group.used]]) {
      const hits = (list ?? []).flatMap(matcher => hitsFor(item, matcher))
        .filter((hit, i, all) => all.findIndex(h => h.line === hit.line) === i);
      if (!hits.length) continue;
      group.rows.push({ item, kind, hits });
      if (!marks.has(item)) marks.set(item, []);
      marks.get(item).push({ kind, target: group.target, hits });
    }
  }
  group.rows.sort((a, b) => a.kind.localeCompare(b.kind) || b.hits.length - a.hits.length || a.item.name.localeCompare(b.item.name));
  group.count = group.rows.filter(r => r.kind === 'copy').reduce((sum, row) => sum + row.hits.length, 0);
  group.usedCount = group.rows.filter(r => r.kind === 'used').reduce((sum, row) => sum + row.hits.length, 0);
}
groups.sort((a, b) => a.priority - b.priority);
