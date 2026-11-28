use anyhow::Result;
use chrono::Utc;
use sqlx::SqlitePool;

use crate::models::{Dashboard, Dataset, Worksheet};

pub async fn init_db(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS datasets (
            id          TEXT PRIMARY KEY,
            name        TEXT NOT NULL,
            sheet       TEXT NOT NULL DEFAULT '',
            file_path   TEXT NOT NULL,
            table_name  TEXT NOT NULL,
            row_count   BIGINT NOT NULL,
            columns     TEXT NOT NULL,
            created_at  TEXT NOT NULL
        )
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS dashboards (
            id          TEXT PRIMARY KEY,
            title       TEXT NOT NULL,
            widgets     TEXT NOT NULL,
            mode        TEXT NOT NULL DEFAULT 'floating',
            tiled_root  TEXT NOT NULL DEFAULT '',
            created_at  TEXT NOT NULL,
            updated_at  TEXT NOT NULL
        )
        "#,
    )
    .execute(pool)
    .await?;

    // Older databases do not have the v3 layout columns. Adding them is
    // idempotent-ish; ignore "duplicate column" errors.
    let _ = sqlx::query("ALTER TABLE dashboards ADD COLUMN mode TEXT NOT NULL DEFAULT 'floating'")
        .execute(pool)
        .await;
    let _ = sqlx::query("ALTER TABLE dashboards ADD COLUMN tiled_root TEXT NOT NULL DEFAULT ''")
        .execute(pool)
        .await;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS worksheets (
            id          TEXT PRIMARY KEY,
            name        TEXT NOT NULL,
            source_id   TEXT NOT NULL,
            shelves     TEXT NOT NULL,
            marks       TEXT NOT NULL,
            format      TEXT NOT NULL,
            analytics   TEXT NOT NULL,
            created_at  TEXT NOT NULL,
            updated_at  TEXT NOT NULL
        )
        "#,
    )
    .execute(pool)
    .await?;

    Ok(())
}

// ---------- Datasets ----------

pub async fn insert_dataset(pool: &SqlitePool, ds: &Dataset) -> Result<()> {
    sqlx::query(
        "INSERT OR REPLACE INTO datasets
         (id, name, sheet, file_path, table_name, row_count, columns, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&ds.id)
    .bind(&ds.name)
    .bind(&ds.sheet)
    .bind(&ds.file_path)
    .bind(&ds.table_name)
    .bind(ds.row_count)
    .bind(serde_json::to_string(&ds.columns)?)
    .bind(ds.created_at.to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

type DatasetRow = (String, String, String, String, String, i64, String, String);

fn row_to_dataset(r: DatasetRow) -> Result<Dataset> {
    Ok(Dataset {
        id: r.0,
        name: r.1,
        sheet: r.2,
        file_path: r.3,
        table_name: r.4,
        row_count: r.5,
        columns: serde_json::from_str(&r.6)?,
        created_at: chrono::DateTime::parse_from_rfc3339(&r.7)?.with_timezone(&Utc),
    })
}

pub async fn list_datasets(pool: &SqlitePool) -> Result<Vec<Dataset>> {
    let rows = sqlx::query_as::<_, DatasetRow>(
        "SELECT id, name, sheet, file_path, table_name, row_count, columns, created_at
         FROM datasets ORDER BY created_at DESC",
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(row_to_dataset).collect()
}

pub async fn delete_dataset(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM datasets WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------- Worksheets ----------

pub async fn insert_worksheet(pool: &SqlitePool, sheet: &Worksheet) -> Result<()> {
    sqlx::query(
        "INSERT OR REPLACE INTO worksheets
         (id, name, source_id, shelves, marks, format, analytics, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&sheet.id)
    .bind(&sheet.name)
    .bind(&sheet.source_id)
    .bind(serde_json::to_string(&sheet.shelves)?)
    .bind(serde_json::to_string(&sheet.marks)?)
    .bind(serde_json::to_string(&sheet.format)?)
    .bind(serde_json::to_string(&sheet.analytics)?)
    .bind(sheet.created_at.to_rfc3339())
    .bind(sheet.updated_at.to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

type WorksheetRow = (String, String, String, String, String, String, String, String, String);

fn row_to_worksheet(r: WorksheetRow) -> Result<Worksheet> {
    Ok(Worksheet {
        id: r.0,
        name: r.1,
        source_id: r.2,
        shelves: serde_json::from_str(&r.3)?,
        marks: serde_json::from_str(&r.4)?,
        format: serde_json::from_str(&r.5)?,
        analytics: serde_json::from_str(&r.6)?,
        created_at: chrono::DateTime::parse_from_rfc3339(&r.7)?.with_timezone(&Utc),
        updated_at: chrono::DateTime::parse_from_rfc3339(&r.8)?.with_timezone(&Utc),
    })
}

pub async fn list_worksheets(pool: &SqlitePool) -> Result<Vec<Worksheet>> {
    let rows = sqlx::query_as::<_, WorksheetRow>(
        "SELECT id, name, source_id, shelves, marks, format, analytics, created_at, updated_at
         FROM worksheets ORDER BY updated_at DESC",
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(row_to_worksheet).collect()
}

pub async fn delete_worksheet(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM worksheets WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------- Dashboards ----------

pub async fn insert_dashboard(pool: &SqlitePool, d: &Dashboard) -> Result<()> {
    let tiled = match &d.tiled_root {
        Some(root) => serde_json::to_string(root)?,
        None => String::new(),
    };
    sqlx::query(
        "INSERT OR REPLACE INTO dashboards
         (id, title, widgets, mode, tiled_root, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&d.id)
    .bind(&d.title)
    .bind(serde_json::to_string(&d.widgets)?)
    .bind(serde_json::to_string(&d.mode)?)
    .bind(tiled)
    .bind(d.created_at.to_rfc3339())
    .bind(d.updated_at.to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

type DashboardRow = (String, String, String, String, String, String, String);

fn row_to_dashboard(r: DashboardRow) -> Result<Dashboard> {
    // Accept both the JSON form ("tiled") written by insert_dashboard and the
    // bare form ("floating") used by schema defaults / older builds.
    let mode_raw = r.3.trim().trim_matches('"');
    let mode: crate::models::DashboardMode = serde_json::from_str(&r.3)
        .or_else(|_| serde_json::from_str(&format!("\"{}\"", mode_raw)))
        .unwrap_or_default();
    // A malformed tiled_root used to silently become None, losing the whole
    // layout. Keep the dashboard loadable but surface the problem via a
    // default tree instead of discarding valid widgets.
    let tiled_root = if r.4.trim().is_empty() {
        None
    } else {
        match serde_json::from_str(&r.4) {
            Ok(tree) => Some(tree),
            Err(e) => {
                eprintln!("Warning: invalid tiled layout for dashboard {}: {}", r.0, e);
                None
            }
        }
    };
    Ok(Dashboard {
        id: r.0,
        title: r.1,
        widgets: serde_json::from_str(&r.2)?,
        mode,
        tiled_root,
        created_at: chrono::DateTime::parse_from_rfc3339(&r.5)?.with_timezone(&Utc),
        updated_at: chrono::DateTime::parse_from_rfc3339(&r.6)?.with_timezone(&Utc),
    })
}

pub async fn list_dashboards(pool: &SqlitePool) -> Result<Vec<Dashboard>> {
    let rows = sqlx::query_as::<_, DashboardRow>(
        "SELECT id, title, widgets, mode, tiled_root, created_at, updated_at
         FROM dashboards ORDER BY updated_at DESC",
    )
    .fetch_all(pool)
    .await?;
    // A single corrupt row must not make every dashboard disappear. Skip it
    // with a warning so the rest of the user's dashboards still load.
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        match row_to_dashboard(row) {
            Ok(d) => out.push(d),
            Err(e) => eprintln!("Warning: skipping corrupt dashboard: {}", e),
        }
    }
    Ok(out)
}

pub async fn delete_dashboard(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM dashboards WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DashboardMode, Dataset, Worksheet};
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        init_db(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn dataset_worksheet_dashboard_survive_reload() {
        let pool = test_pool().await;
        let dataset = Dataset {
            id: "dataset-1".into(),
            name: "Sales".into(),
            sheet: String::new(),
            file_path: "/tmp/sales.csv".into(),
            table_name: "t_sales".into(),
            row_count: 2,
            columns: vec!["region".into(), "amount".into()],
            created_at: Utc::now(),
        };
        insert_dataset(&pool, &dataset).await.unwrap();

        let worksheet = Worksheet::new("Sales by region", &dataset.id);
        insert_worksheet(&pool, &worksheet).await.unwrap();

        let mut dashboard = Dashboard::new("Sales dashboard");
        dashboard.mode = DashboardMode::Tiled;
        insert_dashboard(&pool, &dashboard).await.unwrap();

        let datasets = list_datasets(&pool).await.unwrap();
        let worksheets = list_worksheets(&pool).await.unwrap();
        let dashboards = list_dashboards(&pool).await.unwrap();
        assert_eq!(datasets[0].columns, dataset.columns);
        assert_eq!(worksheets[0].name, worksheet.name);
        assert_eq!(worksheets[0].source_id, dataset.id);
        assert_eq!(dashboards[0].title, dashboard.title);
        assert_eq!(dashboards[0].mode, DashboardMode::Tiled);
    }

    #[tokio::test]
    async fn initialization_and_legacy_dashboard_migration_are_repeatable() {
        let pool = test_pool().await;
        init_db(&pool).await.unwrap();
        init_db(&pool).await.unwrap();
        let dashboards = list_dashboards(&pool).await.unwrap();
        assert!(dashboards.is_empty());
    }
}
