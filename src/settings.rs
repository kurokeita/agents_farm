//! Every value that is one for the whole factory, as JSON text under a key. A `dev.` key is a value
//! that the dev sets, a `host.` key one that the host owns. See ADR 0004.

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

pub const FACTORY_ID: &str = "host.factory_id";

const TABLE: &str = "
    CREATE TABLE IF NOT EXISTS settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );";

/// The tables that held one value each before this one: the table, its value as JSON, and the key.
const MOVED: [(&str, &str, &str); 6] = [
    (
        "farmhand_limit",
        "json_quote(farmhands)",
        "dev.farmhand_limit",
    ),
    (
        "hide_others",
        "iif(hidden, 'true', 'false')",
        "dev.hide_others",
    ),
    (
        "tab_title_prefix",
        "json_quote(prefix)",
        "dev.tab_title_prefix",
    ),
    ("run_defaults", "settings", "dev.run_defaults"),
    ("data_folder", "json_quote(path)", "host.data_folder"),
    ("factory", "json_quote(factory_id)", "host.factory_id"),
];

pub fn create(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(TABLE)?;
    for (table, value, key) in MOVED {
        let has = "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1";
        if db.query_row(has, [table], |r| r.get::<_, i64>(0))? == 0 {
            continue;
        }
        db.execute_batch(&format!(
            "BEGIN;
            INSERT OR IGNORE INTO settings (key, value) SELECT '{key}', {value} FROM {table};
            DROP TABLE {table};
            COMMIT;"
        ))?;
    }
    // After the move, or a factory from before this table would get a new id and lose its worktrees.
    let make_id = "INSERT OR IGNORE INTO settings (key, value)
        VALUES ('host.factory_id', json_quote(lower(hex(randomblob(4)))))";
    db.execute(make_id, []).map(drop)
}

/// `None` for a missing key, and for a value that is not a `T`.
pub fn get<T: DeserializeOwned>(db: &Connection, key: &str) -> Option<T> {
    let sql = "SELECT value FROM settings WHERE key = ?1";
    let value = db.query_row(sql, [key], |r| r.get::<_, String>(0));
    serde_json::from_str(&value.optional().ok()??).ok()
}

pub fn set(db: &Connection, key: &str, value: impl Serialize) -> rusqlite::Result<usize> {
    let sql = "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)";
    db.execute(sql, params![key, json!(value).to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD_SHAPE: &str = r#"
        CREATE TABLE farmhand_limit (id INTEGER PRIMARY KEY CHECK (id = 1), farmhands INTEGER NOT NULL);
        INSERT INTO farmhand_limit VALUES (1, 7);
        CREATE TABLE hide_others (id INTEGER PRIMARY KEY CHECK (id = 1), hidden INTEGER NOT NULL);
        INSERT INTO hide_others VALUES (1, 1);
        CREATE TABLE tab_title_prefix (id INTEGER PRIMARY KEY CHECK (id = 1), prefix TEXT NOT NULL);
        INSERT INTO tab_title_prefix VALUES (1, 'My "Farm"');
        CREATE TABLE run_defaults (id INTEGER PRIMARY KEY CHECK (id = 1), settings TEXT NOT NULL);
        INSERT INTO run_defaults VALUES (1, '{"reviewers":3}');
        CREATE TABLE data_folder (id INTEGER PRIMARY KEY CHECK (id = 1), path TEXT NOT NULL);
        INSERT INTO data_folder VALUES (1, '/farms/one');
        CREATE TABLE factory (id INTEGER PRIMARY KEY CHECK (id = 1), factory_id TEXT NOT NULL);
        INSERT INTO factory VALUES (1, 'ab12cd34');"#;

    fn stored(db: &Connection) -> Vec<(String, String)> {
        let mut rows = db
            .prepare("SELECT key, value FROM settings ORDER BY key")
            .unwrap();
        let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn a_data_folder_from_before_the_settings_table_keeps_its_six_values() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(OLD_SHAPE).unwrap();
        // The second start changes nothing.
        for _ in 0..2 {
            create(&db).unwrap();

            let expected = [
                ("dev.farmhand_limit", "7"),
                ("dev.hide_others", "true"),
                ("dev.run_defaults", r#"{"reviewers":3}"#),
                ("dev.tab_title_prefix", r#""My \"Farm\"""#),
                ("host.data_folder", r#""/farms/one""#),
                ("host.factory_id", r#""ab12cd34""#),
            ];
            let expected = expected.map(|(key, value)| (key.to_string(), value.to_string()));
            assert_eq!(stored(&db), expected);
            let old = "SELECT count(*) FROM sqlite_master WHERE name IN ('farmhand_limit',
                'hide_others', 'tab_title_prefix', 'run_defaults', 'data_folder', 'factory')";
            assert_eq!(db.query_row(old, [], |r| r.get::<_, i64>(0)), Ok(0));
        }
        assert_eq!(get(&db, "dev.farmhand_limit"), Some(7));
        assert_eq!(get(&db, "dev.hide_others"), Some(true));
        assert_eq!(get::<i64>(&db, "dev.tab_title_prefix"), None);
    }

    #[test]
    fn a_new_data_folder_makes_its_factory_id_once() {
        let db = Connection::open_in_memory().unwrap();
        create(&db).unwrap();
        let id: String = get(&db, "host.factory_id").unwrap();
        assert_eq!(id.len(), 8);
        assert!(id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));

        create(&db).unwrap();
        assert_eq!(get(&db, "host.factory_id"), Some(id));
        assert_eq!(get::<i64>(&db, "dev.farmhand_limit"), None);
        set(&db, "dev.farmhand_limit", 3).unwrap();
        assert_eq!(get(&db, "dev.farmhand_limit"), Some(3));
    }
}
