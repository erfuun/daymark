# 0002. redb with our own typed layer

Status: accepted

## Context

Daymark needs an embedded local store for tasks, cached GitHub snapshots and
briefings. The options were:

- SQLite: rejected by the project owner.
- native_db on redb: typed models and secondary indexes with little code, but
  its last release is about 16 months old, its API is unstable, and it is
  pinned to redb 3.0 while redb is at 5.0. Upgrades need old model types kept
  in separate crate versions, which is awkward to test.
- SurrealDB embedded: query language and relations, but heavy compile time and
  binary size for a personal tray app.
- redb 5 with a thin typed layer written for this app.

## Decision

Use redb 5 with our own layer in `daymark-store`: typed tables, explicit index
tables, numbered migrations. Values are encoded with postcard.

## Consequences

- More code up front. All of it is ours and unit-tested, and redb stays current.
- postcard is not self-describing. Changing any serialized core type requires
  a schema bump and a migration.
- A cached value that fails to decode is a cache miss, never an error.
- A fixture database is committed for every past schema version, and CI opens
  and migrates each one to the current version.
- No SQLite and no native_db anywhere in the tree.
