/* """阅读器和检索控件冒烟。由主进程在隔离窗口执行。""" */
/* global document, getComputedStyle, window */
'use strict';

/** 核验阅读器和检索控件。 */
module.exports = async function controls(input) {
  Object.assign(input.result, {
    // 对话体是纵向 flex 容器（自身不滚动）：输入区与模型行才能钉在面板底部
    chatBodyIsFlexColumn: (function () {
      const body = document.querySelector('.agent-body');
      if (!body) return false;
      const style = getComputedStyle(body);
      return style.display === 'flex' && style.flexDirection === 'column' && style.overflowY === 'hidden';
    })(),
    translationAutoTogglePresent: !!document.querySelector('#pdf-auto-translate') && !!document.querySelector('#sync-translator-auto'),
    journalRankUiPresent: !!document.querySelector('#d-journal-rank') && !!document.querySelector('#d-journal-rank-refresh'),
    journalRankColumnPresent: !!document.querySelector('.col-rank[data-sort="journalRank"]'),
    readingStatusUiPresent: !!document.querySelector('#status-seg [data-status="reading"]') &&
      !document.querySelector('#status-seg [data-status="read"]') &&
      !!document.querySelector('#d-status option[value="reading"]') &&
      !document.querySelector('#d-status option[value="read"]'),
    tagsColumnRemoved: !document.querySelector('.col-tags'),
    // 分区列那颗圆圈按钮是「开始/暂停」开关：三种状态的图标与进度指示都必须就位
    rankRefreshTogglePresent: !!document.querySelector('#rank-refresh-all') &&
      !!document.querySelector('#lb-i-pause') && !!document.querySelector('#lb-i-play') &&
      !!document.querySelector('#rank-refresh-progress'),
    // 顶栏补全 = 开始/暂停开关 + 独立中断按钮（运行中才显示），缺一会退回「每次整批重跑」
    enrichControlsPresent: !!document.querySelector('#btn-enrich') &&
      !!document.querySelector('#btn-enrich-stop') && !!document.querySelector('#btn-enrich-stop').hidden &&
      !!document.querySelector('#lb-i-pause') && !!document.querySelector('#lb-i-play'),
    scigreatTestPresent: !!document.querySelector('#sync-scigreat-api-key') && !!document.querySelector('#sync-test-scigreat'),
    easyscholarTestPresent: !!document.querySelector('#sync-rank-provider') && !!document.querySelector('#sync-easyscholar-api-key'),
    // 检索与元数据服务：测试三个可配置源（结果区同批就位）
    sourcesTestPresent: !!document.querySelector('#sync-test-sources') &&
      !!document.querySelector('#sync-sources-test-status') &&
      !!document.querySelector('#sync-sources-test-result'),
    pdfAnnotationUiPresent: !!document.querySelector('#pdf-annotations') && !!document.querySelector('#pdf-add-highlight') &&
      !!document.querySelector('#pdf-add-underline') && !!document.querySelector('#pdf-add-note'),
    pdfDownloadButtonPresent: !!document.querySelector('#d-fetch-pdf'),
    detailActionsCompact: !!document.querySelector('#d-more') &&
      !document.querySelector('#d-enrich, #d-copy-bib, #d-delete') &&
      document.querySelectorAll('.drawer-head-actions > button:not([hidden])').length === 5,
    // 目录导入落点在侧栏；旧全局提示胶囊和统计区导入框应已移除。
    simpleFolderDropUi: !document.querySelector('#drag-hint-pill') &&
      !document.querySelector('#stats-drop-hint'),
    statsOverviewPresent: document.querySelectorAll('.stats-summary > .tile').length === 4 &&
      !!document.querySelector('.stats-summary > .chart-card:last-child #year-chart') &&
      !!document.querySelector('#chart-range') && !!document.querySelector('#chart-peak'),
    sidebarTagPanelPresent: !!document.querySelector('#tag-chips')?.closest('.library-sidebar') &&
      !!document.querySelector('#btn-manage-tags')?.closest('.library-sidebar') &&
      document.querySelector('#sidebar-tag-panel')?.parentElement?.id === 'library-sidebar' &&
      !!document.querySelector('#btn-tag-collapse') &&
      document.querySelector('#btn-tag-collapse').getAttribute('aria-controls') === 'tag-chips' &&
      document.querySelector('#tag-list-resize')?.closest('#sidebar-tag-panel') &&
      document.querySelector('#tag-list-resize').getAttribute('aria-valuemax') === '180',
    // 拖入文件夹导入：规划模块 + 更多菜单兜底入口（落区高亮是运行时行为，行为探针在下方补）
    folderImportPresent: !!window.LitFolderImport && !!document.querySelector('#more-import-folder') &&
      !!document.querySelector('#folder-empty'),
    removedSettingsAbsent: !document.querySelector('#sync-pdf-download-dir') &&
      !document.querySelector('#sync-proxy-prefix') && !document.querySelector('#sync-trash-days'),
    simplifiedBackupUiPresent: !!document.querySelector('#sync-backup-dir') &&
      !!document.querySelector('#sync-backup-choose') && !!document.querySelector('#sync-backup-now') &&
      !!document.querySelector('#sync-backup-restore') && !!document.querySelector('#sync-backup-open') &&
      !!document.querySelector('#sync-backup-status') && !document.querySelector('#sync-backup-keep') &&
      !document.querySelector('#sync-backup-cleanup'),
    pdfSearchUiPresent: !!document.querySelector('#pdf-search') && !!document.querySelector('#btn-ft') &&
      !!document.querySelector('#ft-status') && !!window.LitPdfSearch,
    ocrEnginePresent: !!window.LitOcr && typeof window.LitOcr.ocrPages === 'function' &&
      typeof window.LitOcr.dataStatus === 'function' && typeof window.LitOcr.ensureData === 'function' &&
      typeof window.LitOcr.cancel === 'function',
    pdfSearchTogglePresent: !!document.querySelector('#pdf-search-toggle'),
    pdfSearchOptionsPresent: !!document.querySelector('#pdf-search-case') &&
      !!document.querySelector('#pdf-search-word') &&
      document.querySelector('#pdf-search-case').getAttribute('aria-pressed') === 'false' &&
      document.querySelector('#pdf-search-word').getAttribute('aria-pressed') === 'false',
    issuesCenterPresent: !!document.querySelector('#btn-issues') && !!document.querySelector('#issues-menu') &&
      !!document.querySelector('#issues-list'),
    onboardPresent: !!document.querySelector('#onboard-steps') && !!document.querySelector('#onboard-import') &&
      !!document.querySelector('#onboard-skip') && !!document.querySelector('#onboard-short'),
    pdfNavigationUiPresent: !!document.querySelector('#pdf-page-number') && !!document.querySelector('#pdf-search') &&
      !!document.querySelector('#pdf-fit-width') && !!document.querySelector('#pdf-rotate'),
    paginationPresent: !!document.querySelector('#table-pagination'),
    sqliteStorageReady: !!window.litboardSqliteReady,
    trashNavPresent: !!document.querySelector('[data-folder="trash"]'),
    smartFolderUiAbsent: !document.querySelector('#saved-search-list') && !document.querySelector('#btn-save-search'),
    tagManagePresent: !!document.querySelector('#btn-manage-tags') && !!document.querySelector('#tags-mask'),
    cslUiPresent: !!document.querySelector('#cite-csl-style') && !!window.LitCsl,
    syncIndicatorPresent: !!document.querySelector('#sync-indicator'),
    bridgeUiPresent: !!document.querySelector('#sync-bridge-enabled'),
    pdfReaderExtrasPresent: !!document.querySelector('#pdf-tabs') && !!document.querySelector('#pdf-side') &&
      !!document.querySelector('#pdf-ocr-banner') && !!document.querySelector('#rail-translation') &&
      !!document.querySelector('#rail-anno') && !document.querySelector('#pdf-reflow-toggle') &&
      !document.querySelector('#pdf-snapshot-toggle') && !document.querySelector('#pdf-ink-toggle') &&
      !document.querySelector('#pdf-write-back') && !document.querySelector('#pdf-tts') &&
      !document.querySelector('#pdf-translation-settings') && !document.querySelector('#pdf-annotations-toggle'),
    pdfSideControlsWork: (function () {
      const side = document.querySelector('#pdf-side');
      const toggle = document.querySelector('#pdf-side-toggle');
      const collapse = document.querySelector('#pdf-side-collapse');
      const open = document.querySelector('#pdf-side-open');
      const grip = document.querySelector('#pdf-side-resizer');
      const thumbs = document.querySelector('#pdf-side-tab-thumbs');
      const outline = document.querySelector('#pdf-side-tab-outline');
      if (!side || !toggle || !collapse || !open || !grip || !thumbs || !outline) return false;
      if (side.hidden) open.click();
      outline.click();
      const outlineShown = !document.querySelector('#pdf-outline').hidden && document.querySelector('#pdf-thumbs').hidden;
      thumbs.click();
      const thumbsShown = !document.querySelector('#pdf-thumbs').hidden && document.querySelector('#pdf-outline').hidden;
      collapse.click();
      const collapsed = side.hidden && !open.hidden && grip.hidden && toggle.getAttribute('aria-pressed') === 'false';
      open.click();
      return outlineShown && thumbsShown && collapsed && !side.hidden && open.hidden && !grip.hidden;
    })(),
    pdfTopTabsPresent: !!document.querySelector('#pdf-tabs .pdf-tab .pdf-tab-title') &&
      Array.prototype.some.call(document.querySelectorAll('#pdf-tabs .pdf-tab-title'), function (el) {
        return el.textContent.indexOf('文献库') !== -1;
      }),
    title: document.title,
    titlebarControlsPresent: !!document.querySelector('#win-min') &&
      !!document.querySelector('#win-max') && !!document.querySelector('#win-close'),
    dialogUiPresent: !!document.querySelector('#dlg-mask') && !!document.querySelector('#dlg-ok') &&
      !!document.querySelector('#dlg-cancel') && !!document.querySelector('#dlg-input') &&
      !!document.querySelector('#dlg-list'),
    zoteroWizardPresent: !!document.querySelector('#zotero-import-mask') &&
      !!document.querySelector('#zotero-wiz-dir') && !!document.querySelector('#zotero-wiz-next'),
    docxExportPresent: !!document.querySelector('#btn-export-docx'),
    readerNotePanelPresent: !!document.querySelector('#pdf-note-editor') &&
      !!document.querySelector('#pdf-note-select') && !!document.querySelector('#pdf-annotations-to-note') &&
      !!document.querySelector('#excerpt-mask'),
    epubReaderPresent: !!document.querySelector('#epub-overlay') &&
      !!document.querySelector('#epub-view') && !!document.querySelector('#epub-toc') &&
      !!document.querySelector('#epub-annotation-list') && !!document.querySelector('#epub-note-editor') &&
      !!document.querySelector('#epub-sel-popover'),
    noteEditorPresent: !!document.querySelector('#note-edit-mask') &&
      !!document.querySelector('#note-edit-area') && !!document.querySelector('#note-edit-save') &&
      !!document.querySelector('#note-edit-status'),
    resultViewPresent: !!document.querySelector('#result-view') &&
      !!document.querySelector('#entity-hits') && !!document.querySelector('#library-count-recent'),
    wordSectionPresent: !!document.querySelector('#word-detect') &&
      !!document.querySelector('#word-refresh') && !!document.querySelector('#word-convert-zotero'),
    // Word 写作与浏览器扩展面板已从设置里搬出：顶栏要有直达按钮，弹窗壳要存在，
    // 且它们不再挂在设置弹窗的分组里
    integrationPanelsPresent: !!document.querySelector('#btn-word') && !!document.querySelector('#word-panel-mask') &&
      !!document.querySelector('#btn-bridge') && !!document.querySelector('#bridge-panel-mask') &&
      !document.querySelector('#word-panel-mask').closest('#sync-mask') &&
      !document.querySelector('#bridge-panel-mask').closest('#sync-mask'),
    queryBuilderPresent: !!document.querySelector('#query-builder-mask') &&
      !!document.querySelector('#qb-rows') && !!document.querySelector('#qb-apply') &&
      document.querySelector('#btn-query-builder use')?.getAttribute('href') === '#lb-i-query-builder' &&
      document.querySelector('#btn-query-builder')?.textContent.trim() === '条件检索',
    // 检索引擎脚本本体必须已加载：index.html 曾漏掉 js/query.js 的 script 标签，
    // 导致 field:value / missing: 等 AST 查询语法静默退化为子串搜索
    queryEnginePresent: typeof window.LitQuery === 'object' && !!window.LitQuery &&
      typeof window.LitQuery.parseAst === 'function' && typeof window.LitQuery.compile === 'function',
    bulkEditPresent: !!document.querySelector('#bulk-edit-mask') &&
      !!document.querySelector('#bulk-edit-field') && !!document.querySelector('#bulk-edit-confirm'),
    undoPresent: !!document.querySelector('#btn-undo') && !!document.querySelector('#btn-redo')
  });
};
