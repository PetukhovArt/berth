import { inject, provide, type InjectionKey } from 'vue';

const SELECT_RULE: InjectionKey<(key: string) => void> = Symbol('select-rule');

export function provideSelectRule(select: (key: string) => void): void {
  provide(SELECT_RULE, select);
}

export function useSelectRule(): (key: string) => void {
  return inject(SELECT_RULE, () => undefined);
}
