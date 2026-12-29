# Contributing

OpenPeaks AI does not accept external pull requests, patches, or other contributions.

You may fork this repository under the AGPL-3.0-or-later license, but please do not submit changes here. Public issues are disabled. Report security problems privately through [GitHub Security Advisories](https://github.com/openpeaks-ai/openpeaks/security/advisories/new); see [SECURITY.md](SECURITY.md).

## Internal contributors

- Create a branch in `openpeaks-ai/openpeaks` and open a pull request.
- The `test` and `notices` checks must pass before merging.
- Only users listed in the `main` branch protection may merge or push. With one maintainer, review is a process expectation rather than a GitHub-enforced approval; once a second organization maintainer is added, require code-owner approval in branch protection.
- Pull request jobs have no fork credentials and no release secrets.

## Development rules

- Use synthetic data only. Never commit credentials, Keychain dumps, real athlete names, prompts, transcripts, workout captures, `.env` files, JSONL logs, or DMGs.
- Before opening a pull request, run from the repository root:

  ```bash
  cargo test --workspace --locked
  for f in apps/coach-mac/ui/*.js; do node --check "$f"; done
  ```

- Ignored live-provider tests stay ignored in CI.
- Dependency notices must stay current; see [RELEASING.md](RELEASING.md) for the `cargo about` command.
