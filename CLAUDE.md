# Notes for working on filament-manager

## Git and privacy (read before committing or pushing)

- **Only the GitHub noreply address may appear on GitHub:** `4441007+OddmarDam@users.noreply.github.com`,
  as author, committer and tagger. Never a personal email address. A clone made for GitHub work should
  have `git config user.email 4441007+OddmarDam@users.noreply.github.com`; check `git config user.email`
  before the first commit on a new machine.
- Turn on the guard once per clone: `git config core.hooksPath .githooks`. The pre-push hook refuses a
  push to GitHub that contains another email, or the local `main` branch.
- Two remotes: `github` (public) and `origin` (the private NAS). The NAS `main` keeps the full private
  history; GitHub's `main` is the local `public` branch. Never push local `main` to GitHub: cherry-pick
  onto `public` and `git push github public:main`.
- When cherry-picking onto `public`, the committer comes from the environment, so set
  `GIT_COMMITTER_EMAIL` and `--author` to the noreply address too (`git log -1 --format='%ae %ce'`).
- On 2026-11-30 the commits after v0.1.1 (v0.1.2 and the `custom-brands` branch) were rewritten because
  they carried a personal address; GitHub, the NAS `public` branch and the v0.1.2 tag were force-pushed.
