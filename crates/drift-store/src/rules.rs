use drift_core::{Rule, RuleDraft, RuleMatchers};
use rusqlite::types::Type;
use rusqlite::{Connection, ErrorCode, Row, params};

use crate::{Store, StoreError};

const RULE_COLUMNS: &str = "id, name, enabled, ext, kind, name_contains, name_regex, name_glob, \
                            size_min, size_max, destination, filename";

fn json_error(column: usize, error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(error))
}

fn rule_from_row(row: &Row<'_>) -> rusqlite::Result<Rule> {
    let ext_json: String = row.get(3)?;
    let kind_json: String = row.get(4)?;
    let ext: Vec<String> = serde_json::from_str(&ext_json).map_err(|err| json_error(3, err))?;
    let kind = serde_json::from_str(&kind_json).map_err(|err| json_error(4, err))?;
    let size_min = row
        .get::<_, Option<i64>>(8)?
        .map(|value| value.max(0) as u64);
    let size_max = row
        .get::<_, Option<i64>>(9)?
        .map(|value| value.max(0) as u64);
    Ok(Rule {
        id: row.get(0)?,
        name: row.get(1)?,
        enabled: row.get::<_, i64>(2)? != 0,
        matchers: RuleMatchers {
            ext,
            kind,
            name_contains: row.get(5)?,
            name_regex: row.get(6)?,
            name_glob: row.get(7)?,
            size_min,
            size_max,
        },
        destination: row.get(10)?,
        filename: row.get(11)?,
    })
}

fn size_to_db(value: Option<u64>) -> Option<i64> {
    value.map(|bytes| i64::try_from(bytes).unwrap_or(i64::MAX))
}

fn map_write_error(error: rusqlite::Error, name: &str) -> StoreError {
    match &error {
        rusqlite::Error::SqliteFailure(failure, _)
            if failure.code == ErrorCode::ConstraintViolation =>
        {
            StoreError::RuleNameTaken {
                name: name.to_owned(),
            }
        }
        _ => StoreError::Sqlite(error),
    }
}

fn insert_rule_in(
    conn: &Connection,
    draft: &RuleDraft,
    at_top: bool,
    now_ms: i64,
) -> Result<Rule, StoreError> {
    let ext_json = serde_json::to_string(&draft.matchers.ext).map_err(|err| {
        StoreError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(err)))
    })?;
    let kind_json = serde_json::to_string(&draft.matchers.kind).map_err(|err| {
        StoreError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(err)))
    })?;
    let position: i64 = if at_top {
        conn.execute("UPDATE rules SET position = position + 1", [])?;
        0
    } else {
        conn.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM rules",
            [],
            |row| row.get(0),
        )?
    };
    conn.execute(
        "INSERT INTO rules
            (position, name, enabled, ext, kind, name_contains, name_regex, name_glob,
             size_min, size_max, destination, filename, created_at_ms, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
        params![
            position,
            draft.name,
            i64::from(draft.enabled),
            ext_json,
            kind_json,
            draft.matchers.name_contains,
            draft.matchers.name_regex,
            draft.matchers.name_glob,
            size_to_db(draft.matchers.size_min),
            size_to_db(draft.matchers.size_max),
            draft.destination,
            draft.filename,
            now_ms,
        ],
    )
    .map_err(|error| map_write_error(error, &draft.name))?;
    Ok(Rule {
        id: conn.last_insert_rowid(),
        name: draft.name.clone(),
        enabled: draft.enabled,
        destination: draft.destination.clone(),
        filename: draft.filename.clone(),
        matchers: draft.matchers.clone(),
    })
}

impl Store {
    /// All persisted rules in evaluation order.
    pub fn list_rules(&self) -> Result<Vec<Rule>, StoreError> {
        let sql = format!("SELECT {RULE_COLUMNS} FROM rules ORDER BY position, id");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rules = stmt
            .query_map([], rule_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rules)
    }

    pub fn rule_by_id(&self, id: i64) -> Result<Option<Rule>, StoreError> {
        let sql = format!("SELECT {RULE_COLUMNS} FROM rules WHERE id = ?1");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query_map(params![id], rule_from_row)?;
        Ok(rows.next().transpose()?)
    }

    /// Inserts a rule at the top or bottom of the list.
    pub fn insert_rule(
        &mut self,
        draft: &RuleDraft,
        at_top: bool,
        now_ms: i64,
    ) -> Result<Rule, StoreError> {
        let tx = self.conn.transaction()?;
        let rule = insert_rule_in(&tx, draft, at_top, now_ms)?;
        tx.commit()?;
        Ok(rule)
    }

    /// Updates an existing rule in place. Returns `None` when the id is unknown.
    pub fn update_rule(
        &mut self,
        id: i64,
        draft: &RuleDraft,
        now_ms: i64,
    ) -> Result<Option<Rule>, StoreError> {
        let ext_json = serde_json::to_string(&draft.matchers.ext).map_err(|err| {
            StoreError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(err)))
        })?;
        let kind_json = serde_json::to_string(&draft.matchers.kind).map_err(|err| {
            StoreError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(err)))
        })?;
        let changed = self
            .conn
            .execute(
                "UPDATE rules
                 SET name = ?1, enabled = ?2, ext = ?3, kind = ?4, name_contains = ?5,
                     name_regex = ?6, name_glob = ?7, size_min = ?8, size_max = ?9,
                     destination = ?10, filename = ?11, updated_at_ms = ?12
                 WHERE id = ?13",
                params![
                    draft.name,
                    i64::from(draft.enabled),
                    ext_json,
                    kind_json,
                    draft.matchers.name_contains,
                    draft.matchers.name_regex,
                    draft.matchers.name_glob,
                    size_to_db(draft.matchers.size_min),
                    size_to_db(draft.matchers.size_max),
                    draft.destination,
                    draft.filename,
                    now_ms,
                    id,
                ],
            )
            .map_err(|error| map_write_error(error, &draft.name))?;
        if changed == 0 {
            return Ok(None);
        }
        self.rule_by_id(id)
    }

    /// Deletes a rule. Returns `false` when no rule had that id.
    pub fn delete_rule(&mut self, id: i64) -> Result<bool, StoreError> {
        let changed = self
            .conn
            .execute("DELETE FROM rules WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    pub fn set_rule_enabled(
        &mut self,
        id: i64,
        enabled: bool,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE rules SET enabled = ?1, updated_at_ms = ?2 WHERE id = ?3",
            params![i64::from(enabled), now_ms, id],
        )?;
        Ok(changed > 0)
    }

    /// Swaps a rule with its neighbor (`direction < 0` moves up, `> 0` moves down).
    /// Returns the ordered rules after the move, or `None` when the id is unknown.
    pub fn move_rule(&mut self, id: i64, direction: i32) -> Result<Option<Vec<Rule>>, StoreError> {
        let tx = self.conn.transaction()?;
        let mut ids: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT id FROM rules ORDER BY position, id")?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let Some(index) = ids.iter().position(|candidate| *candidate == id) else {
            return Ok(None);
        };
        let target = if direction < 0 {
            index.checked_sub(1)
        } else if direction > 0 {
            (index + 1 < ids.len()).then_some(index + 1)
        } else {
            None
        };
        if let Some(target) = target {
            ids.swap(index, target);
            for (position, rule_id) in ids.iter().enumerate() {
                tx.execute(
                    "UPDATE rules SET position = ?1 WHERE id = ?2",
                    params![position as i64, rule_id],
                )?;
            }
        }
        tx.commit()?;
        Ok(Some(self.list_rules()?))
    }

    /// Inserts a batch of imported rules in order in one transaction.
    pub fn insert_imported_rules(
        &mut self,
        drafts: &[RuleDraft],
        now_ms: i64,
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        for draft in drafts {
            insert_rule_in(&tx, draft, false, now_ms)?;
        }
        tx.commit()?;
        Ok(())
    }
}
