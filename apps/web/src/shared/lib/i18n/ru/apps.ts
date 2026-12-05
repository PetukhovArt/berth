import type { Translation } from '../types';
import type { apps as en } from '../en/apps';

export const apps: Translation<typeof en> = {
  title: 'Apps',
  action: { open: 'Открыть App…' },
  reload: 'Перезагрузить',
  opening: 'Открываем App…',
  sandbox: 'Работает в песочнице: до Berth доходит только через App Bridge.',
  stalled: 'App не запустился за 5 с.',
  badCall: 'В вызове инструмента нет имени инструмента',
  badLink: 'App может открывать только ссылки http и https',
  may: 'Может: {list}',
  mayNothing: 'Может: ничего',
  permission: {
    sessionsRead: 'читать ваши сессии',
    channelsRead: 'читать каналы',
    channelsPost: 'писать в каналы',
    rulesRead: 'читать правила и их запуски',
    rulesWrite: 'запускать ваши личные правила',
  },
  scope: {
    personal: 'Личный',
    workspace: 'Workspace {id}',
    org: 'Организация',
    default: 'По умолчанию',
  },
  empty: {
    text: 'Apps пока нет. Попросите агента сделать App:',
    ask: 'Сделай App, который показывает мои сессии, ждущие меня, и запусти berth apps publish.',
    copy: 'Копировать',
  },
};
