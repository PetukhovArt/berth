<template>
  <details class="audit">
    <summary>Разбор UI · 21 декабря 2026</summary>
    <p>Примеры используют компоненты Berth и демонстрационные данные. Кнопки не запускают сессии. У MobileNav выбор раздела локальный. Однотипные поля могут показывать общее значение. Снимите «Только примеры», чтобы увидеть все файлы Vue, их шаблоны и связи. Список включает служебные экраны и не доказывает использование в релизе.</p>
    <h3>1 · Переключатель на сенсорном экране</h3>
    <p>Поле ввода VToggleSwitch занимало 18 × 18 px. Теперь оно покрывает всю дорожку 40 × 24 px. Для проверки нажмите по очереди на правую и левую части переключателя.</p>
    <code>packages/ui-kit/src/responsive.css:245,278–281 → index.ts:216 → primevue/toggleswitch/ToggleSwitch.vue:3–22,50–54 · widgets/rule-canvas/ui/RuleSwitch.vue:20 · widgets/factory-panel/ui/FactorySettings.vue:84–85</code>
    <h3>2 · Подпись флажка</h3>
    <p>В режиме phone с сенсорным вводом высота области нажатия подписи VCheckbox увеличена с 20 до 40 px. Размер самого флажка сохранён.</p>
    <code>packages/ui-kit/src/responsive.css:12–17,272–276 · Checkbox.vue:14–16 · components.css:46–54</code>
    <h3>3 · Ширина, способ ввода и среда запуска</h3>
    <p>Desktop загружает web/dist. При ширине до 699 px или высоте до 499 px с грубым указателем включается phone. На ширине 700 px мышь оставляет wide. В phone вместо Sidebar используются PhoneHeader и MobileNav. Положение навигации зависит от ориентации. Заголовок Tauri зависит от среды запуска. Условия совместимы, поэтому узкое окно desktop стоит проверить отдельно.</p>
    <p>Селектор сверху меняет ширину iframe. Он не включает сенсорный ввод, системные отступы или Tauri. Для сравнения выберите 699 и 700 px. Для проверки области нажатия используйте эмуляцию сенсорного ввода.</p>
    <code>apps/desktop/src-tauri/tauri.conf.json:7–8 · packages/ui-tokens/tokens/primitive.json:31 → src/index.ts:9 → packages/ui-kit/src/viewport.ts:14–20 → apps/web/src/app/ui/WorkspaceView.vue:35–36,84–100,140–157 · widgets/mobile-nav/ui/MobileNav.vue:48–63</code>
    <h3>4 · Где менять интерфейс</h3>
    <p>Цвет и шкала размеров живут в ui-tokens. Общие состояния и стили PrimeVue — в ui-kit. Повторяемые составные элементы Berth — в shared/ui. Данные и сценарии остаются в entities, features, widgets и pages. Сначала сравните изолированный пример с экраном. Если дефект виден только внутри конкретной панели, проверьте её сетку, ограничения ширины и локальные стили.</p>
    <p>VMultiSelect отсутствует в общем экспорте приложения. MultiFilterSelect импортирует его напрямую. Стоит выбрать один путь и убрать исключение. Определение Tauri также повторено в оболочке и в bridge. Лучше оставить один источник признака среды, сохранив отдельное определение ширины.</p>
    <code>packages/ui-kit/src/index.ts:189–212 → apps/web/src/shared/ui/kit.ts:1 · MultiFilterSelect.vue:3,35 → widgets/project-tree/ui/SessionViewControls.vue:100–102 · apps/web/src/bridge.ts:6–8,81–82 · app/ui/WorkspaceView.vue:35,84</code>
  </details>
</template>

<style scoped>
.audit { margin:14px 16px 0; max-width:860px; line-height:1.55 }
summary { font-weight:600; cursor:pointer }
code { color:var(--vr-color-text-muted); font-size:var(--vr-font-size-xs) }
</style>
