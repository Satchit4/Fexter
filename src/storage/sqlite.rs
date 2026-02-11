use std::{fs, path::Path};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};

use crate::{
    error::{FexterError, Result},
    models::{AnalysisResult, BacktestResult, Watchlist},
};

pub struct Storage {
    conn: Connection,
}

impl Storage {
    pub fn new(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Ok(Self { conn })
    }

    pub fn init(&self) -> Result<()> {
        let migration = include_str!("../../migrations/0001_init.sql");
        self.conn.execute_batch(migration)?;
        Ok(())
    }

    pub fn create_watchlist(&self, name: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO watchlists (name, created_at) VALUES (?1, ?2)",
            params![name, Utc::now().timestamp()],
        )?;
        Ok(())
    }

    pub fn add_watchlist_item(&self, name: &str, ticker: &str) -> Result<()> {
        self.create_watchlist(name)?;

        let watchlist_id: i64 = self
            .conn
            .query_row(
                "SELECT id FROM watchlists WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .map_err(|_| FexterError::Validation(format!("watchlist {name} not found")))?;

        self.conn.execute(
            "INSERT OR IGNORE INTO watchlist_items (watchlist_id, ticker, added_at) VALUES (?1, ?2, ?3)",
            params![watchlist_id, ticker.to_uppercase(), Utc::now().timestamp()],
        )?;
        Ok(())
    }

    pub fn remove_watchlist_item(&self, name: &str, ticker: &str) -> Result<()> {
        let watchlist_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM watchlists WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(id) = watchlist_id {
            self.conn.execute(
                "DELETE FROM watchlist_items WHERE watchlist_id = ?1 AND ticker = ?2",
                params![id, ticker.to_uppercase()],
            )?;
        }

        Ok(())
    }

    pub fn list_watchlists(&self) -> Result<Vec<Watchlist>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name FROM watchlists ORDER BY name ASC")?;
        let rows = stmt.query_map([], |row| {
            let id: i64 = row.get(0)?;
            let name: String = row.get(1)?;
            Ok((id, name))
        })?;

        let mut watchlists = Vec::new();
        for row in rows {
            let (id, name) = row?;
            let mut item_stmt = self.conn.prepare(
                "SELECT ticker FROM watchlist_items WHERE watchlist_id = ?1 ORDER BY ticker ASC",
            )?;
            let items = item_stmt
                .query_map(params![id], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<String>, _>>()?;

            watchlists.push(Watchlist {
                name,
                tickers: items,
            });
        }

        Ok(watchlists)
    }

    pub fn cache_set<T: Serialize>(&self, key: &str, value: &T, ttl_seconds: i64) -> Result<()> {
        let payload = serde_json::to_string(value)?;
        self.conn.execute(
            r#"
            INSERT INTO cache_market_data (cache_key, payload, fetched_at, ttl_seconds)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(cache_key) DO UPDATE SET
                payload = excluded.payload,
                fetched_at = excluded.fetched_at,
                ttl_seconds = excluded.ttl_seconds
            "#,
            params![key, payload, Utc::now().timestamp(), ttl_seconds],
        )?;
        Ok(())
    }

    pub fn cache_get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let row: Option<(String, i64, i64)> = self
            .conn
            .query_row(
                "SELECT payload, fetched_at, ttl_seconds FROM cache_market_data WHERE cache_key = ?1",
                params![key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;

        let Some((payload, fetched_at, ttl_seconds)) = row else {
            return Ok(None);
        };

        let age = Utc::now().timestamp() - fetched_at;
        if age > ttl_seconds {
            return Ok(None);
        }

        let parsed = serde_json::from_str::<T>(&payload)?;
        Ok(Some(parsed))
    }

    pub fn save_analysis_run(&self, result: &AnalysisResult) -> Result<()> {
        self.conn.execute(
            "INSERT INTO analysis_runs (ticker, payload, created_at) VALUES (?1, ?2, ?3)",
            params![
                result.ticker,
                serde_json::to_string(result)?,
                Utc::now().timestamp()
            ],
        )?;
        Ok(())
    }

    pub fn save_backtest_run(&self, result: &BacktestResult) -> Result<()> {
        self.conn.execute(
            "INSERT INTO backtest_runs (name, payload, created_at) VALUES (?1, ?2, ?3)",
            params![
                result.name,
                serde_json::to_string(result)?,
                Utc::now().timestamp()
            ],
        )?;

        let run_id = self.conn.last_insert_rowid();

        for trade in &result.trades {
            self.conn.execute(
                "INSERT INTO backtest_trades (run_id, ticker, entry_date, exit_date, entry_price, exit_price, pnl_pct, reason) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    run_id,
                    trade.ticker,
                    trade.entry_date.to_string(),
                    trade.exit_date.to_string(),
                    trade.entry_price,
                    trade.exit_price,
                    trade.pnl_pct,
                    trade.reason,
                ],
            )?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn watchlist_crud_and_cache_work() {
        let dir = tempdir().expect("temp dir");
        let db_path = dir.path().join("fexter.db");

        let storage = Storage::new(db_path).expect("open db");
        storage.init().expect("init db");

        storage.create_watchlist("core").expect("create watchlist");
        storage
            .add_watchlist_item("core", "aapl")
            .expect("add item");
        storage
            .add_watchlist_item("core", "msft")
            .expect("add item");

        let lists = storage.list_watchlists().expect("list watchlists");
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].tickers.len(), 2);

        storage
            .cache_set("quote:AAPL", &vec![1, 2, 3], 3600)
            .expect("set cache");
        let cached: Option<Vec<i32>> = storage.cache_get("quote:AAPL").expect("get cache");
        assert_eq!(cached, Some(vec![1, 2, 3]));
    }
}
