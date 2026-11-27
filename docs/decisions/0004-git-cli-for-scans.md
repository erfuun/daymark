# 0004. git CLI for local repo scans

Status: accepted (the scanner itself is v2)

## Context

The v2 local repo health feature needs working-tree status, branch tracking
and worktree listings. Options:

- `git` CLI with porcelain output.
- `git2`: mature libgit2 bindings, but it pulls a C build of libgit2.
- `gix`: pure Rust, but its own status page lists worktree listing and status
  as incomplete.

## Decision

Shell out to `git` and parse machine-readable output:
`git status --porcelain=v2 --branch` and `git worktree list --porcelain`.
The scanner will live in a `gitscan` crate. Every spawned child process uses
`CREATE_NO_WINDOW` so no console window flashes.

## Consequences

- No C toolchain in the build. Output is stable and matches what the user sees
  in a terminal.
- Tests create real temporary repos with the git CLI (dirty tree, ahead
  branch, no upstream, worktree, missing worktree dir).
- `git` must be on PATH. A missing `git` must be reported, not crash the scan.
- Scans are read-only: v1 and v2 never write to local repos.
