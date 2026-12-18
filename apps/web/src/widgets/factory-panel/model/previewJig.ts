import type { Profile, Step } from './previewGraph';

type Stage = readonly [id: string, role: string, ...skills: string[]];

const stages: Record<Profile, Partial<Record<Step, Stage>>> = {
  Lite: {
    plan: ['lite-plan', 'lite-planner', 'worker'],
    implement: ['lite-implement', 'lite-implementer', 'worker'],
    review: ['lite-pre-review', 'lite-reviewer', 'worker'],
    env: ['lite-env-ready', 'lite-env-ready', 'worker', 'jig-slots'],
    verify: ['lite-verify', 'lite-verifier', 'worker', 'prove'],
  },
  Full: {
    triage: ['triage', 'triage', 'worker', 'design'],
    plan: ['plan', 'planner', 'worker', 'design', 'domain-model', 'to-gherkin'],
    examine: ['examine', 'examiner', 'worker', 'to-gherkin'],
    implement: ['implement', 'implementer', 'worker', 'design', 'do-less', 'code', 'tests', 'prove'],
    review: ['pre-review', 'review-runner', 'worker', 'jig-review'],
    env: ['env-ready', 'env-ready', 'worker', 'jig-slots'],
    verify: ['verify', 'verifier', 'worker', 'prove'],
  },
};

export function jigStage(profile: Profile, step: Step) {
  const stage = stages[profile][step];
  if (!stage) return;
  const [id, role, ...skills] = stage;
  const steps = role === 'review-runner'
    ? ['01-prepare', '02-rules', '04-finders', '05-verify', '06-rank', '08-output']
    : [];
  return { id, role: `jig:${role}`, report: `schema/reports/${role}.schema.json`, skills, steps };
}
