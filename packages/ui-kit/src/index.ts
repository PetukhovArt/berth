import { watchEffect, type App } from 'vue';
import PrimeVue, { usePrimeVue, type PrimeVueLocaleAriaOptions, type PrimeVueLocaleOptions } from 'primevue/config';
import Aura from '@primeuix/themes/aura';
import { definePreset } from '@primeuix/themes';
import { inkScale } from '@ui/tokens';
import '@fontsource-variable/wix-madefor-text';
import './fonts.css';
import '@ui/tokens/light.css';
import '@ui/tokens/dark.css';
import '@ui/tokens/motion.css';
import '@ui/tokens/font-scope.css';
import './overlays.css';
import './responsive.css';
import './button.css';
import './components.css';
import { installMotion } from './motion';
import { installViewport } from './viewport';
import { selectFilterTexts } from './optionFilter';
import InputText from 'primevue/inputtext';
import Message from 'primevue/message';
import MultiSelect from 'primevue/multiselect';
import Textarea from 'primevue/textarea';
import { withControlSize } from './sized';

export const DARK_CLASS = 'vr-dark';

const v = (name: string) => `var(--vr-${name})`;

const surfaceInk = 'var(--vr-color-surface-text, var(--vr-color-text))';
const surfaceDetail = 'var(--vr-color-surface-fg-muted, var(--vr-color-text-muted))';
const mutedSurfaceInk = 'var(--vr-color-surface-muted-text, var(--vr-color-text))';
const raisedSurfaceInk = 'var(--vr-color-surface-raised-text, var(--vr-color-text))';
const overlay = { background: v('color-surface-raised'), borderColor: v('color-border'), color: raisedSurfaceInk, shadow: v('shadow-popover') };

const scheme = {
  surface: inkScale,
  primary: { color: v('color-accent'), contrastColor: v('color-accent-contrast'), hoverColor: v('color-accent'), activeColor: v('color-accent') },
  highlight: { background: v('color-surface-muted'), focusBackground: v('color-surface-muted'), color: mutedSurfaceInk, focusColor: mutedSurfaceInk },
  formField: {
    background: v('color-surface'),
    disabledBackground: v('color-surface-muted'),
    filledBackground: v('color-surface-muted'),
    filledFocusBackground: v('color-surface'),
    borderColor: v('color-border-control'),
    hoverBorderColor: v('color-text-muted'),
    focusBorderColor: v('color-accent'),
    color: surfaceInk,
    placeholderColor: surfaceDetail,
    floatLabelColor: surfaceDetail,
    iconColor: surfaceDetail,
  },
  text: { color: v('color-text'), hoverColor: v('color-text'), mutedColor: v('color-text-muted'), hoverMutedColor: v('color-text') },
  content: { background: v('color-surface'), hoverBackground: v('color-surface-muted'), borderColor: v('color-border'), color: surfaceInk, hoverColor: mutedSurfaceInk },
  overlay: { select: overlay, popover: overlay, modal: overlay },
  list: { option: { focusBackground: v('color-surface-muted'), selectedBackground: v('color-surface-muted'), selectedFocusBackground: v('color-surface-muted'), color: raisedSurfaceInk, focusColor: mutedSurfaceInk, selectedColor: mutedSurfaceInk, selectedFocusColor: mutedSurfaceInk } },
  navigation: { item: { focusBackground: v('color-surface-muted'), activeBackground: v('color-surface-muted'), color: v('color-text'), focusColor: mutedSurfaceInk, activeColor: mutedSurfaceInk } },
};

const dangerButton = {
  background: v('btn-danger'),
  hoverBackground: `color-mix(in srgb, ${v('btn-danger')} 88%, transparent)`,
  activeBackground: `color-mix(in srgb, ${v('btn-danger')} 76%, transparent)`,
  borderColor: v('btn-danger'),
  hoverBorderColor: v('btn-danger'),
  activeBorderColor: v('btn-danger'),
  color: v('btn-danger-text'),
  hoverColor: v('btn-danger-text'),
  activeColor: v('btn-danger-text'),
  focusRing: { color: v('btn-danger'), shadow: 'none' },
};

const outlineToken = (token: string, stockShade: number) => `var(--vr-button-outline-${token}, var(--p-surface-${stockShade}))`;
const secondaryButton = {
  background: outlineToken('surface', 100),
  hoverBackground: outlineToken('hover-surface', 200),
  activeBackground: outlineToken('active-surface', 300),
  borderColor: outlineToken('border', 300),
  hoverBorderColor: outlineToken('hover-border', 300),
  activeBorderColor: outlineToken('hover-border', 400),
  color: outlineToken('text', 600),
  hoverColor: `var(--vr-button-outline-hover-text, ${outlineToken('text', 700)})`,
  activeColor: `var(--vr-button-outline-active-text, ${outlineToken('text', 800)})`,
};

const darkPrimaryButton = {
  ...secondaryButton,
  color: 'var(--vr-color-surface-muted-text, var(--vr-button-outline-text))',
  background: v('button-outline-primary-surface'),
  borderColor: v('button-outline-primary-border'),
};

const darkDangerButton = {
  ...dangerButton,
  background: v('button-outline-danger-surface'),
  hoverBackground: v('button-outline-danger-hover-surface'),
  activeBackground: v('button-outline-danger-active-surface'),
  borderColor: v('button-outline-danger-border'),
  color: v('button-outline-danger-text'),
  hoverColor: v('button-outline-danger-text'),
  activeColor: v('button-outline-danger-text'),
};

const linkButton = { color: v('color-link'), hoverColor: v('color-link'), activeColor: v('color-link') };

const outlinedBorder = { primary: { borderColor: v('color-border-control') }, secondary: { borderColor: v('color-border-control') } };

const tint = (token: string, share: number) => `color-mix(in srgb, ${v(token)} ${share}%, white)`;
const shade = (token: string, share: number) => `color-mix(in srgb, ${v(token)} ${share}%, black)`;

const palette = (token: string) => ({
  50: tint(token, 8),
  100: tint(token, 16),
  200: tint(token, 30),
  300: tint(token, 55),
  400: v(token),
  500: v(token),
  600: shade(token, 85),
  700: shade(token, 70),
  800: shade(token, 55),
  900: shade(token, 40),
  950: shade(token, 25),
});

const success = palette('color-success');
const danger = palette('color-danger');
const warn = palette('status-feedback');
const info = palette('status-running');
const help = palette('status-unseen');

const BerthPreset = definePreset(Aura, {
  primitive: {
    borderRadius: { none: '0', xs: '4px', sm: v('radius-sm'), md: v('radius-md'), lg: v('radius-lg'), xl: v('radius-xl') },
    green: success,
    emerald: success,
    red: danger,
    orange: warn,
    yellow: warn,
    amber: warn,
    sky: info,
    blue: info,
    purple: help,
  },
  semantic: {
    transitionDuration: v('motion-base'),
    primary: inkScale,
    focusRing: { color: v('color-accent') },
    colorScheme: { light: scheme, dark: scheme },
  },
  components: {
    toggleswitch: { root: { slideDuration: v('motion-base') }, colorScheme: { light: { root: { background: v('color-border-control'), hoverBackground: v('color-text-muted') } } } },
    tag: { root: { fontSize: v('font-size-xs'), fontWeight: '500', padding: '1px 8px' } },
    togglebutton: { root: { sm: { fontSize: v('font-size-label'), padding: '2px' } }, content: { sm: { padding: '2px 0.75rem' } } },
    tooltip: {
      root: { maxWidth: '20rem', padding: '4px 8px', borderRadius: v('radius-md'), shadow: v('shadow-popover') },
      colorScheme: { light: { root: { background: v('color-surface-raised'), color: v('color-text') } }, dark: { root: { background: v('color-surface-raised'), color: v('color-text') } } },
    },
    tabs: {
      tablist: { background: 'transparent', borderColor: v('color-border') },
      tab: {
        background: 'transparent',
        hoverBackground: 'transparent',
        activeBackground: 'transparent',
        borderColor: 'transparent',
        hoverBorderColor: 'transparent',
        activeBorderColor: v('color-text'),
        color: v('color-text-muted'),
        hoverColor: v('color-text'),
        activeColor: v('color-text'),
        padding: '0 0 6px 0',
        fontWeight: '400',
        gap: v('space-2'),
      },
      tabpanel: { background: 'transparent', color: v('color-text'), padding: '0' },
      activeBar: { height: '1.5px', bottom: '-1px', background: v('color-text') },
    },
    progressbar: { root: { height: '6px', background: v('color-surface-muted') }, value: { background: v('color-text') } },
    badge: {
      root: { fontSize: v('font-size-2xs'), fontWeight: '600', minWidth: '1.5em', height: '1.5em', padding: '0 0.4em' },
      sm: { fontSize: v('font-size-2xs'), minWidth: '1.45em', height: '1.45em' },
      colorScheme: { light: { secondary: { background: v('color-text-muted'), color: v('color-surface') } } },
    },
    checkbox: { root: { borderColor: v('color-text-subtle'), checkedHoverBackground: v('color-accent'), checkedHoverBorderColor: v('color-accent') } },
    button: {
      root: { borderRadius: v('radius-md'), gap: '6px', paddingX: '10px', paddingY: '4px', iconOnlyWidth: '32px', sm: { fontSize: 'calc(var(--vr-font-size-root) * 0.8)', paddingX: '10px', paddingY: '3px', iconOnlyWidth: '28px' } },
      colorScheme: {
        light: { root: { danger: dangerButton, secondary: secondaryButton }, outlined: { ...outlinedBorder, danger: { color: '{red.600}' } }, text: { danger: { color: '{red.600}' } }, link: linkButton },
        dark: { root: { primary: darkPrimaryButton, secondary: secondaryButton, danger: darkDangerButton }, outlined: { primary: secondaryButton, secondary: secondaryButton }, link: linkButton },
      },
    },
  },
});

export type KitLocale = Partial<Omit<PrimeVueLocaleOptions, 'aria'>> & { aria?: Partial<PrimeVueLocaleAriaOptions>; filterPlaceholder?: string; filterCount?: string };

export function installUiKit(app: App, locale: () => KitLocale): void {
  app.use(PrimeVue, { theme: { preset: BerthPreset, options: { darkModeSelector: `.${DARK_CLASS}` } } });
  const { config } = app.runWithContext(usePrimeVue);
  if (config.zIndex) {
    config.zIndex.modal = 2000;
    config.zIndex.tooltip = 2100;
  }
  const defaults = config.locale;
  if (defaults)
    watchEffect(() => {
      const { aria, filterPlaceholder, filterCount, ...strings } = locale();
      selectFilterTexts.placeholder = filterPlaceholder ?? '';
      selectFilterTexts.count = filterCount ?? '';
      config.locale = { ...defaults, ...strings, aria: { ...defaults.aria, ...aria } };
    });
  installMotion(app);
  installViewport();
}

export { setMotionEnabled, isMotionEnabled } from './motion';
export { useIsPhone } from './viewport';

export { VButton } from './Button';
export { default as VIconButton } from './IconButton.vue';
export { default as VNavIconButton } from './NavIconButton.vue';
export const VInputText = withControlSize(InputText, 'VInputText');
export const VTextarea = withControlSize(Textarea, 'VTextarea');
export const VMultiSelect = withControlSize(MultiSelect, 'VMultiSelect');
export { VSelect } from './Select';
export { default as VTag } from 'primevue/tag';
export const VMessage = withControlSize(Message, 'VMessage');
export { default as VToggleSwitch } from 'primevue/toggleswitch';
export { VDialog } from './Dialog';
export { default as VContextMenu } from 'primevue/contextmenu';
export { default as VPopover } from 'primevue/popover';
export { default as VPickerPopover } from './PickerPopover.vue';
export { default as VChipGroup } from './ChipGroup.vue';
export { default as VToggleButton } from 'primevue/togglebutton';
export { default as VBadge } from './Badge.vue';
export { default as VCheckbox } from './Checkbox.vue';
export { default as VProgressBar } from './ProgressBar.vue';
export { default as VTabs } from './Tabs.vue';
export { default as VSelectButton } from './SelectButton.vue';
export { default as VMenu } from './Menu.vue';
export { default as VListbox } from './Listbox.vue';
export { default as VRowButton } from './RowButton.vue';
export { default as VRowList } from './RowList.vue';
export { default as VEmptyState } from './EmptyState.vue';
export { default as VMiddleTruncate } from './MiddleTruncate.vue';
export { vTooltip } from './Tooltip';
