# 0005. Reuse the GitHub CLI login

Status: accepted

## Context

Daymark reads pull requests, reviews, issues and workflow runs from GitHub.
It needs a token. Asking the user to create and paste a personal access token
means storing a secret ourselves. The project owner already has the GitHub CLI
logged in to github.com with one account (scopes `gist`, `read:org`, `repo`,
`workflow`).

## Decision

Obtain the token by running `gh auth token`. Scope is github.com only and one
account; no GitHub Enterprise Server and no account switching in v1.

The token is held in memory only. It is never written to the database,
settings or logs, and it is wrapped in `secrecy` types. If `gh` is missing or
logged out, the app shows a setup screen that names the one command to run.

## Consequences

- No token storage, rotation or entry UI to build or secure.
- `gh` is a runtime prerequisite for GitHub features. Tasks still work without
  it.
- If an org enforces SAML SSO and the token is not authorised for it, GitHub
  omits or rejects those results. The app surfaces that error per repo or
  section instead of showing a silently incomplete list.
- v1 makes no writes to GitHub.
