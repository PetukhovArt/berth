import { inject, provide, type InjectionKey, type Ref } from 'vue';
import type { Provider } from '../../../shared/api/providers';

type ProjectScope = {
  projectProviders: Readonly<Ref<readonly Provider[]>>;
  personalMachine: Readonly<Ref<string | null>>;
};

const PROJECT_SCOPE: InjectionKey<ProjectScope> = Symbol('factory-project');

export function provideProjectScope(scope: ProjectScope): void {
  provide(PROJECT_SCOPE, scope);
}

export function useProjectScope(): ProjectScope | undefined {
  return inject(PROJECT_SCOPE);
}
