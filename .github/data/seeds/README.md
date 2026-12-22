# Database seeds

Every `.sql` file in this directory is applied to the test database by the
"Seed test configuration" step of each Cypress job, in a loop — so adding a
seed here needs no workflow change, and all jobs stay in sync.

Each file must be idempotent (the step reruns on every job), which in practice
means `INSERT ... ON CONFLICT ... DO UPDATE`.

Seeds run after `just migrate run` and before the router starts, so this is
where configuration the router validates at startup belongs.

Bulk reference data loaded with `\copy` (`cards_info.csv`,
`gateway_status_map.csv`) stays in the parent directory: each needs its own
target table, so those cannot be applied by a uniform loop.
