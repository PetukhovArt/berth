import { inject, provide, type InjectionKey, type Ref } from 'vue';

const attentionCount: InjectionKey<Readonly<Ref<number>>> = Symbol('phoneAttentionCount');

export function providePhoneAttentionCount(count: Readonly<Ref<number>>): void {
  provide(attentionCount, count);
}

export function usePhoneAttentionCount() {
  return inject(attentionCount);
}
