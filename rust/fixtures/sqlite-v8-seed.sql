PRAGMA user_version = 8;
CREATE TABLE "annotations"(
          paper_id TEXT NOT NULL, id TEXT NOT NULL, type TEXT, color TEXT,
          page_index INTEGER, created_at INTEGER, updated_at INTEGER, attachment_id TEXT NOT NULL DEFAULT '', source_library_id TEXT NOT NULL DEFAULT '', zotero_key TEXT NOT NULL DEFAULT '', source_status TEXT NOT NULL DEFAULT '',
          PRIMARY KEY(paper_id, id)
        );
CREATE TABLE "attachments"(
          paper_id TEXT NOT NULL, id TEXT NOT NULL, kind TEXT,
          file_name TEXT, path TEXT, fingerprint TEXT, cloud_name TEXT,
          sync_signature TEXT, added_at INTEGER, source_library_id TEXT NOT NULL DEFAULT '',
          PRIMARY KEY(paper_id, id)
        );
CREATE TABLE authors(
        paper_id TEXT NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL,
        PRIMARY KEY(paper_id, ord)
      );
CREATE TABLE folder_items(
        paper_id TEXT NOT NULL, folder_id TEXT NOT NULL,
        PRIMARY KEY(paper_id, folder_id)
      );
CREATE TABLE folders(
        id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT,
        sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL
      );
CREATE TABLE notes(
          id TEXT PRIMARY KEY, paper_id TEXT NOT NULL DEFAULT '',
          title TEXT NOT NULL DEFAULT '', format TEXT NOT NULL DEFAULT 'markdown',
          created_at INTEGER, updated_at INTEGER, deleted_at INTEGER,
          hash TEXT NOT NULL, data TEXT NOT NULL
        , source_library_id TEXT NOT NULL DEFAULT '', source_html TEXT NOT NULL DEFAULT '', source_meta TEXT NOT NULL DEFAULT '{}');
CREATE TABLE papers(
        id TEXT PRIMARY KEY,
        citekey TEXT, entry_type TEXT, title TEXT, year INTEGER, venue TEXT, doi TEXT,
        citations INTEGER, rating INTEGER, status TEXT,
        added_at INTEGER, updated_at INTEGER, deleted_at INTEGER,
        hash TEXT NOT NULL, data TEXT NOT NULL
      );
CREATE VIRTUAL TABLE "pdf_fts" USING fts5(paper_id UNINDEXED, attachment_id UNINDEXED, page UNINDEXED, text, tokenize='trigram');
CREATE TABLE "pdf_text"(paper_id TEXT NOT NULL, attachment_id TEXT NOT NULL DEFAULT '', fingerprint TEXT, method TEXT, pages BLOB, updated_at INTEGER, has_cjk INTEGER, PRIMARY KEY(paper_id, attachment_id));
CREATE TABLE saved_searches(
        id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, ast TEXT NOT NULL DEFAULT '', sort_index INTEGER
      , updated_at INTEGER, deleted_at INTEGER);
CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE tag_colors(tag TEXT PRIMARY KEY, color TEXT NOT NULL, updated_at INTEGER, deleted_at INTEGER);
CREATE TABLE tags(
        paper_id TEXT NOT NULL, tag TEXT NOT NULL,
        PRIMARY KEY(paper_id, tag)
      );
CREATE INDEX idx_annotations_paper ON annotations(paper_id);
CREATE INDEX idx_attachments_paper ON attachments(paper_id);
CREATE INDEX idx_authors_name ON authors(name);
CREATE INDEX idx_folder_items_folder ON folder_items(folder_id);
CREATE INDEX idx_notes_deleted ON notes(deleted_at);
CREATE INDEX idx_notes_paper ON notes(paper_id);
CREATE INDEX idx_papers_deleted ON papers(deleted_at);
CREATE INDEX idx_papers_doi ON papers(doi);
CREATE INDEX idx_pdf_text_paper ON pdf_text(paper_id);
CREATE INDEX idx_tags_tag ON tags(tag);
INSERT INTO "annotations"("paper_id", "id", "type", "color", "page_index", "created_at", "updated_at", "attachment_id", "source_library_id", "zotero_key", "source_status") VALUES('p_active_1', 'ann_epub_cfi', 'highlight', '#ffd400', NULL, 1700000108000, 1700000109000, 'att_epub_1', '', '', '');
INSERT INTO "annotations"("paper_id", "id", "type", "color", "page_index", "created_at", "updated_at", "attachment_id", "source_library_id", "zotero_key", "source_status") VALUES('p_active_1', 'ann_pdf_hl', 'highlight', '#ffd400', 0, 1700000101000, 1700000102000, 'att_pdf_1', '', '', '');
INSERT INTO "annotations"("paper_id", "id", "type", "color", "page_index", "created_at", "updated_at", "attachment_id", "source_library_id", "zotero_key", "source_status") VALUES('p_active_1', 'ann_pdf_ul', 'underline', '#42a5f5', 1, 1700000103000, 1700000103000, 'att_pdf_1', '', '', '');
INSERT INTO "annotations"("paper_id", "id", "type", "color", "page_index", "created_at", "updated_at", "attachment_id", "source_library_id", "zotero_key", "source_status") VALUES('p_active_1', 'ann_pdf_note', 'note', '#66bb6a', 2, 1700000104000, 1700000105000, 'att_pdf_1', '', '', '');
INSERT INTO "annotations"("paper_id", "id", "type", "color", "page_index", "created_at", "updated_at", "attachment_id", "source_library_id", "zotero_key", "source_status") VALUES('p_active_1', 'ann_pdf_snap', 'snapshot', '#ff7043', 3, 1700000106000, 1700000106000, 'att_pdf_1', '', '', '');
INSERT INTO "annotations"("paper_id", "id", "type", "color", "page_index", "created_at", "updated_at", "attachment_id", "source_library_id", "zotero_key", "source_status") VALUES('p_active_1', 'ann_pdf_ink', 'ink', '#ab47bc', 4, 1700000107000, 1700000107000, 'att_pdf_1', '', '', '');
INSERT INTO "attachments"("paper_id", "id", "kind", "file_name", "path", "fingerprint", "cloud_name", "sync_signature", "added_at", "source_library_id") VALUES('p_active_1', 'att_pdf_1', 'pdf', 'rust-arch.pdf', 'attachments/rust-arch.pdf', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'att_pdf_1.pdf', 'sig-pdf-1', 1700000010000, '');
INSERT INTO "attachments"("paper_id", "id", "kind", "file_name", "path", "fingerprint", "cloud_name", "sync_signature", "added_at", "source_library_id") VALUES('p_active_1', 'att_epub_1', 'epub', 'rust-arch.epub', 'attachments/rust-arch.epub', 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', 'att_epub_1.epub', 'sig-epub-1', 1700000011000, '');
INSERT INTO "authors"("paper_id", "ord", "name") VALUES('p_active_1', 0, '张三');
INSERT INTO "authors"("paper_id", "ord", "name") VALUES('p_active_1', 1, 'Smith, Alice');
INSERT INTO "authors"("paper_id", "ord", "name") VALUES('p_deleted_1', 0, 'Li, Bo');
INSERT INTO "folder_items"("paper_id", "folder_id") VALUES('p_active_1', 'f_child');
INSERT INTO "folder_items"("paper_id", "folder_id") VALUES('p_deleted_1', 'f_root');
INSERT INTO "folders"("id", "name", "parent_id", "sort_index", "updated_at", "deleted_at", "hash") VALUES('f_root', 'Rust 迁移', '', 0, 1700000003000, NULL, 'fd37ef104dd0858b4f0f9ac51c555b2a6275e602');
INSERT INTO "folders"("id", "name", "parent_id", "sort_index", "updated_at", "deleted_at", "hash") VALUES('f_child', '阶段 0 基准', 'f_root', 1, 1700000004000, NULL, 'f2dbbff0ca4d5204123828465603bfb523586091');
INSERT INTO "folders"("id", "name", "parent_id", "sort_index", "updated_at", "deleted_at", "hash") VALUES('f_deleted', '废弃目录', '', 2, 1700000005000, 1700000070000, '2d6edc23cc14f9a8f8da5a3100ebf21ccbdc6c6e');
INSERT INTO "notes"("id", "paper_id", "title", "format", "created_at", "updated_at", "deleted_at", "hash", "data", "source_library_id", "source_html", "source_meta") VALUES('n_paper_1', 'p_active_1', '精读笔记', 'markdown', 1700000030000, 1700000040000, NULL, '0195c06336eecd813d3560639f7206f8db9d77a7', '{"id":"n_paper_1","paperId":"p_active_1","sourceLibraryId":"zotero:1","zoteroKey":"ZNOT0001","title":"精读笔记","content":"## 结论\n\n支持跨语言 SQLite 对拍。","format":"markdown","sourceMarkdown":"","sourceHtml":"","sourceMeta":{"kind":"reading"},"assets":[{"fileName":"diagram.png","path":"note-assets/diagram.png","cloudName":"note_diagram.png","cloudHash":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","cloudSize":12345,"addedAt":1700000030000}],"createdAt":1700000030000,"updatedAt":1700000040000,"deletedAt":null}', '', '', '{}');
INSERT INTO "notes"("id", "paper_id", "title", "format", "created_at", "updated_at", "deleted_at", "hash", "data", "source_library_id", "source_html", "source_meta") VALUES('n_topic_1', '', '阶段 0 检查单', 'richtext', 1700000035000, 1700000045000, NULL, 'bd2906a5f68f5fc3b7a8a0c58543af8211173351', '{"id":"n_topic_1","paperId":"","sourceLibraryId":"","zoteroKey":"","title":"阶段 0 检查单","content":"<p>验证富文本与主题笔记保留。</p>","format":"richtext","sourceMarkdown":"验证富文本与主题笔记保留。","sourceHtml":"<p>验证富文本与主题笔记保留。</p>","sourceMeta":{"standalone":true},"assets":[],"createdAt":1700000035000,"updatedAt":1700000045000,"deletedAt":null}', '', '', '{}');
INSERT INTO "notes"("id", "paper_id", "title", "format", "created_at", "updated_at", "deleted_at", "hash", "data", "source_library_id", "source_html", "source_meta") VALUES('n_deleted_1', 'p_active_1', '已删草稿', 'markdown', 1700000025000, 1700000026000, 1700000060000, '13128f1a3bde20ccf3b1c178f4a971bb9a5f0019', '{"id":"n_deleted_1","paperId":"p_active_1","sourceLibraryId":"","zoteroKey":"","title":"已删草稿","content":"旧草稿","format":"markdown","sourceMarkdown":"","sourceHtml":"","sourceMeta":{},"assets":[],"createdAt":1700000025000,"updatedAt":1700000026000,"deletedAt":1700000060000}', '', '', '{}');
INSERT INTO "papers"("id", "citekey", "entry_type", "title", "year", "venue", "doi", "citations", "rating", "status", "added_at", "updated_at", "deleted_at", "hash", "data") VALUES('p_active_1', 'zhang2025rust', 'article', 'Local-First Rust Architecture for Literature Workspaces', 2025, 'Journal of Systems Craft', '10.1000/litboard.2025.001', 42, 5, 'reading', 1700000001000, 1700000090000, NULL, 'dec19b9bc05d3810cd9aa1af018e0d30ba495e6c', '{"id":"p_active_1","key":"zhang2025rust","keyPinned":true,"entryType":"article","sourceType":"","originalType":"journalArticle","bibtexFlavor":"bibtex","title":"Local-First Rust Architecture for Literature Workspaces","creators":[{"creatorType":"author","family":"张三","given":"","name":""},{"creatorType":"author","family":"Smith","given":"Alice","name":""},{"creatorType":"editor","family":"","given":"","name":"Open Research Lab"}],"authors":["张三","Smith, Alice"],"date":"2025-06-15","accessDate":"2026-09-01","year":2025,"venue":"Journal of Systems Craft","volume":"12","issue":"3","pages":"45-68","publisher":"Academic Press","place":"Beijing","series":"Systems Series","journalAbbreviation":"J. Syst. Craft","issn":"1234-5678","isbn":"","edition":"","language":"en","bibtexExtra":{"funding":"NSFC-2025"},"doi":"10.1000/litboard.2025.001","url":"https://example.org/papers/rust-arch","abstract":"A deterministic compatibility fixture covering multi-attachments and annotations.","citations":42,"citationSource":"openalex","citationUpdatedAt":"2026-10-15T08:00:00.000Z","oaUrl":"https://example.org/oa/rust-arch.pdf","openalexId":"https://openalex.org/W1234567890","pdfFileName":"rust-arch.pdf","pdfPath":"attachments/rust-arch.pdf","pdfFingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","pdfCloudName":"att_pdf_1.pdf","pdfSyncSignature":"sig-pdf-1","attachments":[{"id":"att_pdf_1","kind":"pdf","fileName":"rust-arch.pdf","path":"attachments/rust-arch.pdf","fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","cloudName":"att_pdf_1.pdf","syncSignature":"sig-pdf-1","sourceLibraryId":"zotero:1","zoteroKey":"ZATT0001","cloudHash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","cloudSize":1048576,"addedAt":1700000010000},{"id":"att_epub_1","kind":"epub","fileName":"rust-arch.epub","path":"attachments/rust-arch.epub","fingerprint":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","cloudName":"att_epub_1.epub","syncSignature":"sig-epub-1","sourceLibraryId":"zotero:1","zoteroKey":"ZATT0002","cloudHash":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","cloudSize":524288,"addedAt":1700000011000}],"sourceLibraryId":"zotero:1","sourceMeta":{"provider":"openalex","verified":true,"score":98},"zoteroKey":"ZPAP0001","zoteroAttachmentKey":"ZATT0001","folderIds":["f_child"],"relatedIds":["p_deleted_1"],"researchIds":["W1234567890","local:seed_01"],"tags":["Rust","架构","重点"],"status":"reading","rating":5,"notes":"## 结论\n\n支持跨语言 SQLite 对拍。","pdfAnnotations":[{"id":"ann_epub_cfi","type":"highlight","color":"#ffd400","attachmentId":"att_epub_1","tags":["EPUB"],"text":"Cross-chapter anchors survive reflow.","comment":"验证 CFI 与 textAnchor","position":{"pageIndex":null,"rects":[],"cfi":"epubcfi(/6/8[chap02]!/4/2/1:0,/4/2/1:38)","textAnchor":{"exact":"Cross-chapter anchors survive reflow.","prefix":"In practice, ","suffix":" Even on mobile."}},"createdAt":1700000108000,"updatedAt":1700000109000,"sourceLibraryId":"zotero:1"},{"id":"ann_pdf_hl","type":"highlight","color":"#ffd400","attachmentId":"att_pdf_1","tags":["核心结论","方法"],"text":"Local-first storage preserves full user control.","comment":"核对与 WAL 事务一致性","position":{"pageIndex":0,"rects":[[72.5,120,412.25,136.5]]},"createdAt":1700000101000,"updatedAt":1700000102000,"sourceLibraryId":"zotero:1","zoteroKey":"ZANN0001"},{"id":"ann_pdf_ul","type":"underline","color":"#42a5f5","attachmentId":"att_pdf_1","tags":[],"text":"Incremental entity signatures avoid redundant writes.","comment":"","position":{"pageIndex":1,"rects":[[60,200,320,214]]},"createdAt":1700000103000,"updatedAt":1700000103000,"sourceLibraryId":"zotero:1"},{"id":"ann_pdf_note","type":"note","color":"#66bb6a","attachmentId":"att_pdf_1","tags":["复核"],"text":"","comment":"补充表 2 的基线对比参数","position":{"pageIndex":2,"rects":[[100,300,124,324]]},"createdAt":1700000104000,"updatedAt":1700000105000,"sourceStatus":"unresolved","sourceLibraryId":"zotero:1"},{"id":"ann_pdf_snap","type":"snapshot","color":"#ff7043","attachmentId":"att_pdf_1","tags":["图表"],"text":"Fig. 1 Architecture","comment":"主链路结构图","position":{"pageIndex":3,"rects":[[40,80,520,340]]},"createdAt":1700000106000,"updatedAt":1700000106000,"imagePath":"attachments/ann_pdf_snap.png","cloudName":"ann_pdf_snap.png","cloudHash":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","cloudSize":48210,"sourceLibraryId":"zotero:1"},{"id":"ann_pdf_ink","type":"ink","color":"#ab47bc","attachmentId":"att_pdf_1","tags":[],"text":"","comment":"手写圈注","position":{"pageIndex":4,"rects":[[10,20,60,48]],"points":[[10,20],[35.5,48],[60,25]]},"createdAt":1700000107000,"updatedAt":1700000107000,"sourceLibraryId":"zotero:1"}],"journalRank":{"abbr":"JSC","jcr":"Q1","cas":"1区","casTop":"Top","xr":"","xrTop":"","beihe":"","imf":6.4,"jci":1.8,"updatedAt":1700000020000},"journalRankCheckedAt":1700000020000,"addedAt":1700000001000,"updatedAt":1700000090000,"lastReadAt":1700000095000,"deletedAt":null}');
INSERT INTO "papers"("id", "citekey", "entry_type", "title", "year", "venue", "doi", "citations", "rating", "status", "added_at", "updated_at", "deleted_at", "hash", "data") VALUES('p_deleted_1', 'tombstone2024', 'inproceedings', 'Archived Tombstone Entry', 2024, 'ConfProc', '', NULL, 2, 'unread', 1700000002000, 1700000050000, 1700000080000, '5f95b52de37a9ff800210888d680c7cb944df0cc', '{"id":"p_deleted_1","key":"tombstone2024","keyPinned":false,"entryType":"inproceedings","sourceType":"","originalType":"","bibtexFlavor":"bibtex","title":"Archived Tombstone Entry","creators":[{"creatorType":"author","family":"Li","given":"Bo","name":""}],"authors":["Li, Bo"],"date":"2024","accessDate":"","year":2024,"venue":"ConfProc","volume":"","issue":"","pages":"","publisher":"","place":"","series":"","journalAbbreviation":"","issn":"","isbn":"","edition":"","language":"","bibtexExtra":{},"doi":"","url":"","abstract":"","citations":null,"citationSource":"","citationUpdatedAt":"","oaUrl":"","openalexId":"","pdfFileName":"","pdfPath":"","pdfFingerprint":"","pdfCloudName":"","pdfSyncSignature":"","attachments":[],"sourceLibraryId":"","sourceMeta":{},"zoteroKey":"","zoteroAttachmentKey":"","folderIds":["f_root"],"relatedIds":[],"researchIds":[],"tags":["归档"],"status":"unread","rating":2,"notes":"","pdfAnnotations":[],"journalRank":null,"journalRankCheckedAt":null,"addedAt":1700000002000,"updatedAt":1700000050000,"lastReadAt":null,"deletedAt":1700000080000}');
INSERT INTO "pdf_fts"("paper_id", "attachment_id", "page", "text") VALUES('p_active_1', 'att_pdf_1', 0, 'Page 1 local-first Rust architecture');
INSERT INTO "pdf_fts"("paper_id", "attachment_id", "page", "text") VALUES('p_active_1', 'att_pdf_1', 1, '第二页：中文全文索引与对拍样本');
INSERT INTO "pdf_text"("paper_id", "attachment_id", "fingerprint", "method", "pages", "updated_at", "has_cjk") VALUES('p_active_1', 'att_pdf_1', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'mupdf', X'1f8b08000000000004ff015800a7ff5b22506167652031206c6f63616c2d6669727374205275737420617263686974656374757265222c22e7acace4ba8ce9a1b5efbc9ae4b8ade69687e585a8e69687e7b4a2e5bc95e4b88ee5afb9e68b8de6a0b7e69cac225d0bcb9ea758000000', 1700000005000, 1);
INSERT INTO "saved_searches"("id", "name", "query", "ast", "sort_index", "updated_at", "deleted_at") VALUES('ss_active', 'Rust 精读', 'tag:Rust status:reading', '{"version":1,"type":"and","children":[{"type":"field","field":"tag","value":"Rust"}]}', 0, 1700000006000, NULL);
INSERT INTO "saved_searches"("id", "name", "query", "ast", "sort_index", "updated_at", "deleted_at") VALUES('ss_deleted', '旧检索', 'year:2020', '', 1, 1700000007000, 1700000075000);
INSERT INTO "settings"("key", "value") VALUES('readpos:p_active_1:att_pdf_1', '{"page":2,"scale":1.5}');
INSERT INTO "settings"("key", "value") VALUES('readpos:epub:p_active_1:att_epub_1', '{"cfi":"epubcfi(/6/8[chap02]!/4/2/1:0)"}');
INSERT INTO "tag_colors"("tag", "color", "updated_at", "deleted_at") VALUES('Rust', '#e65100', 1700000008000, NULL);
INSERT INTO "tag_colors"("tag", "color", "updated_at", "deleted_at") VALUES('旧标签', '#607d8b', 1700000009000, 1700000078000);
INSERT INTO "tags"("paper_id", "tag") VALUES('p_active_1', 'Rust');
INSERT INTO "tags"("paper_id", "tag") VALUES('p_active_1', '架构');
INSERT INTO "tags"("paper_id", "tag") VALUES('p_active_1', '重点');
INSERT INTO "tags"("paper_id", "tag") VALUES('p_deleted_1', '归档');
