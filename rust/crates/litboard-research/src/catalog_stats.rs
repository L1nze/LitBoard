//! 调研库目录的覆盖率与热门来源、主题统计。

use super::*;
use serde_json::{Value, json};

impl CatalogReader {
    /// 从当前只读快照汇总题录与正文覆盖，返回有界结构化统计。
    pub fn stats(&self) -> Result<Value, ResearchError> {
        self.check()?;
        let tx = self.conn.unchecked_transaction()?;
        let (total, abstracts, fulltexts, oa, min_year, max_year, sources, searches): (i64, i64, i64, i64, Option<i64>, Option<i64>, i64, i64) = tx.query_row(
            "SELECT count(*), count(nullif(trim(abstract),'')),
             count(CASE WHEN EXISTS(SELECT 1 FROM works_fulltext f WHERE f.work_id=works.id AND trim(f.content)!='') THEN 1 END),
             count(CASE WHEN is_oa=1 THEN 1 END), min(year), max(year),
             count(DISTINCT CASE WHEN trim(source_id)!='' THEN 'id:'||source_id WHEN trim(source_name)!='' THEN 'name:'||source_name END),
             (SELECT count(*) FROM searches) FROM works", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?)))?;
        let top_sources = self.top_sources()?;
        let top_concepts = self.top_concepts()?;
        self.check()?;
        tx.commit()?;
        Ok(json!({"ok":true,"total":total,"withAbstract":abstracts,"withFulltext":fulltexts,"oaCount":oa,"sourceCount":sources,"searches":searches,
            "abstractPercent":percent(abstracts,total),"fulltextPercent":percent(fulltexts,total),"oaPercent":percent(oa,total),
            "minYear":min_year,"maxYear":max_year,"topSources":top_sources,"topConcepts":top_concepts,
            "notes":["主题统计按已存概念标签的文献数聚合；当前调研库不保存主题关联分值"]}))
    }

    /// 按题录数量汇总前十来源及开放比例。
    fn top_sources(&self) -> Result<Vec<Value>, ResearchError> {
        let mut stmt = self.conn.prepare("SELECT coalesce(nullif(max(source_name),''),max(source_id),'(unknown)'), coalesce(max(source_id),''), count(*),
            count(CASE WHEN is_oa=1 THEN 1 END) FROM works WHERE trim(source_id)!='' OR trim(source_name)!=''
            GROUP BY CASE WHEN trim(source_id)!='' THEN 'id:'||source_id ELSE 'name:'||source_name END ORDER BY count(*) DESC, 1 LIMIT 10")?;
        let rows = stmt.query_map([], |r| {
            let (name, id, count, oa): (String,String,i64,i64) = (r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?);
            Ok(json!({"name":rows::clip_text(&name,48).0,"sourceId":rows::clip_text(&id,48).0,"count":count,"oaPercent":percent(oa,count)}))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 按文献数统计前十概念标签。
    fn top_concepts(&self) -> Result<Vec<Value>, ResearchError> {
        let mut stmt = self.conn.prepare("WITH concepts AS (SELECT w.id, CASE j.type WHEN 'text' THEN j.value WHEN 'object' THEN json_extract(j.value,'$.display_name') END AS name
            FROM works w,json_each(CASE WHEN json_valid(w.concepts_json) THEN CASE WHEN json_type(w.concepts_json)='array' THEN w.concepts_json ELSE '[]' END ELSE '[]' END) j)
            SELECT name,count(DISTINCT id) FROM concepts WHERE typeof(name)='text' AND trim(name)!='' GROUP BY name ORDER BY count(DISTINCT id) DESC,name LIMIT 10")?;
        let rows = stmt.query_map([], |r| Ok(json!({"name":rows::clip_text(&r.get::<_,String>(0)?,48).0,"count":r.get::<_,i64>(1)?})))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

/// 计算保留一位小数的百分比并处理总数为零。
fn percent(n: i64, total: i64) -> f64 {
    if total == 0 { 0.0 } else { ((n as f64 / total as f64) * 1000.0).round() / 10.0 }
}
