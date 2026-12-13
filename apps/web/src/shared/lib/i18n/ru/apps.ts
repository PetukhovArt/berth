import type { Translation } from '../types';
import type { apps as en } from '../en/apps';

export const apps: Translation<typeof en> = {
  title: 'Apps',
  action: { open: 'Открыть App…' },
  reload: 'Перезагрузить',
  remove: 'Удалить App',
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
  fork: {
    action: 'Сделать форк',
    hint: 'Скопировать этот App по умолчанию в ваши Apps, чтобы менять его',
  },
  rebase: {
    behind: 'App {name} по умолчанию изменился после вашего форка.',
    action: 'Перенести правки',
    running: 'Переносим ваш форк на новый {name}…',
    done: 'Форк перенесён на новый {name}.',
    conflicts: 'Перенос остановился на конфликтах: размеченные файлы лежат в {dir}.',
    resolve: 'Решить с агентом',
    prompt: 'Перенос моего форка App `{name}` остановился на конфликтах. В {dir} файл index.html содержит маркеры конфликтов (yours, base, default), рядом лежат base.html и default.html. Разреши конфликты в index.html, сохранив мои правки и новый App по умолчанию, затем запусти `berth apps publish {dir}`.',
  },
  empty: {
    text: 'Apps пока нет. Попросите агента сделать App:',
    ask: 'Сделай App, который показывает мои сессии, ждущие меня, и запусти berth apps publish.',
    copy: 'Копировать',
  },
};
