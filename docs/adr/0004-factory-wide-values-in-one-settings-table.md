# Factory-wide values live in one settings table

Every value that is one for the whole factory is a row of the `settings` table: a key, and the value as JSON text. We chose this because more such values are coming, and a new one is then a new key with no change to the schema. One module owns the table and reads and writes a typed value by key. Each feature keeps its own key and its own default for a missing key.

A key has one of two prefixes, by who owns the value:

- `dev.` for a value that the dev sets: `dev.farmhand_limit`, `dev.hide_others`, `dev.tab_title_prefix`, `dev.run_defaults`.
- `host.` for a value that the host owns: `host.data_folder`, `host.factory_id`.

Settings of one project are not here. They stay in the `settings` column of the `projects` table.

## Considered Options

- **One table per value, with a single row:** what the factory had, six times. Each column had its type and the schema allowed one row only. Rejected because every new value costs a table, and the list of tables hides the ones that hold real rows.
- **One row with a column per value:** typed columns in one table. Rejected because every new value still changes a schema that all features share.
- **One JSON document:** one row that holds every value. Rejected because a write of one value rewrites all of them.

## Consequences

- The type of a value and its default are in the Rust code of its feature, not in the schema. A value that cannot be read as its type counts as missing.
- The table also holds the two values of the host, although its name says settings. The prefix tells them apart.
- A data folder from before this table has its six values moved at the first start, and the old tables dropped. The factory id is moved before a new one can be made, since every worktree and branch carries it.
- An older binary on a moved data folder makes the old tables again, empty. It then has a new factory id and the default settings. Do not go back to one.
- No rule yet for a value of a project that wins over a value of the factory. The first setting that needs one brings its rule.
