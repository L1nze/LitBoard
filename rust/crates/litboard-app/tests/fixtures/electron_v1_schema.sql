
      CREATE TABLE IF NOT EXISTS papers(
        id TEXT PRIMARY KEY,
        citekey TEXT, entry_type TEXT, title TEXT, year INTEGER, venue TEXT, doi TEXT,
        citations INTEGER, rating INTEGER, status TEXT,
        added_at INTEGER, updated_at INTEGER, deleted_at INTEGER,
        hash TEXT NOT NULL, data TEXT NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_papers_doi ON papers(doi);
      CREATE INDEX IF NOT EXISTS idx_papers_deleted ON papers(deleted_at);
      CREATE TABLE IF NOT EXISTS authors(
        paper_id TEXT NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL,
        PRIMARY KEY(paper_id, ord)
      );
      CREATE INDEX IF NOT EXISTS idx_authors_name ON authors(name);
      CREATE TABLE IF NOT EXISTS tags(
        paper_id TEXT NOT NULL, tag TEXT NOT NULL,
        PRIMARY KEY(paper_id, tag)
      );
      CREATE INDEX IF NOT EXISTS idx_tags_tag ON tags(tag);
      CREATE TABLE IF NOT EXISTS tag_colors(tag TEXT PRIMARY KEY, color TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS folders(
        id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT,
        sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL
      );
      CREATE TABLE IF NOT EXISTS folder_items(
        paper_id TEXT NOT NULL, folder_id TEXT NOT NULL,
        PRIMARY KEY(paper_id, folder_id)
      );
      CREATE INDEX IF NOT EXISTS idx_folder_items_folder ON folder_items(folder_id);
      CREATE TABLE IF NOT EXISTS attachments(
        id TEXT PRIMARY KEY, paper_id TEXT NOT NULL, kind TEXT,
        file_name TEXT, path TEXT, fingerprint TEXT, cloud_name TEXT,
        sync_signature TEXT, added_at INTEGER
      );
      CREATE INDEX IF NOT EXISTS idx_attachments_paper ON attachments(paper_id);
      CREATE TABLE IF NOT EXISTS annotations(
        id TEXT PRIMARY KEY, paper_id TEXT NOT NULL, type TEXT, color TEXT,
        page_index INTEGER, created_at INTEGER, updated_at INTEGER
      );
      CREATE INDEX IF NOT EXISTS idx_annotations_paper ON annotations(paper_id);
      CREATE TABLE IF NOT EXISTS saved_searches(
        id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, ast TEXT NOT NULL DEFAULT '', sort_index INTEGER
      );
      CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT);
      CREATE TABLE IF NOT EXISTS pdf_text(
        paper_id TEXT PRIMARY KEY, fingerprint TEXT, method TEXT,
        pages TEXT, updated_at INTEGER
      );
      CREATE VIRTUAL TABLE IF NOT EXISTS pdf_fts USING fts5(
        paper_id UNINDEXED, page UNINDEXED, text, tokenize='trigram'
      );
