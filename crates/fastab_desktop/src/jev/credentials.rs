//! Jev credentials are stored only in the local SQLite auth table.

use fastab_settings::sqlite::{Db, database};

/// Blocks on the database. An existing empty record is an absent credential.
pub(crate) fn read(service: &str) -> anyhow::Result<Option<Vec<u8>>> {
    read_from(database()?, service)
}

fn read_from(db: &Db, service: &str) -> anyhow::Result<Option<Vec<u8>>> {
    let value = db.get_auth_value(service)?;
    Ok(value.filter(|value| !value.is_empty()).map(String::into_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_key_is_read_for_its_own_service_and_an_empty_one_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_test(&dir.path().join("credentials.sqlite3")).unwrap();
        let saved = "app.fastab.ai.jev.v1.saved";
        let empty = "app.fastab.ai.jev.v1.empty";
        let missing = "app.fastab.ai.jev.v1.missing";
        db.set_auth_value(saved, "test-api-key").unwrap();
        db.set_auth_value(empty, "").unwrap();

        assert_eq!(read_from(&db, saved).unwrap(), Some(b"test-api-key".to_vec()));
        assert_eq!(read_from(&db, empty).unwrap(), None);
        assert_eq!(read_from(&db, missing).unwrap(), None);
        // Reading a missing key must not create a record.
        assert!(db.get_auth_value(missing).unwrap().is_none());
    }
}
