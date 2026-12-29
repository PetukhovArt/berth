import { expect, test } from 'vitest';
import { chatBlocks } from '../apps/web/src/widgets/conversation/model/chatBlocks.ts';

test('compact indexes stay out of chat turns and quoted examples stay visible', () => {
  const index = '[verbatim-compact: L3 index | 30 calls folded; their full text and outputs (162195 chars) saved to C:/test/compact-offload/check/turn-toolu_demo.txt; @L<n> is the line there, Read it with offset n]\nRan: echo demo\nFetched (rerun for the current state): demo';
  const stage = "[claude-compact: L3 stage fold | the stage's calls and narration are cut; full stage (4200 chars) saved to /home/a/.claude/compact-offload/check/stage-toolu_demo.txt; Read it if needed]\nRead:\n- demo";
  const message = { role: 'assistant', tool: null, at: null };
  const example = '~~~text\n' + index + '\n~~~';
  const history = [
    { ...message, key: 'prompt', role: 'user', text: 'Explain\n' + index },
    { ...message, key: 'answer', text: 'Done\n' + index, acpAnswerFragment: true },
    { ...message, key: 'fold', role: 'user', text: index },
    { ...message, key: 'stage', text: stage },
    { ...message, key: 'example', text: example },
    { ...message, key: 'mixed', text: index + '\n\nUseful\n' + index.replace('<n>', '') + '\nNoted on the way:\n- demo\nReplied:\ndemo' },
    { ...message, key: 'tool', text: index, tool: 'Read' },
  ];
  const blocks = chatBlocks(history);
  expect(blocks.map((block) => block.key)).toEqual(['prompt', 'answer:turn', 'answer', 'example', 'mixed', 'tool:tools']);
  expect(blocks[2].message.text).toBe('Done');
  expect(blocks[3].message.text).toBe(example);
  expect(blocks[4].message.text).toBe('Useful');
  expect(history[1].text).toBe('Done\n' + index);
});
