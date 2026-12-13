import assert from 'node:assert/strict';
import { test } from 'node:test';
import { hasDotReviewerKey, newTarget, readChain, readPreReview, readPreReviewExecutor, setPreReview, writeChain } from '../src/features/edit-router/model/routeTargets';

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

test('Dot can be chosen without a key and does not change the stored CLI fallback', () => {
  const config = {
    fallback: ['codex::high'],
    factory: { stages: { pre_review: ['claude:sonnet:high'] }, future_setting: { enabled: true } },
  };
  assert.equal(readPreReviewExecutor(config), undefined);
  const external = setPreReview(config, readPreReview(config), 'dot');
  assert.equal(readPreReviewExecutor(external), 'dot');
  assert.equal(hasDotReviewerKey(external), false);
  assert.deepEqual(external, {
    ...config,
    factory: { ...config.factory, pre_review_executor: 'dot' },
  });
  const cli = setPreReview(external, readPreReview(external), 'cli');
  assert.deepEqual(cli, { ...config, factory: { ...config.factory, pre_review_executor: 'cli' } });
});

test('settings preserve a future executor and only report whether the Dot key is configured', () => {
  const config = {
    factory: { pre_review_executor: 'future', dot_reviewer_public_key: 'configured-key', future: 'keep' },
  };
  assert.equal(readPreReviewExecutor(config), undefined);
  assert.equal(hasDotReviewerKey(config), true);
  assert.equal(hasDotReviewerKey({ factory: { dot_reviewer_public_key: '  ' } }), false);
  assert.deepEqual(setPreReview(config, [], readPreReviewExecutor(config)), config);
});
