import { defineComponent, h } from 'vue';
import Dialog from 'primevue/dialog';

const closeButton = { severity: 'secondary', size: 'small' };

const closeIcon = () =>
  h(
    'svg',
    {
      width: 16,
      height: 16,
      viewBox: '0 0 24 24',
      fill: 'none',
      stroke: 'currentColor',
      'stroke-width': 2,
      'stroke-linecap': 'round',
      'aria-hidden': 'true',
      focusable: 'false',
    },
    [h('path', { d: 'm18 6-12 12M6 6l12 12' })],
  );

const Wrapped = defineComponent({
  name: 'VDialog',
  inheritAttrs: false,
  setup(_, { attrs, slots }) {
    return () => {
      const { closeButtonProps, 'close-button-props': kebabCloseButtonProps, ...forward } = attrs;
      const customIcon = forward.closeIcon ?? forward['close-icon'];
      return h(
        Dialog,
        { ...forward, closeButtonProps: { ...closeButton, ...((closeButtonProps ?? kebabCloseButtonProps) as object | undefined) } },
        !slots.closeicon && !customIcon ? { ...slots, closeicon: closeIcon } : slots,
      );
    };
  },
});

export const VDialog = Wrapped as unknown as typeof Dialog;
