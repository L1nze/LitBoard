//! 独立向量索引 `vec.db` 存储与余弦相似度检索实现。

use crate::db_ops::now_ms;
use crate::error::ResearchError;
use crate::models::{VecCoverage, VecEntry, VectorReadiness};
pub(crate) use crate::vec_search::{cosine_search, pending_embeddings};
use rusqlite::{Connection, OptionalExtension, params};

/// 用于跨库事务回滚的向量行快照。
#[derive(Debug, Clone)]
pub(crate) struct VecRowBackup {
    pub work_id: String,
    pub model: String,
    pub dim: i64,
    pub recipe: i32,
    pub content_hash: String,
    pub vec_blob: Vec<u8>,
    pub updated_at: i64,
}

/// 将 `f32` 向量编码为小端字节串。
pub fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for &v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

/// 将小端字节串解码为 `f32` 向量，长度非 4 的倍数返回 `None`。
pub fn decode_f32_le(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4);
    for chunk in bytes.as_chunks::<4>().0 {
        out.push(f32::from_le_bytes(*chunk));
    }
    Some(out)
}

/// 批量 UPSERT 向量行到 `vec.db`。
pub(crate) fn vec_put(vec: &mut Connection, batch: &[VecEntry]) -> Result<usize, ResearchError> {
    if batch.is_empty() {
        return Ok(0);
    }
    let tx = vec.transaction()?;
    let now = now_ms();
    let mut count = 0usize;
    for entry in batch {
        if entry.work_id.is_empty() || entry.vector.is_empty() {
            continue;
        }
        tx.execute(
            "INSERT INTO vecs(work_id, model, dim, recipe, content_hash, vec, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(work_id) DO UPDATE SET
               model = excluded.model, dim = excluded.dim, recipe = excluded.recipe,
               content_hash = excluded.content_hash, vec = excluded.vec, updated_at = excluded.updated_at",
            params![
                entry.work_id,
                entry.model,
                entry.vector.len() as i64,
                entry.recipe,
                entry.content_hash,
                encode_f32_le(&entry.vector),
                now,
            ],
        )?;
        count += 1;
    }
    tx.commit()?;
    Ok(count)
}

/// 删除指定文献列表的向量记录。
pub(crate) fn vec_delete(vec: &mut Connection, work_ids: &[String]) -> Result<(), ResearchError> {
    if work_ids.is_empty() {
        return Ok(());
    }
    let tx = vec.transaction()?;
    for id in work_ids {
        tx.execute("DELETE FROM vecs WHERE work_id = ?1", [id])?;
    }
    tx.commit()?;
    Ok(())
}

/// 清空整个向量缓存表。
pub(crate) fn vec_clear(vec: &Connection) -> Result<(), ResearchError> {
    vec.execute("DELETE FROM vecs", [])?;
    Ok(())
}

/// 读取单条待删除向量的回滚快照。
fn read_vec_backup(conn: &Connection, id: &str) -> Result<Option<VecRowBackup>, ResearchError> {
    let row = conn
        .query_row(
            "SELECT work_id, model, dim, recipe, content_hash, vec, updated_at FROM vecs WHERE work_id = ?1",
            [id],
            |r| {
                Ok(VecRowBackup {
                    work_id: r.get(0)?,
                    model: r.get(1)?,
                    dim: r.get(2)?,
                    recipe: r.get(3)?,
                    content_hash: r.get(4)?,
                    vec_blob: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// 跨库删向量前先备份快照（单事务原子删除），便于主库回滚时恢复。
pub(crate) fn drop_stale_vectors(
    vec: &Connection,
    ids: &[String],
) -> Result<Vec<VecRowBackup>, ResearchError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let tx = vec.unchecked_transaction()?;
    let mut backups = Vec::new();
    for id in ids {
        if let Some(item) = read_vec_backup(&tx, id)? {
            tx.execute("DELETE FROM vecs WHERE work_id = ?1", [&item.work_id])?;
            backups.push(item);
        }
    }
    tx.commit()?;
    Ok(backups)
}

/// 主库事务回滚时恢复已删除的向量快照（单事务原子恢复）。
pub(crate) fn restore_vec_rows(
    vec: &Connection,
    rows: &[VecRowBackup],
) -> Result<(), ResearchError> {
    if rows.is_empty() {
        return Ok(());
    }
    let tx = vec.unchecked_transaction()?;
    for row in rows {
        tx.execute(
            "INSERT INTO vecs(work_id, model, dim, recipe, content_hash, vec, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(work_id) DO NOTHING",
            params![
                row.work_id,
                row.model,
                row.dim,
                row.recipe,
                row.content_hash,
                row.vec_blob,
                row.updated_at,
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// 统计当前模型+配方下的向量覆盖度。
pub(crate) fn vec_coverage(
    vec: &Connection,
    model: &str,
    recipe: i32,
) -> Result<VecCoverage, ResearchError> {
    let total: i64 = vec.query_row("SELECT COUNT(*) FROM vecs", [], |r| r.get(0))?;
    let matched: i64 = if !model.is_empty() || recipe > 0 {
        vec.query_row(
            "SELECT COUNT(*) FROM vecs WHERE model = ?1 AND recipe = ?2",
            params![model, recipe],
            |r| r.get(0),
        )?
    } else {
        total
    };
    Ok(VecCoverage { total: total as usize, matched: matched as usize })
}

/// 根据配置状态与向量覆盖判定语义检索是否就绪。
pub fn vector_readiness(configured: bool, coverage: VecCoverage) -> VectorReadiness {
    if !configured {
        return VectorReadiness::Unconfigured;
    }
    if coverage.matched > 0 {
        VectorReadiness::Ready
    } else if coverage.total > 0 {
        VectorReadiness::StaleModel
    } else {
        VectorReadiness::Unconfigured
    }
}
