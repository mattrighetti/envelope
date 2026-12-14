use std::collections::HashSet;
use std::io::Write;

use anyhow::Result;

use crate::db::EnvelopeDb;

pub async fn check<W: Write>(w: &mut W, db: &EnvelopeDb) -> Result<()> {
    let res = check_active_envs(db, |key| std::env::var(key).ok()).await?;
    for env in res {
        writeln!(w, "{env}")?;
    }

    Ok(())
}

async fn check_active_envs(
    db: &EnvelopeDb,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<HashSet<String>> {
    let rows = db.get_active_kv_in_env().await?;
    // dumb implementation
    // TODO optimise this search
    let mut active = HashSet::new();
    let mut inactive = HashSet::new();
    for row in rows {
        if inactive.contains(&row.env) {
            continue;
        }

        match lookup(&row.key) {
            Some(val) => {
                let set = if row.value == val {
                    &mut active
                } else {
                    &mut inactive
                };
                set.insert(row.env);
            }
            None => {
                inactive.insert(row.env);
            }
        }
    }

    let diff: HashSet<String> = active.difference(&inactive).cloned().collect();

    Ok(diff)
}

#[cfg(test)]
mod test {
    use sqlx::SqlitePool;

    use super::*;
    use crate::db::EnvelopeDb;

    #[sqlx::test(migrator = "envelope::management::MIGRATOR")]
    async fn test_check_multiple_active_subset(pool: SqlitePool) {
        let db = EnvelopeDb::with(pool.clone());

        sqlx::query(
            r"INSERT INTO environments (env, key, value)
            VALUES
            ('dev', 'ENVELOPE_TEST_MA_A', 'X'),
            ('dev', 'ENVELOPE_TEST_MA_B', 'Y'),
            ('dev', 'ENVELOPE_TEST_MA_C', 'Z'),
            ('loc', 'ENVELOPE_TEST_MA_B', 'Y'),
            ('test', 'ENVELOPE_TEST_MA_D', 'Z'),
            ('test', 'ENVELOPE_TEST_MA_E', 'K');",
        )
        .execute(&pool)
        .await
        .unwrap();

        let vars = std::collections::HashMap::from([
            ("ENVELOPE_TEST_MA_A", "X"),
            ("ENVELOPE_TEST_MA_B", "Y"),
            ("ENVELOPE_TEST_MA_C", "Z"),
        ]);

        let res = check_active_envs(&db, |key| vars.get(key).map(|&v| v.to_owned())).await;
        assert!(res.is_ok());
        assert_eq!(HashSet::from(["dev".into(), "loc".into()]), res.unwrap());
    }

    #[sqlx::test(migrator = "envelope::management::MIGRATOR")]
    async fn test_check_none_active(pool: SqlitePool) {
        let db = EnvelopeDb::with(pool.clone());

        sqlx::query(
            r"INSERT INTO environments (env, key, value)
            VALUES
            ('dev', 'ENVELOPE_TEST_NA_A', 'X'),
            ('dev', 'ENVELOPE_TEST_NA_B', 'Y'),
            ('dev', 'ENVELOPE_TEST_NA_C', 'Z'),
            ('loc', 'ENVELOPE_TEST_NA_B', 'Y'),
            ('test', 'ENVELOPE_TEST_NA_D', 'Z'),
            ('test', 'ENVELOPE_TEST_NA_E', 'K');",
        )
        .execute(&pool)
        .await
        .unwrap();

        let vars = std::collections::HashMap::from([
            ("ENVELOPE_TEST_NA_A", "X"),
            ("ENVELOPE_TEST_NA_C", "Z"),
        ]);

        let res = check_active_envs(&db, |key| vars.get(key).map(|&v| v.to_owned())).await;
        assert!(res.is_ok());
        assert!(res.unwrap().is_empty());
    }

    #[sqlx::test(migrator = "envelope::management::MIGRATOR")]
    async fn test_check_key_present_diff_value(pool: SqlitePool) {
        let db = EnvelopeDb::with(pool.clone());

        sqlx::query(
            r"INSERT INTO environments (env, key, value)
            VALUES
            ('dev', 'ENVELOPE_TEST_KPDV_A', 'A'),
            ('dev', 'ENVELOPE_TEST_KPDV_B', 'Y'),
            ('dev', 'ENVELOPE_TEST_KPDV_C', 'Z'),
            ('loc', 'ENVELOPE_TEST_KPDV_B', 'Y'),
            ('test', 'ENVELOPE_TEST_KPDV_D', 'A'),
            ('test', 'ENVELOPE_TEST_KPDV_E', 'K');",
        )
        .execute(&pool)
        .await
        .unwrap();

        let vars = std::collections::HashMap::from([
            ("ENVELOPE_TEST_KPDV_D", "X"),
            ("ENVELOPE_TEST_KPDV_E", "K"),
        ]);

        let res = check_active_envs(&db, |key| vars.get(key).map(|&v| v.to_owned())).await;
        assert!(res.is_ok());
        assert!(res.unwrap().is_empty());
    }

    #[sqlx::test(migrator = "envelope::management::MIGRATOR")]
    async fn test_check_one_active(pool: SqlitePool) {
        let db = EnvelopeDb::with(pool.clone());

        sqlx::query(
            r"INSERT INTO environments (env, key, value)
            VALUES
            ('dev', 'ENVELOPE_TEST_OP_A', 'A'),
            ('dev', 'ENVELOPE_TEST_OP_B', 'Y'),
            ('dev', 'ENVELOPE_TEST_OP_C', 'Z'),
            ('loc', 'ENVELOPE_TEST_OP_B', 'Y'),
            ('test', 'ENVELOPE_TEST_OP_D', 'A'),
            ('test', 'ENVELOPE_TEST_OP_E', 'K');",
        )
        .execute(&pool)
        .await
        .unwrap();

        let vars = std::collections::HashMap::from([
            ("ENVELOPE_TEST_OP_D", "A"),
            ("ENVELOPE_TEST_OP_E", "K"),
        ]);

        let res = check_active_envs(&db, |key| vars.get(key).map(|&v| v.to_owned())).await;
        assert!(res.is_ok());
        assert_eq!(HashSet::from(["test".into()]), res.unwrap());
    }
}
