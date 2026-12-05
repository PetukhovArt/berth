import type { Translation } from '../types';
import type { access as en } from '../en/access';

export const access: Translation<typeof en> = {
  paidBy: {
    label: 'Кто платит',
    personal: 'Ваш собственный вход',
    personalMeta: 'ваша подписка или API-ключ на этой машине',
    gatewayMeta: 'gateway · команда',
    serviceMeta: 'service account · команда',
    workspaceDefault: 'по умолчанию в Workspace',
    personalOff: 'Организация не разрешает агентам ваш собственный вход',
    personalOffIn: 'Workspace {workspace} не разрешает агентам ваш собственный вход',
  },
};
