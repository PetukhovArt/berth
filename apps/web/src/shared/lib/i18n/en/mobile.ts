export const mobile = {
  back: 'Back',
  navLabel: 'Sections',
  commands: 'Commands',
  section: {
    inbox: 'Inbox',
    sessions: 'Sessions',
    reviews: 'Reviews',
    settings: 'Settings',
  },
  summary: {
    needYou: '{count} need you',
    running: '{count} running',
    reviews: '{count} waiting for your review',
    quiet: 'Nothing needs you',
  },
  runningLine: '{count} running · {names}',
  connected: 'Connected to berth',
  inboxEmpty: 'Nothing needs you right now.',
  terminalOnDesktop: 'The terminal stays open on desktop. Switch to Chat to continue here.',
  noChat: 'This session has no chat view. Open it on your computer to use its terminal.',
} as const;
