use super::*;
use litboard_research::{ResearchDb, ResearchWork, WorkQuery};
use rusqlite::Connection;
use std::fs;
use tempfile::TempDir;

#[path = "research_storage_move_tests.rs"]
mod move_tests;

/// 创建独立于用户数据的配置和文献库目录。
fn roots() -> (TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let cfg = temp.path().join("cfg");
    let lib = temp.path().join("lib");
    fs::create_dir_all(&cfg).unwrap();
    fs::create_dir_all(&lib).unwrap();
    (temp, cfg, lib)
}

/// 打开调研库并写入指定测试条目，返回活跃连接。
fn old_db(dir: &Path, id: &str) -> ResearchDb {
    let mut db = ResearchDb::open(dir).unwrap();
    db.upsert_works(&[ResearchWork {
        id: id.into(),
        title: format!("文献 {id}"),
        ..Default::default()
    }])
    .unwrap();
    db
}

/// 读取调研库条目 ID 并按固定顺序排列。
fn ids(dir: &Path) -> Vec<String> {
    let db = ResearchDb::open(dir).unwrap();
    let mut ids = db
        .query_works(&WorkQuery {
            limit: 100,
            ..Default::default()
        })
        .unwrap()
        .works
        .into_iter()
        .map(|w| w.id)
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

/// 验证热 WAL 迁移、重启幂等及旧向量文件保留。
#[test]
fn migrates_live_config_wal_and_restart_preserves_new_catalog_writes() {
    let (_temp, cfg, lib) = roots();
    let old = cfg.join("research");
    let writer = old_db(&old, "old");
    assert!(old.join("research.db-wal").is_file());
    for name in ["vec.db", "vec.db-wal", "vec.db-shm", "vec.db-journal"] {
        fs::write(old.join(name), name).unwrap();
    }
    prepare(&cfg, &lib).unwrap();
    let _current = old_db(&lib, "new");
    prepare(&cfg, &lib).unwrap();
    assert_eq!(ids(&lib), ["new", "old"]);
    assert_eq!(ids(&old), ["old"]);
    assert!(old.join(OWNER_RECORD).is_file());
    assert!(lib.join(RESEARCH_MIGRATION_RECORD).is_file());
    for name in ["vec.db", "vec.db-wal", "vec.db-shm", "vec.db-journal"] {
        assert_eq!(fs::read_to_string(old.join(name)).unwrap(), name);
        assert!(!lib.join(name).exists());
    }
    drop(writer);
    // 旧连接关闭导致 WAL 归档时，仅刷新来源状态，禁止再次导入。
    prepare(&cfg, &lib).unwrap();
    prepare(&cfg, &lib).unwrap();
    assert_eq!(ids(&lib), ["new", "old"]);
}

/// 两处旧库或已有目标内容冲突时保留原件。
#[test]
fn different_old_libraries_or_existing_target_are_conflicts() {
    let (_temp, cfg, lib) = roots();
    let cfg_old = cfg.join("research");
    let lib_old = lib.join("research");
    drop(old_db(&cfg_old, "config"));
    drop(old_db(&lib_old, "library"));
    assert!(prepare(&cfg, &lib).unwrap_err().contains("冲突"));
    assert!(!lib.join("research.db").exists());
    assert_eq!(ids(&cfg_old), ["config"]);
    assert_eq!(ids(&lib_old), ["library"]);
    fs::remove_dir_all(&lib_old).unwrap();
    drop(old_db(&lib, "target"));
    assert!(prepare(&cfg, &lib).unwrap_err().contains("冲突"));
    assert_eq!(ids(&lib), ["target"]);
    assert!(!cfg_old.join(OWNER_RECORD).exists());
}

/// 已归属的旧库禁止跨文献库重复导入。
#[test]
fn claimed_config_cannot_be_imported_into_another_library() {
    let (temp, cfg, lib) = roots();
    let old = cfg.join("research");
    drop(old_db(&old, "old"));
    prepare(&cfg, &lib).unwrap();
    let other = temp.path().join("other");
    fs::create_dir(&other).unwrap();
    assert!(prepare(&cfg, &other).unwrap_err().contains("归属"));
    assert!(!other.join("research.db").exists());
    assert_eq!(ids(&lib), ["old"]);
    fs::remove_file(lib.join("research.db")).unwrap();
    assert!(prepare(&cfg, &lib).unwrap_err().contains("缺失"));
    assert!(!lib.join("research.db").exists());
}

/// 相同旧库及目标可幂等登记，旧库后续变化明确报错。
#[test]
fn equivalent_old_databases_and_identical_existing_target_are_idempotent() {
    let (_temp, cfg, lib) = roots();
    let first = cfg.join("research");
    let second = lib.join("research");
    drop(old_db(&first, "old"));
    fs::create_dir(&second).unwrap();
    litboard_db::copy_database(&first.join("research.db"), &second.join("research.db")).unwrap();
    litboard_db::copy_database(&first.join("research.db"), &lib.join("research.db")).unwrap();
    prepare(&cfg, &lib).unwrap();
    prepare(&cfg, &lib).unwrap();
    assert_eq!(ids(&lib), ["old"]);
    assert!(first.join(OWNER_RECORD).is_file());
    assert!(second.join(OWNER_RECORD).is_file());
    drop(old_db(&second, "changed"));
    assert!(prepare(&cfg, &lib).unwrap_err().contains("变化"));
    assert_eq!(ids(&lib), ["old"]);
}

/// 缓存目录和游离 WAL 保持原样，禁止误用或替换。
#[test]
fn cache_and_orphan_wal_are_never_opened_or_replaced() {
    let (temp, cfg, lib) = roots();
    for name in [".ai_cache", ".AI-CACHE"] {
        let cache = temp.path().join(name);
        fs::create_dir_all(cache.join("nested")).unwrap();
        fs::write(cache.join("research.db"), b"untouched cache").unwrap();
        assert!(
            prepare(&cfg, &cache.join("nested"))
                .unwrap_err()
                .contains("LitMCP")
        );
        assert!(prepare(&cache, &lib).unwrap_err().contains("LitMCP"));
        assert_eq!(
            fs::read(cache.join("research.db")).unwrap(),
            b"untouched cache"
        );
        assert!(!cache.join("nested/research.db").exists());
    }
    let old = lib.join("research");
    drop(old_db(&old, "old"));
    fs::write(lib.join("research.db-wal"), b"orphan").unwrap();
    assert!(prepare(&cfg, &lib).unwrap_err().contains("日志"));
    assert_eq!(fs::read(lib.join("research.db-wal")).unwrap(), b"orphan");
    assert!(!old.join(OWNER_RECORD).exists());
}

/// 拒绝无 LitBoard 调研表结构的 SQLite 文件并保留数据。
#[test]
fn rejects_unrelated_sqlite_and_keeps_invalid_old_database() {
    let (_temp, cfg, lib) = roots();
    let old = cfg.join("research");
    fs::create_dir(&old).unwrap();
    let db = Connection::open(old.join("research.db")).unwrap();
    db.execute_batch("CREATE TABLE unrelated(x); INSERT INTO unrelated VALUES('retain');")
        .unwrap();
    assert!(prepare(&cfg, &lib).unwrap_err().contains("缺少 works"));
    assert!(!lib.join("research.db").exists());
    assert_eq!(
        db.query_row("SELECT x FROM unrelated", [], |row| row.get::<_, String>(0))
            .unwrap(),
        "retain"
    );
}
