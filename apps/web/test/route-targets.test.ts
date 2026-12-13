import assert from 'node:assert/strict';
import { test } from 'node:test';
import { newTarget, readChain, readPreReview, setPreReview, writeChain } from '../src/features/edit-router/model/routeTargets';

test('pre-review saves its ordered provider, model and effort without changing Verify routes', () => {
  const config = {
    mode: 'auto',
    fallback: ['codex::high'],
    factory: {
      stages: { pre_review: ['claude:sonnet:high', 'antigravity::medium'], verify: ['codex::high'] },
      roles: { 'jig:verifier': ['codex::high'] },
    },
  };
  const chain = readPreReview(config);
  assert.deepEqual(setPreReview(config, chain), config);
  assert.deepEqual(writeChain(readChain(config.fallback)), config.fallback);
  chain[0] = newTarget('codex');
  assert.deepEqual(setPreReview(config, chain), {
    ...config,
    factory: { ...config.factory, stages: { ...config.factory.stages, pre_review: ['codex', 'antigravity::medium'] } },
  });
});

test('removing the last pre-review target restores fallback inheritance', () => {
  assert.deepEqual(setPreReview({ fallback: ['codex'], factory: { stages: { pre_review: ['claude'] } } }, []), {
    fallback: ['codex'],
  });
});
