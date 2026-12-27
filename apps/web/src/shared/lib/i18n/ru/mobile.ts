import type { Translation } from '../types';
import type { mobile as en } from '../en/mobile';

export const mobile: Translation<typeof en> = {
  back: 'Назад',
  addProjectTo: 'Добавить проект в «{name}»',
  noProjects: 'Пока нет проектов',
  removeProject: 'Убрать «{name}» из Berth? Активные сессии проекта остановятся. Файлы останутся на диске.',
  navLabel: 'Разделы',
  navAttention: 'Разделы, элементов во входящих: {count}',
  listCount: '{label} ({count})',
  filteredCount: '{shown}/{total}',
  commands: 'Команды',
  section: {
    inbox: 'Входящие',
    sessions: 'Сессии',
    reviews: 'Ревью',
    settings: 'Настройки',
  },
  summary: {
    needYou: 'ждут вас: {count}',
    running: 'работают: {count}',
    reviews: 'ждут вашего ревью: {count}',
    quiet: 'Ничего не ждёт вас',
  },
  runningLine: 'работают: {count} · {names}',
  connected: 'Подключено к berth',
  inboxEmpty: 'Сейчас ничего не ждёт вас.',
  terminalOnDesktop: 'Терминал остаётся открыт на компьютере. Чтобы продолжить здесь, переключитесь на чат.',
  noChat: 'У этой сессии нет чата. Откройте её на компьютере, чтобы работать в терминале.',
};
