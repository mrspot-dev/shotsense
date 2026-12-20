use rusqlite::Connection;
use tokio::sync::Mutex;
use tauri::Manager;

pub struct DbState(pub Mutex<Connection>);

pub fn init_db(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let app_dir = app.path().app_data_dir()?;
    std::fs::create_dir_all(&app_dir)?;
    let db_path = app_dir.join("shotsense.db");
    let conn = Connection::open(db_path)?;

    create_schema(&conn)?;
    run_migrations(&conn)?;

    app.manage(DbState(Mutex::new(conn)));
    Ok(())
}

/// Create the `captures` table if it does not exist. Shared by `init_db`
/// and the test harness so both exercise the exact same schema.
fn create_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS captures (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            screenshot_thumb TEXT NOT NULL,
            prompt TEXT NOT NULL,
            response TEXT NOT NULL,
            model TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        )",
        [],
    )?;
    Ok(())
}

/// Apply forward-only schema migrations. Idempotent: safe to run on a fresh DB,
/// a legacy DB predating a column, or an already-migrated DB.
fn run_migrations(conn: &Connection) -> rusqlite::Result<()> {
    // V2: persist the full conversation JSON so a capture can be resumed.
    // Legacy rows keep this NULL and remain readable, just not resumable.
    if !column_exists(conn, "captures", "conversation")? {
        conn.execute("ALTER TABLE captures ADD COLUMN conversation TEXT", [])?;
    }
    // V3: one row per finished answer with its tokens and estimated cost, for
    // the month total in the history. Kept apart from `captures` so a follow-up
    // counts in the month it was asked, and deleting history entries does not
    // rewrite what the API already billed. Answers before V3 have no row.
    // `cost_usd` is NULL for a model without a known price.
    conn.execute(
        "CREATE TABLE IF NOT EXISTS answer_costs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            model TEXT NOT NULL,
            input_tokens INTEGER NOT NULL,
            output_tokens INTEGER NOT NULL,
            cache_read_tokens INTEGER NOT NULL DEFAULT 0,
            cache_write_tokens INTEGER NOT NULL DEFAULT 0,
            cost_usd REAL,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        )",
        [],
    )?;
    Ok(())
}

/// Whether `column` exists on `table`. `table` is always a hardcoded literal.
fn column_exists(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", table))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct CaptureRecord {
    pub id: i64,
    pub screenshot_thumb: String,
    pub prompt: String,
    pub response: String,
    pub model: String,
    pub created_at: String,
    /// Whether a full conversation JSON is stored for this row (resumable).
    /// The JSON itself is fetched on demand via `get_conversation` to keep the
    /// history list payload small (image base64 can be large).
    pub has_conversation: bool,
}

#[tauri::command]
pub async fn save_capture(
    state: tauri::State<'_, DbState>,
    screenshot_thumb: String,
    prompt: String,
    response: String,
    model: String,
    conversation: Option<String>,
) -> Result<i64, String> {
    let conn = state.0.lock().await;

    conn.execute(
        "INSERT INTO captures (screenshot_thumb, prompt, response, model, conversation) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![&screenshot_thumb, &prompt, &response, &model, &conversation],
    )
    .map_err(|e| e.to_string())?;

    Ok(conn.last_insert_rowid())
}

#[tauri::command]
pub async fn update_capture_conversation(
    state: tauri::State<'_, DbState>,
    id: i64,
    conversation: String,
) -> Result<(), String> {
    let conn = state.0.lock().await;
    conn.execute(
        "UPDATE captures SET conversation = ?1 WHERE id = ?2",
        rusqlite::params![&conversation, id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn get_conversation(
    state: tauri::State<'_, DbState>,
    id: i64,
) -> Result<Option<String>, String> {
    use rusqlite::OptionalExtension;
    let conn = state.0.lock().await;
    let conversation = conn
        .query_row(
            "SELECT conversation FROM captures WHERE id = ?1",
            rusqlite::params![id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    // Flatten Option<row> + Option<column> → Option<String>.
    Ok(conversation.flatten())
}

/// Newest screenshot in a stored conversation JSON (the last image block), or
/// None when the JSON is malformed or holds no image.
fn last_image_in(conversation: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(conversation).ok()?;
    value
        .as_array()?
        .iter()
        .filter_map(|m| m.get("content")?.as_array())
        .flatten()
        .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("image"))
        .filter_map(|b| b.pointer("/source/data")?.as_str())
        .last()
        .map(str::to_owned)
}

/// The screenshot taken most recently, as the history shows it: the newest
/// image of the newest row whose conversation carries one. Rows are read one
/// at a time, so a corrupt or image-less row only costs its own parse.
fn latest_image(conn: &Connection) -> rusqlite::Result<Option<String>> {
    let mut stmt = conn.prepare(
        "SELECT conversation FROM captures \
         WHERE conversation IS NOT NULL AND instr(conversation, '\"type\":\"image\"') > 0 \
         ORDER BY created_at DESC, id DESC",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let conversation: String = row.get(0)?;
        if let Some(image) = last_image_in(&conversation) {
            return Ok(Some(image));
        }
    }
    Ok(None)
}

/// Base64 PNG of the latest screenshot in the history, for the D (Diff) key
/// in the capture overlay. Only that one image crosses the bridge.
#[tauri::command]
pub async fn get_latest_image(state: tauri::State<'_, DbState>) -> Result<Option<String>, String> {
    let conn = state.0.lock().await;
    latest_image(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_history(
    state: tauri::State<'_, DbState>,
    limit: u32,
) -> Result<Vec<CaptureRecord>, String> {
    let conn = state.0.lock().await;
    let mut stmt = conn
        .prepare("SELECT id, screenshot_thumb, prompt, response, model, created_at, (conversation IS NOT NULL) FROM captures ORDER BY created_at DESC LIMIT ?1")
        .map_err(|e| e.to_string())?;

    let records = stmt
        .query_map(rusqlite::params![limit], |row| {
            Ok(CaptureRecord {
                id: row.get(0)?,
                screenshot_thumb: row.get(1)?,
                prompt: row.get(2)?,
                response: row.get(3)?,
                model: row.get(4)?,
                created_at: row.get(5)?,
                has_conversation: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    Ok(records)
}

#[tauri::command]
pub async fn search_history(
    state: tauri::State<'_, DbState>,
    query: String,
) -> Result<Vec<CaptureRecord>, String> {
    let conn = state.0.lock().await;
    let search = format!("%{}%", query);
    let mut stmt = conn
        .prepare("SELECT id, screenshot_thumb, prompt, response, model, created_at, (conversation IS NOT NULL) FROM captures WHERE prompt LIKE ?1 OR response LIKE ?1 ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;

    let records = stmt
        .query_map(rusqlite::params![&search], |row| {
            Ok(CaptureRecord {
                id: row.get(0)?,
                screenshot_thumb: row.get(1)?,
                prompt: row.get(2)?,
                response: row.get(3)?,
                model: row.get(4)?,
                created_at: row.get(5)?,
                has_conversation: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    Ok(records)
}

#[tauri::command]
pub async fn delete_capture(
    state: tauri::State<'_, DbState>,
    id: i64,
) -> Result<(), String> {
    let conn = state.0.lock().await;
    conn.execute("DELETE FROM captures WHERE id = ?1", rusqlite::params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn delete_captures(
    state: tauri::State<'_, DbState>,
    ids: Vec<i64>,
) -> Result<u64, String> {
    if ids.is_empty() {
        return Ok(0);
    }
    let conn = state.0.lock().await;
    let placeholders: Vec<String> = ids.iter().enumerate().map(|(i, _)| format!("?{}", i + 1)).collect();
    let sql = format!("DELETE FROM captures WHERE id IN ({})", placeholders.join(","));
    let params: Vec<Box<dyn rusqlite::types::ToSql>> = ids.iter().map(|id| Box::new(*id) as Box<dyn rusqlite::types::ToSql>).collect();
    let count = conn.execute(&sql, rusqlite::params_from_iter(params.iter().map(|p| p.as_ref())))
        .map_err(|e| e.to_string())?;
    Ok(count as u64)
}

#[tauri::command]
pub async fn clear_history(state: tauri::State<'_, DbState>) -> Result<u64, String> {
    let conn = state.0.lock().await;
    let count = conn.execute("DELETE FROM captures", []).map_err(|e| e.to_string())?;
    Ok(count as u64)
}

#[tauri::command]
pub async fn delete_old_captures(state: tauri::State<'_, DbState>, days: u32) -> Result<u64, String> {
    let conn = state.0.lock().await;
    let count = conn.execute(
        "DELETE FROM captures WHERE created_at < datetime('now', ?1)",
        rusqlite::params![format!("-{} days", days)],
    ).map_err(|e| e.to_string())?;
    Ok(count as u64)
}

#[derive(serde::Serialize)]
pub struct HistoryStats {
    pub total: u64,
    pub today: u64,
}

/// Count captures made today. `created_at` is stored as UTC (`datetime('now')`),
/// but "today" means the user's local day, so both sides are shifted to local time.
fn count_today(conn: &Connection) -> rusqlite::Result<u64> {
    conn.query_row(
        "SELECT COUNT(*) FROM captures \
         WHERE date(created_at, 'localtime') = date('now', 'localtime')",
        [],
        |row| row.get(0),
    )
}

#[tauri::command]
pub async fn get_history_stats(state: tauri::State<'_, DbState>) -> Result<HistoryStats, String> {
    let conn = state.0.lock().await;
    let total: u64 = conn.query_row("SELECT COUNT(*) FROM captures", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    let today: u64 = count_today(&conn).map_err(|e| e.to_string())?;
    Ok(HistoryStats { total, today })
}

fn insert_answer(conn: &Connection, r: &crate::api::Receipt) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO answer_costs (model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, cost_usd) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            &r.model,
            r.input_tokens as i64,
            r.output_tokens as i64,
            r.cache_read_tokens as i64,
            r.cache_write_tokens as i64,
            r.cost_usd
        ],
    )?;
    Ok(())
}

/// Logs one finished answer for the month total (called by `send_followup`).
pub async fn record_answer(state: &DbState, receipt: &crate::api::Receipt) -> Result<(), String> {
    let conn = state.0.lock().await;
    insert_answer(&conn, receipt).map_err(|e| e.to_string())
}

#[derive(serde::Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MonthSpend {
    /// Sum of the priced answers, USD at list prices.
    pub cost_usd: f64,
    /// Finished answers this month, priced or not.
    pub answers: u64,
    /// Answers whose model had no known price (counted as $0 in `cost_usd`).
    pub unpriced: u64,
}

/// Answers finished in the user's local calendar month (`created_at` is UTC).
fn month_spend(conn: &Connection) -> rusqlite::Result<MonthSpend> {
    conn.query_row(
        "SELECT COALESCE(SUM(cost_usd), 0), COUNT(*), COUNT(*) - COUNT(cost_usd) FROM answer_costs \
         WHERE strftime('%Y-%m', created_at, 'localtime') = strftime('%Y-%m', 'now', 'localtime')",
        [],
        |row| {
            Ok(MonthSpend {
                cost_usd: row.get(0)?,
                answers: row.get(1)?,
                unpriced: row.get(2)?,
            })
        },
    )
}

#[tauri::command]
pub async fn get_month_spend(state: tauri::State<'_, DbState>) -> Result<MonthSpend, String> {
    let conn = state.0.lock().await;
    month_spend(&conn).map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
pub struct ExportRecord {
    pub prompt: String,
    pub response: String,
    pub model: String,
    pub created_at: String,
}

#[tauri::command]
pub async fn export_history(state: tauri::State<'_, DbState>) -> Result<Vec<ExportRecord>, String> {
    let conn = state.0.lock().await;
    let mut stmt = conn.prepare("SELECT prompt, response, model, created_at FROM captures ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;
    let records = stmt.query_map([], |row| {
        Ok(ExportRecord {
            prompt: row.get(0)?,
            response: row.get(1)?,
            model: row.get(2)?,
            created_at: row.get(3)?,
        })
    }).map_err(|e| e.to_string())?
    .collect::<Result<Vec<_>, _>>()
    .map_err(|e| e.to_string())?;
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_creates_captures_table_and_roundtrips_a_row() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        create_schema(&conn).expect("create schema");

        conn.execute(
            "INSERT INTO captures (screenshot_thumb, prompt, response, model) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params!["thumb", "prompt", "response", "claude-sonnet-5"],
        )
        .expect("insert row");

        let (prompt, model, created_at): (String, String, String) = conn
            .query_row(
                "SELECT prompt, model, created_at FROM captures WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("read row back");

        assert_eq!(prompt, "prompt");
        assert_eq!(model, "claude-sonnet-5");
        // created_at is populated by the DEFAULT (datetime('now')) clause.
        assert!(!created_at.is_empty());
    }

    /// Insert a row whose created_at is the given local wall-clock time,
    /// stored as UTC exactly like `datetime('now')` would.
    fn insert_at_local(conn: &Connection, day_offset: &str, wall_clock: &str) {
        conn.execute(
            "INSERT INTO captures (screenshot_thumb, prompt, response, model, created_at) \
             VALUES ('t', 'p', 'r', 'm', datetime(date('now', 'localtime', ?1) || ' ' || ?2, 'utc'))",
            rusqlite::params![day_offset, wall_clock],
        )
        .expect("insert row at local time");
    }

    #[test]
    fn today_counts_the_local_day_not_the_utc_day() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        create_schema(&conn).expect("create schema");

        // Both edges of the local day. East of UTC the early one falls into the
        // previous UTC day, west of UTC the late one falls into the next — so in
        // any non-UTC zone at least one of these fails a naive date(created_at).
        insert_at_local(&conn, "+0 days", "00:30:00");
        insert_at_local(&conn, "+0 days", "23:30:00");
        // Neighbouring local days must stay out.
        insert_at_local(&conn, "-1 days", "12:00:00");
        insert_at_local(&conn, "+1 days", "12:00:00");

        assert_eq!(count_today(&conn).expect("count today"), 2);
    }

    fn conversation_column_count(conn: &Connection) -> i64 {
        let mut stmt = conn.prepare("PRAGMA table_info(captures)").unwrap();
        let mut rows = stmt.query([]).unwrap();
        let mut count = 0;
        while let Some(row) = rows.next().unwrap() {
            let name: String = row.get(1).unwrap();
            if name == "conversation" {
                count += 1;
            }
        }
        count
    }

    #[test]
    fn migration_adds_conversation_column_to_fresh_db() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        create_schema(&conn).expect("create schema");
        // Fresh DBs have no conversation column until the migration runs.
        assert!(!column_exists(&conn, "captures", "conversation").unwrap());

        run_migrations(&conn).expect("run migrations");
        assert!(column_exists(&conn, "captures", "conversation").unwrap());

        conn.execute(
            "INSERT INTO captures (screenshot_thumb, prompt, response, model, conversation) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params!["thumb", "prompt", "response", "claude-sonnet-5", "[{\"role\":\"user\"}]"],
        )
        .expect("insert with conversation");

        let stored: Option<String> = conn
            .query_row("SELECT conversation FROM captures WHERE id = 1", [], |row| row.get(0))
            .expect("read conversation back");
        assert_eq!(stored.as_deref(), Some("[{\"role\":\"user\"}]"));
    }

    #[test]
    fn migration_preserves_legacy_rows_as_readable_but_null_conversation() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        // Simulate a pre-V2 database: legacy schema plus a legacy row inserted
        // before the conversation column existed.
        create_schema(&conn).expect("create legacy schema");
        conn.execute(
            "INSERT INTO captures (screenshot_thumb, prompt, response, model) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params!["thumb", "legacy prompt", "legacy response", "sonnet"],
        )
        .expect("insert legacy row");

        run_migrations(&conn).expect("run migrations");

        // Legacy row is still readable; its conversation is NULL (not resumable).
        let (prompt, conversation): (String, Option<String>) = conn
            .query_row(
                "SELECT prompt, conversation FROM captures WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read legacy row after migration");
        assert_eq!(prompt, "legacy prompt");
        assert_eq!(conversation, None);

        // New rows can carry a conversation alongside the legacy row.
        conn.execute(
            "INSERT INTO captures (screenshot_thumb, prompt, response, model, conversation) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params!["t2", "p2", "r2", "opus", "[]"],
        )
        .expect("insert modern row");
        let has_flag: bool = conn
            .query_row(
                "SELECT (conversation IS NOT NULL) FROM captures WHERE id = 2",
                [],
                |row| row.get(0),
            )
            .expect("read has_conversation flag");
        assert!(has_flag);
    }

    #[test]
    fn migration_is_idempotent_on_reopen() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        create_schema(&conn).expect("create schema");

        // Running the migration repeatedly (as happens on every app start)
        // must not error and must not duplicate the column.
        run_migrations(&conn).expect("first migration");
        run_migrations(&conn).expect("second migration");
        run_migrations(&conn).expect("third migration");

        assert_eq!(conversation_column_count(&conn), 1);
    }

    fn migrated_db() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        create_schema(&conn).expect("create schema");
        run_migrations(&conn).expect("run migrations");
        conn
    }

    /// Insert a row `seconds_ago` in the past with the given conversation JSON.
    fn insert_conversation(conn: &Connection, seconds_ago: i64, conversation: Option<&str>) {
        conn.execute(
            "INSERT INTO captures (screenshot_thumb, prompt, response, model, conversation, created_at) \
             VALUES ('t', 'p', 'r', 'm', ?1, datetime('now', ?2))",
            rusqlite::params![conversation, format!("-{} seconds", seconds_ago)],
        )
        .expect("insert conversation row");
    }

    /// Serialized like `serializeConversation` (JSON.stringify, no spaces).
    fn convo(images: &[&str]) -> String {
        let blocks: Vec<serde_json::Value> = images
            .iter()
            .map(|d| serde_json::json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": d } }))
            .chain(std::iter::once(serde_json::json!({ "type": "text", "text": "q" })))
            .collect();
        serde_json::to_string(&serde_json::json!([
            { "role": "user", "content": blocks },
            { "role": "assistant", "content": [{ "type": "text", "text": "a" }] },
        ]))
        .unwrap()
    }

    #[test]
    fn latest_image_is_none_without_any_screenshot() {
        let conn = migrated_db();
        assert_eq!(latest_image(&conn).unwrap(), None);

        // Legacy rows (no conversation) and text-only conversations do not count.
        insert_conversation(&conn, 30, None);
        insert_conversation(&conn, 20, Some(&convo(&[])));
        assert_eq!(latest_image(&conn).unwrap(), None);
    }

    #[test]
    fn latest_image_takes_the_newest_row() {
        let conn = migrated_db();
        insert_conversation(&conn, 60, Some(&convo(&["OLD"])));
        insert_conversation(&conn, 10, Some(&convo(&["NEW"])));
        insert_conversation(&conn, 120, Some(&convo(&["OLDEST"])));
        assert_eq!(latest_image(&conn).unwrap().as_deref(), Some("NEW"));
    }

    #[test]
    fn latest_image_is_the_second_shot_of_a_compare_row() {
        // A Diff conversation holds [before, after]; the next Diff must
        // compare against "after", not walk back to "before".
        let conn = migrated_db();
        insert_conversation(&conn, 5, Some(&convo(&["BEFORE", "AFTER"])));
        assert_eq!(latest_image(&conn).unwrap().as_deref(), Some("AFTER"));
    }

    #[test]
    fn latest_image_skips_newer_rows_without_a_usable_image() {
        let conn = migrated_db();
        insert_conversation(&conn, 60, Some(&convo(&["GOOD"])));
        // Newer but unusable: legacy, text-only, and corrupt JSON that still
        // contains the image marker.
        insert_conversation(&conn, 30, None);
        insert_conversation(&conn, 20, Some(&convo(&[])));
        insert_conversation(&conn, 10, Some("[{\"type\":\"image\" broken"));
        assert_eq!(latest_image(&conn).unwrap().as_deref(), Some("GOOD"));
    }

    // --- cost receipt: month total -------------------------------------------

    fn receipt(model: &str, cost_usd: Option<f64>) -> crate::api::Receipt {
        crate::api::Receipt {
            model: model.into(),
            input_tokens: 3100,
            output_tokens: 420,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cost_usd,
            cost_without_cache_usd: cost_usd,
        }
    }

    /// An answer row at noon local time, `shift` away from the first day of
    /// this local month, stored as UTC.
    fn insert_answer_at_local(conn: &Connection, shift: &str, cost: Option<f64>) {
        conn.execute(
            "INSERT INTO answer_costs (model, input_tokens, output_tokens, cost_usd, created_at) \
             VALUES ('claude-sonnet-5', 1, 1, ?1, datetime(date('now', 'localtime', 'start of month', ?2) || ' 12:00:00', 'utc'))",
            rusqlite::params![cost, shift],
        )
        .expect("insert answer at local time");
    }

    #[test]
    fn month_spend_is_zero_for_a_legacy_db() {
        // A DB from before V3: captures exist, but no answer has a cost row.
        let conn = Connection::open_in_memory().unwrap();
        create_schema(&conn).unwrap();
        run_migrations(&conn).unwrap();
        insert_conversation(&conn, 5, Some(&convo(&["A"])));
        assert_eq!(
            month_spend(&conn).unwrap(),
            MonthSpend { cost_usd: 0.0, answers: 0, unpriced: 0 }
        );
    }

    #[test]
    fn month_spend_sums_priced_answers_and_counts_unpriced_ones() {
        let conn = migrated_db();
        insert_answer(&conn, &receipt("claude-opus-5", Some(0.0260))).unwrap();
        insert_answer(&conn, &receipt("claude-sonnet-5", Some(0.0104))).unwrap();
        insert_answer(&conn, &receipt("claude-future-9", None)).unwrap();
        let spend = month_spend(&conn).unwrap();
        assert_eq!(spend.answers, 3);
        assert_eq!(spend.unpriced, 1);
        assert!((spend.cost_usd - 0.0364).abs() < 1e-9, "{}", spend.cost_usd);
    }

    #[test]
    fn month_spend_counts_the_local_month_only() {
        let conn = migrated_db();
        insert_answer_at_local(&conn, "+0 days", Some(1.0));
        insert_answer_at_local(&conn, "+0 days", Some(0.5));
        // Last day of the previous month and first day of the next one.
        insert_answer_at_local(&conn, "-1 days", Some(10.0));
        insert_answer_at_local(&conn, "+1 months", Some(20.0));
        let spend = month_spend(&conn).unwrap();
        assert_eq!(spend.answers, 2);
        assert!((spend.cost_usd - 1.5).abs() < 1e-9);
    }

    #[test]
    fn answer_costs_migration_is_idempotent_and_survives_history_clearing() {
        let conn = migrated_db();
        insert_answer(&conn, &receipt("claude-opus-5", Some(0.05))).unwrap();
        run_migrations(&conn).expect("second run");
        conn.execute("DELETE FROM captures", []).unwrap();
        assert_eq!(month_spend(&conn).unwrap().answers, 1);
    }

    #[test]
    fn latest_image_breaks_same_second_ties_by_insertion_order() {
        let conn = migrated_db();
        insert_conversation(&conn, 0, Some(&convo(&["FIRST"])));
        insert_conversation(&conn, 0, Some(&convo(&["SECOND"])));
        assert_eq!(latest_image(&conn).unwrap().as_deref(), Some("SECOND"));
    }
}
