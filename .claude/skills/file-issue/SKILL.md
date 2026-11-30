---
name: file-issue
description: File a berth bug report or feature request as a GitHub issue. Use when asked to report a bug, file an issue or write up a request for berth.
---

# File a berth issue

The rules live in `docs/issues.md` (section Filing) and the forms in `.github/ISSUE_TEMPLATE/` (`bug.yml`, `feature.yml`). Read both first and follow them; this file only orders the steps.

1. Search open and closed issues for the same defect or request: `gh issue list -R PetukhovArt/berth --state all --search "<keywords>"`. On a match, stop and point to it, with a comment only if the user asks.
2. Pick the form: `bug.yml` when berth did something wrong, `feature.yml` for a gap or a change.
3. Write the title as `<area>: <what happened>`, with the area prefix as `docs/issues.md` describes.
4. Write the body to a file with the form's headings.
   - Bug: how to reproduce (steps), what happened (actual), expected, and the environment fields the form asks for (version, where, OS, Agent).
   - Request: the problem, the change you propose, and acceptance criteria that tell when it is done. One problem per issue.
5. Replace private names, paths, ids, merge request numbers and task keys with placeholders. The repository is public. Paste output and logs as is otherwise.
6. Show the draft. Run `gh issue create` (command in `docs/issues.md`, with `-R` and the labels the form sets) only when the user explicitly asks to publish.

Needs only `gh` and the repository files. No berth runtime is required: get the version from `berth --version` when berth is installed, or from the commit.
