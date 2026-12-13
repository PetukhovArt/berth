import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readExternalReviewer, newTarget, readChain, readPreReview, readPreReviewExecutor, setPreReview, writeChain } from '../src/features/edit-router/model/routeTargets';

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

test('An external reviewer can be chosen without a key and does not change the stored CLI fallback', () => {
  const config = {
    fallback: ['codex::high'],
    factory: { stages: { pre_review: ['claude:sonnet:high'] }, future_setting: { enabled: true } },
  };
  assert.equal(readPreReviewExecutor(config), undefined);
  const external = setPreReview(config, readPreReview(config), 'external');
  assert.equal(readPreReviewExecutor(external), 'external');
  assert.deepEqual(readExternalReviewer(external), { label: null, keyConfigured: false });
  assert.deepEqual(external, {
    ...config,
    factory: { ...config.factory, pre_review_executor: 'external' },
  });
  const cli = setPreReview(external, readPreReview(external), 'cli');
  assert.deepEqual(cli, { ...config, factory: { ...config.factory, pre_review_executor: 'cli' } });
});

test('the external reviewer label is tied to a trusted id; the key is not exposed', () => {
  const config = {
    factory: {
      pre_review_executor: 'external',
      external_reviewer_id: 'team-reviewer',
      external_reviewer_name: ' Team reviewer ',
      external_reviewer_public_key: 'configured-key',
    },
  };
  assert.deepEqual(readExternalReviewer(config), { label: 'Team reviewer', keyConfigured: true });
  assert.deepEqual(readExternalReviewer({ factory: { ...config.factory, external_reviewer_name: ' ' } }), {
    label: 'team-reviewer', keyConfigured: true,
  });
  assert.deepEqual(readExternalReviewer({ factory: { external_reviewer_name: 'Untrusted name', external_reviewer_public_key: 'key' } }), {
    label: null, keyConfigured: false,
  });
  assert.deepEqual(readExternalReviewer({ factory: { ...config.factory, external_reviewer_public_key: ' ', dot_reviewer_public_key: 'legacy' } }), {
    label: 'Team reviewer', keyConfigured: false,
  });
  assert.deepEqual(setPreReview(config, [], readPreReviewExecutor(config)), config);
});

test('legacy Dot is readable without rewriting the legacy fields; unknown executors also survive', () => {
  const legacy = { factory: { pre_review_executor: 'dot', dot_reviewer_public_key: 'legacy-key' } };
  assert.equal(readPreReviewExecutor(legacy), 'external');
  assert.deepEqual(readExternalReviewer(legacy), { label: null, keyConfigured: false });
  assert.deepEqual(setPreReview(legacy, [], readPreReviewExecutor(legacy)), legacy);
  const config = { factory: { pre_review_executor: 'future', future: 'keep' } };
  assert.equal(readPreReviewExecutor(config), undefined);
  assert.deepEqual(setPreReview(config, [], readPreReviewExecutor(config)), config);
});
