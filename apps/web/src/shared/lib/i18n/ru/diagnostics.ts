import type { Translation } from '../types';
import type { diagnostics as en } from '../en/diagnostics';

export const diagnostics: Translation<typeof en> = {
  sendSetting: {
    label: 'Отправка отчётов через GitHub',
    description: 'Устаревшая настройка. Berth больше не отправляет отчёты диагностики в GitHub.',
  },
};
