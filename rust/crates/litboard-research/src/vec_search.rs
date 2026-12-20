//! 独立向量索引的待嵌入扫描与余弦相似度检索实现。

use crate::error::ResearchError;
use crate::models::{PendingEmbedding, ResearchWork, VecHit};
use crate::normalize::{embedding_hash, embedding_text};
use crate::vec_store::decode_f32_le;
use rusqlite::{Connection, params};
use std::collections::{HashMap, HashSet};

/// 扫描尚未具备当前模型+配方向量的有文本条目。
pub(crate) fn pending_embeddings(
    works: &Connection,
    vec: &Connection,
    model: &str,
    recipe: i32,
    limit: usize,
) -> Result<Vec<PendingEmbedding>, ResearchError> {
    let cap = limit.clamp(1, 5000);
    let existing = load_existing_vec_ids(vec, model, recipe)?;
    let mut wstmt = works.prepare(
        "SELECT id, title, abstract, concepts_json, keywords_json FROM works
         WHERE COALESCE(title, '') != '' OR COALESCE(abstract, '') != '' ORDER BY id",
    )?;
    let rows = wstmt.query_map([], map_embed_work)?;
    let mut out = Vec::new();
    for row in rows {
        if out.len() >= cap {
            break;
        }
        let work = row?;
        if !existing.contains(&work.id) {
            out.push(PendingEmbedding {
                text: embedding_text(&work),
                content_hash: embedding_hash(&work),
                work_id: work.id,
            });
        }
    }
    Ok(out)
}

/// 加载当前模型与配方下已有向量的文献 ID 集合。
fn load_existing_vec_ids(
    vec: &Connection,
    model: &str,
    recipe: i32,
) -> Result<HashSet<String>, ResearchError> {
    let mut existing = HashSet::new();
    let mut vstmt = vec.prepare("SELECT work_id FROM vecs WHERE model = ?1 AND recipe = ?2")?;
    for id in vstmt.query_map(params![model, recipe], |r| r.get::<_, String>(0))? {
        existing.insert(id?);
    }
    Ok(existing)
}

/// 映射嵌入计算所需的精简文献行。
fn map_embed_work(r: &rusqlite::Row<'_>) -> rusqlite::Result<ResearchWork> {
    Ok(ResearchWork {
        id: r.get(0)?,
        title: r.get(1)?,
        abstract_text: r.get(2)?,
        concepts: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
        keywords: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
        ..ResearchWork::default()
    })
}

/// 在同 `(model, recipe)` 向量空间内执行余弦相似度排序，支持按主表年份过滤。
#[allow(clippy::too_many_arguments)]
pub(crate) fn cosine_search(
    works: &Connection,
    vec: &Connection,
    query_vec: &[f32],
    model: &str,
    recipe: i32,
    year_from: Option<i32>,
    year_to: Option<i32>,
    limit: usize,
) -> Result<Vec<VecHit>, ResearchError> {
    let q_norm = l2_norm(query_vec);
    if query_vec.is_empty() || q_norm == 0.0 {
        return Ok(Vec::new());
    }
    let years = load_year_map(works)?;
    let candidates = query_vec_candidates(vec, model, recipe)?;
    let mut scored: Vec<VecHit> = candidates
        .into_iter()
        .filter(|(id, _)| year_in_range(years.get(id).copied().flatten(), year_from, year_to))
        .filter_map(|(id, blob)| score_candidate(&id, &blob, query_vec, q_norm))
        .collect();
    scored.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.work_id.cmp(&b.work_id)));
    scored.truncate(limit.clamp(1, 50));
    Ok(scored)
}

/// 按 `(model, recipe)` 读取候选向量行。
fn query_vec_candidates(
    vec: &Connection,
    model: &str,
    recipe: i32,
) -> Result<Vec<(String, Vec<u8>)>, ResearchError> {
    let mut stmt = if !model.is_empty() || recipe > 0 {
        vec.prepare("SELECT work_id, vec FROM vecs WHERE model = ?1 AND recipe = ?2")?
    } else {
        vec.prepare("SELECT work_id, vec FROM vecs")?
    };
    let mut out = Vec::new();
    let mapper = |r: &rusqlite::Row<'_>| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?));
    if !model.is_empty() || recipe > 0 {
        for item in stmt.query_map(params![model, recipe], mapper)? {
            out.push(item?);
        }
    } else {
        for item in stmt.query_map([], mapper)? {
            out.push(item?);
        }
    }
    Ok(out)
}

/// 计算单条候选向量与查询向量的余弦相似度。
fn score_candidate(id: &str, blob: &[u8], query_vec: &[f32], q_norm: f32) -> Option<VecHit> {
    let v = decode_f32_le(blob)?;
    if v.len() != query_vec.len() {
        return None;
    }
    let v_norm = l2_norm(&v);
    if v_norm == 0.0 {
        return None;
    }
    let dot: f32 = query_vec.iter().zip(v.iter()).map(|(a, b)| a * b).sum();
    Some(VecHit { work_id: id.to_string(), score: dot / (q_norm * v_norm) })
}

/// 加载 `works` 表的 `id -> year` 映射用于跨库年份过滤。
fn load_year_map(works: &Connection) -> Result<HashMap<String, Option<i32>>, ResearchError> {
    let mut stmt = works.prepare("SELECT id, year FROM works")?;
    let mut map = HashMap::new();
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i32>>(1)?)))? {
        let (id, year) = row?;
        map.insert(id, year);
    }
    Ok(map)
}

/// 判断年份是否落在 `[year_from, year_to]` 闭区间内。
fn year_in_range(year: Option<i32>, from: Option<i32>, to: Option<i32>) -> bool {
    from.is_none_or(|lo| year.is_some_and(|y| y >= lo))
        && to.is_none_or(|hi| year.is_some_and(|y| y <= hi))
}

/// 计算向量 L2 范数。
fn l2_norm(v: &[f32]) -> f32 {
    v.iter().map(|x| x * x).sum::<f32>().sqrt()
}
