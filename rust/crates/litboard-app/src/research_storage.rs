//! 将两个已知的旧调研库位置迁入文献库根目录，保留原件与归属记录。

#[path = "research_storage_inspect.rs"]
mod inspect;
#[path = "research_storage_record.rs"]
mod record;

use inspect::Inspection;
use litboard_db::{
    RESEARCH_MIGRATION_RECORD, copy_database_guarded, research_database_exists,
    validate_research_directory,
};
use record::{
    Claim, Installed, Migration, OWNER_RECORD, SourceStamp, known_stamp, read_record,
    refresh_claim, unique_token,
};
use std::path::{Path, PathBuf};

/// 将底层错误转为可展示的迁移提示。
fn error(e: impl ToString) -> String {
    e.to_string()
}

/// 仅在文献库根目录安装一致性快照，不探测其他项目缓存。
pub(crate) fn prepare(config: &Path, library: &Path) -> Result<(), String> {
    let config = validate_research_directory(config).map_err(error)?;
    let library = validate_research_directory(library)
        .map_err(error)?
        .ok_or("文献库目录不存在")?;
    let target = library.join("research.db");
    let exists = research_database_exists(&target).map_err(error)?;
    let record_path = library.join(RESEARCH_MIGRATION_RECORD);
    let migration: Option<Migration> = read_record(&record_path)?;
    let sources = find_sources(config.as_deref(), &library)?;
    if let Some(migration) = migration {
        if !exists {
            return Err("已迁移调研库缺失，请恢复根目录 research.db；旧库已保留".into());
        }
        return verify_previous(&migration, &sources);
    }
    migrate_sources(&target, &record_path, exists, &sources)
}

/// 首次迁移时核对旧库内容与已有目标，再安装归属记录和快照。
fn migrate_sources(
    target: &Path,
    record_path: &Path,
    exists: bool,
    sources: &[Source],
) -> Result<(), String> {
    if sources.is_empty() {
        return Ok(());
    }
    let inspections = inspect_sources(sources)?;
    let chosen = choose_source(&inspections)?;
    let current = inspect_target(target, exists, chosen)?;
    install(
        target,
        record_path,
        current.as_ref(),
        sources,
        &inspections,
        chosen,
    )
}

/// 已有目标必须与选中的旧库一致，冲突时保留原件。
fn inspect_target(
    target: &Path,
    exists: bool,
    chosen: &Inspection,
) -> Result<Option<Inspection>, String> {
    let current = exists.then(|| Inspection::open(target)).transpose()?;
    if current
        .as_ref()
        .is_some_and(|db| db.fingerprint != chosen.fingerprint)
    {
        return Err(format!(
            "根调研库与旧库数据冲突，保留两处文件：{}、{}",
            target.display(),
            chosen.path.display()
        ));
    }
    Ok(current)
}

struct Source {
    path: PathBuf,
    owner_path: PathBuf,
    claim: Option<Claim>,
}

/// 仅发现两个已知旧库位置，合并重复路径。
fn find_sources(config: Option<&Path>, library: &Path) -> Result<Vec<Source>, String> {
    let mut sources = Vec::new();
    for root in config.into_iter().chain(std::iter::once(library)) {
        let Some(dir) = validate_research_directory(&root.join("research")).map_err(error)? else {
            continue;
        };
        let path = dir.join("research.db");
        if !research_database_exists(&path).map_err(error)?
            || sources.iter().any(|src: &Source| src.path == path)
        {
            continue;
        }
        let owner_path = dir.join(OWNER_RECORD);
        let claim = read_record(&owner_path)?;
        sources.push(Source {
            path,
            owner_path,
            claim,
        });
    }
    Ok(sources)
}

/// 检查尚未归属的旧库，读取其逻辑内容指纹。
fn inspect_sources(sources: &[Source]) -> Result<Vec<Inspection>, String> {
    sources
        .iter()
        .map(|source| {
            if source.claim.is_some() {
                return Err(format!(
                    "旧调研库已归属其他文献库或迁移未完成：{}",
                    source.path.display()
                ));
            }
            Inspection::open(&source.path)
                .map_err(|e| format!("旧调研库 {} 无法迁移：{e}", source.path.display()))
        })
        .collect()
}

/// 优先选择有数据的旧库，禁止合并不同内容。
fn choose_source(sources: &[Inspection]) -> Result<&Inspection, String> {
    let chosen = sources.iter().find(|s| s.has_data).unwrap_or(&sources[0]);
    for source in sources {
        if source.has_data && source.fingerprint != chosen.fingerprint {
            return Err(format!(
                "两处旧调研库数据冲突，均已保留：{}、{}",
                chosen.path.display(),
                source.path.display()
            ));
        }
    }
    Ok(chosen)
}

/// 已知原件状态不变时仅检查归属与日志状态，启动不打开旧库。
fn verify_previous(migration: &Migration, sources: &[Source]) -> Result<(), String> {
    for source in sources {
        let claim = source
            .claim
            .as_ref()
            .filter(|claim| {
                claim.token == migration.token
                    && migration.fingerprints.contains(&claim.fingerprint)
            })
            .ok_or_else(|| format!("旧调研库归属冲突，已保留：{}", source.path.display()))?;
        let stamp = SourceStamp::read(&source.path)?;
        if known_stamp(&source.owner_path, claim, &stamp)? {
            continue;
        }
        let inspection = Inspection::open(&source.path)?;
        if inspection.fingerprint != claim.fingerprint {
            return Err(format!(
                "旧调研库在迁移后发生变化，已保留：{}",
                source.path.display()
            ));
        }
        let updated = Claim {
            stamp: SourceStamp::read(&source.path)?,
            ..claim.clone()
        };
        inspection.verify_unchanged()?;
        refresh_claim(&source.owner_path, claim, &updated)?;
    }
    Ok(())
}

/// 独占安装迁移记录与一致性快照，失败时回收本次新建文件。
fn install(
    target: &Path,
    record_path: &Path,
    current: Option<&Inspection>,
    sources: &[Source],
    inspections: &[Inspection],
    chosen: &Inspection,
) -> Result<(), String> {
    let migration = Migration {
        token: unique_token(),
        fingerprints: inspections.iter().map(|s| s.fingerprint.clone()).collect(),
    };
    let mut installed = Installed::default();
    install_claims(&mut installed, &migration, sources, inspections)?;
    installed.write_record(record_path, &migration)?;
    if let Some(current) = current {
        current.verify_unchanged()?;
    } else {
        let guard = copy_database_guarded(&chosen.path, target).map_err(error)?;
        installed.track(target);
        guard.verify_unchanged().map_err(error)?;
    }
    for source in inspections {
        source.verify_unchanged()?;
    }
    installed.commit();
    Ok(())
}

/// 为每个已核验的旧库独占登记归属及文件状态。
fn install_claims(
    installed: &mut Installed,
    migration: &Migration,
    sources: &[Source],
    inspections: &[Inspection],
) -> Result<(), String> {
    for (source, inspection) in sources.iter().zip(inspections) {
        let claim = Claim {
            token: migration.token.clone(),
            fingerprint: inspection.fingerprint.clone(),
            stamp: SourceStamp::read(&source.path)?,
        };
        inspection.verify_unchanged()?;
        installed.write_record(&source.owner_path, &claim)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "research_storage_tests.rs"]
mod tests;
