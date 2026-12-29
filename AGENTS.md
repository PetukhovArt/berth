# Berth

Berth runs coding agents on your own machines. Solo users get an embedded hub.
Use the [product vision](https://github.com/PetukhovArt/berth/wiki/VISION.md) to guide design decisions.

## Development

- Never connect a fresh build to the live daemon. Use `make dev` on Unix or `powershell -ExecutionPolicy Bypass -File scripts\dev.ps1` on Windows for a separate runtime directory and database.

## Git and CI

- Work on `main`. Once the user accepts the work, commit and push only your changes.
- After pushing, run `gh run watch <id> --exit-status` in the background. Wait for CI and fix failures before starting another task.

## Documentation and releases

- Keep details in `docs/`. Regenerate `docs/cli.md` with `BERTH_DOCS_BLESS=1 cargo test -p berth cli_docs_match_code` and update `docs/configuration.md` for new settings in the same commit.
- Add one line per user-visible change under `## Unreleased` in `CHANGELOG.md`. Sort by `Added`, `Changed`, `Fixed`, `Removed`. Prefix Windows-only entries with `Windows: `.
- Bump the version manually only when the user explicitly requests an extra release.

## UI and motion

- Source durations and easings from `packages/ui-tokens/tokens/motion.json` (`--vr-motion-*`) and animate `transform`/`opacity` only, so `prefers-reduced-motion` and the `ui.animations` toggle (`.vr-reduce-motion`) collapse transitions automatically.
- Choose the existing primitive by change type: `v-auto-animate` for list/container reflows (`packages/ui-kit/src/motion.ts`), `withViewTransition` for view/detail swaps (`apps/web/src/shared/ui/motion/motion.ts`), and `packages/ui-kit/src/overlays.css` patterns for overlays; gate any JS-driven animation (e.g. WAAPI) on `isMotionEnabled()`.
- Keep exits shorter than enters and commit target state directly so rapid interactions cancel prior motion safely (never gate state on `animationend`/`transitionend`).
- Check every new animated state with both `ui.animations` on and off.
