/* """仅在冒烟模式下按顺序装配渲染层检查，共享本次结果和样本路径。""" */
'use strict';
const { app, ipcMain } = require('electron');
const fs = require('node:fs/promises');
const path = require('node:path');
const LIFECYCLE_MODE = process.env.LITBOARD_SMOKE_LIFECYCLE || '';
const SMOKE_PDF = process.env.LITBOARD_SMOKE_PDF || '';
const SMOKE_FOLDER = process.env.LITBOARD_SMOKE_FOLDER || '';
const SMOKE_EPUB = process.env.LITBOARD_SMOKE_EPUB || '';
const SMOKE_SHOT = process.env.LITBOARD_SMOKE_SHOT || '';
const SMOKE_SCALE = Number(process.env.LITBOARD_SMOKE_SCALE) || 0.2; // 截图目检时可调大
const SMOKE_EXPECT_RENDERER = 'mupdf';

/** 组装固定测试函数，样本路径作为 JSON 参数传入。 */
function runRenderer(win, dir) {
  const checks = [
    require('./entry.js'),
    require('./panels.js'),
    require('./chat.js'),
    require('./controls.js'),
    require('./folders.js'),
    require('./dialogs.js'),
    require('./settings.js'),
    require('./reading.js'),
    require('./rail.js'),
    require('./tabs.js'),
  ];
  const input = { pdfPath: SMOKE_PDF, folderPath: SMOKE_FOLDER, secondPdfPath: process.env.LITBOARD_SMOKE_PDF_SECOND || '',
    epubPath: SMOKE_EPUB, shotWanted: !!SMOKE_SHOT, bibPath: path.join(dir, 'smoke-refs.bib'),
    scale: SMOKE_SCALE, renderer: SMOKE_EXPECT_RENDERER, result: {}, pdfResourceRequests: [] };
  const drag = require('../smoke-folder-drag.js');
  return win.webContents.executeJavaScript(`(async input => {
    input.FolderDrag = ${drag.toString()};
    await window.LitPdf.load();
    for (const check of [${checks.map(fn => fn.toString()).join(',')}]) await check(input);
    return input.result;
  })(${JSON.stringify(input)})`);
}

/** 在隔离窗口绑定本次冒烟。 */
function register(mainWindow, ctx, bootMs, finishSmokeTest) {
  if (LIFECYCLE_MODE) {
    // 生命周期冒烟（M1-4 / M5）：write 阶段写入一条文献后**真实关闭窗口**（走 close 拦截收尾），
    // 由外部脚本重启进入 verify 阶段校验数据仍在。证明「正常关闭→重启后数据一致」。
    mainWindow.webContents.once('did-finish-load', async function () {
      try {
        if (LIFECYCLE_MODE === 'write') {
          const result = await mainWindow.webContents.executeJavaScript(`(async function () {
            const workspace = window.LitModel.normalizeWorkspace(await window.litboardDesktop.loadLibrary());
            workspace.papers.push(window.LitModel.normalizePaper({
              id: 'lifecyclepaper', title: 'Lifecycle Consistency Paper', entryType: 'article'
            }));
            const stats = await window.litboardDesktop.saveLibrary(workspace);
            const desk = window.litboardDesktop;
            const chat = await desk.sessionCreate({ title: 'File output test' });
            chat.data.turnId = 'smoke_file_turn';
            await desk.sessionCommit(chat.id, chat.data);
            const bound = { sessionId: chat.id, turnId: chat.data.turnId };
            const args = { ...bound, paperId: 'lifecyclepaper', operation: 'create', newText: '# 隔离总结' };
            await desk.setSetting('agentPermissionMode', 'ask');
            const rejected = await desk.agentPreviewEdit(args);
            if (!rejected.requiresApproval) throw new Error('Missing edit review');
            await desk.agentDecideEdit({ ...bound, token: rejected.token, approved: false });
            await desk.setSetting('agentPermissionMode', 'auto');
            const reviewed = await desk.agentPreviewEdit(args);
            if (reviewed.requiresApproval) throw new Error('Unexpected review for new Markdown');
            const saved = await desk.agentDecideEdit({ ...bound, token: reviewed.token, automatic: true });
            const report = await desk.agentPreviewEdit({ ...bound, operation: 'create', useSessionFolder: true, newText: '# Research' });
            const written = await desk.agentDecideEdit({ ...bound, token: report.token, automatic: true });
            if (![saved, written].every(r => window.LitAgentOutputs.parse(r.link))) throw new Error('Missing output link');
            await desk.setSetting('agentPermissionMode', 'full');
            const hits = await desk.agentSearchFiles({ ...bound, path: saved.attachment.path, glob: '*.md', pattern: '隔离总结' });
            if (hits.matches[0]?.line !== 1) throw new Error('Packaged file search failed');
            const reloaded = await window.litboardDesktop.loadLibrary();
            document.querySelector('#btn-paste').click();
            document.querySelector('#paste-area').value = '@article{lastedit,title={Last edit before close}}';
            document.querySelector('#paste-ok').click();
            document.querySelector('#import-folder-ok').click();
            return { written: stats.papersWritten, countAfterSave: reloaded.papers.length };
          })()`);
          result.closedCleanly = await new Promise(function (resolve) {
            let settled = false;
            const closeT0 = Date.now(); // M4：关闭收尾（close 拦截 → 保存落库 → ack）耗时
            const finish = function (value) {
              if (settled) return;
              settled = true;
              clearTimeout(timer);
              ipcMain.removeListener('app:close-ack', onAck);
              result.closeAckMs = Date.now() - closeT0;
              resolve(value);
            };
            const onAck = function (_event, payload) { finish(!!payload && payload.ok !== false); };
            const timer = setTimeout(function () { finish(false); }, 5000);
            ipcMain.on('app:close-ack', onAck);
            mainWindow.close(); // 真实关闭：主进程 close 拦截 → 渲染层保存收尾 → ack 放行
          });
          console.log('LITBOARD_LIFECYCLE_WRITE ' + JSON.stringify(result));
          if (process.env.LITBOARD_SMOKE_RESULT) {
            await fs.writeFile(process.env.LITBOARD_SMOKE_RESULT, JSON.stringify(result, null, 2), 'utf8');
          }
          // 关闭收尾通过后窗口已进入关闭流程，window-all-closed 会触发 app.quit()
          if (!result.closedCleanly) app.exit(1);
          return;
        }
        // verify 阶段
        const result = await mainWindow.webContents.executeJavaScript(`(async function () {
          const workspace = await window.litboardDesktop.loadLibrary();
          const paper = workspace.papers.find(function (p) { return p.id === 'lifecyclepaper'; });
          const attachment = paper && paper.attachments.find(a => a.kind === 'supp' && a.fileName === '论文总结.md');
          const desk = window.litboardDesktop;
          const chat = (await desk.sessionList()).find(s => s.title === 'File output test');
          const records = chat ? (await desk.sessionRead(chat.id)).fileOutputs : [];
          return {
            paperCount: workspace.papers.filter(function (p) { return !p.deletedAt; }).length,
            summaryRestored: !!attachment && new TextDecoder().decode(await window.litboardDesktop.readFileBytes(attachment.path)) === '# 隔离总结',
            linksRestored: records.some(r => r.attachmentId === attachment?.id) && records.some(r => r.sessionFile === '调研报告.md'),
            modeRestored: await desk.getSetting('agentPermissionMode') === 'full',
            title: paper && paper.title || ''
          };
        })()`);
        result.consistent = result.paperCount === 2 && result.title === 'Lifecycle Consistency Paper' &&
          result.summaryRestored && result.linksRestored && result.modeRestored;
        console.log('LITBOARD_LIFECYCLE_VERIFY ' + JSON.stringify(result));
        await finishSmokeTest(result, result.consistent ? 0 : 1);
      } catch (error) {
        console.error('LITBOARD_LIFECYCLE_ERROR', error);
        await finishSmokeTest({ error: String(error && error.message || error) }, 1);
      }
    });
    mainWindow.webContents.once('did-fail-load', async function (_event, code, description) {
      await finishSmokeTest({ error: description, code: code }, 1);
    });
  } else {
    mainWindow.webContents.once('did-finish-load', async function () {
      try {
        mainWindow.setContentSize(1080, 720);
        const result = await runRenderer(mainWindow,ctx.dataPathState.configDir);
        // M4 分段计时：主进程启动 → 窗口 did-finish-load。取共享 once 处理器在事件发生
        // 那一刻定格的 bootToFinishLoadMs（此前在整段断言之后现取，量成「启动+全部断言」）
        result.mainBootMs = bootMs();
        await require('./layout.js')(mainWindow, result);
        if (SMOKE_SHOT && result.pdfRender && !result.pdfRender.error) {
          // 隐藏窗口不触发重绘，capturePage 只能拿到旧帧；截图前临时显示窗口
          mainWindow.show();
          await new Promise(function (resolve) { setTimeout(resolve, 1000); });
          const image = await mainWindow.webContents.capturePage();
          await fs.writeFile(SMOKE_SHOT, image.toPNG());
          mainWindow.hide();
          result.shotSaved = true;
        }
        result.quitAckWorks = await new Promise(function (resolve) {
          let settled = false;
          const finish = function (value) {
            if (settled) return;
            settled = true;
            clearTimeout(timer);
            ipcMain.removeListener('app:quit-ack', onAck);
            resolve(value);
          };
          const onAck = function () { finish(true); };
          const timer = setTimeout(function () { finish(false); }, 1500);
          ipcMain.once('app:quit-ack', onAck);
          mainWindow.webContents.send('app:before-quit');
        });
        // M1 关闭收尾：close-request → 渲染层等待本地保存落库 → close-ack(ok)
        result.closeRequestAckWorks = await new Promise(function (resolve) {
          let settled = false;
          const finish = function (value) {
            if (settled) return;
            settled = true;
            clearTimeout(timer);
            ipcMain.removeListener('app:close-ack', onAck);
            resolve(value);
          };
          const onAck = function (_event, payload) { finish(!!payload && payload.ok !== false); };
          const timer = setTimeout(function () { finish(false); }, 3000);
          ipcMain.on('app:close-ack', onAck);
          mainWindow.webContents.send('app:close-request');
        });
        console.log('LITBOARD_SMOKE ' + JSON.stringify(result));
        const pdfPassed = !SMOKE_PDF || (result.pdfRender && !result.pdfRender.error && result.pdfRender.canvases > 0 &&
          result.pdfRender.pixelRatio >= 1 && result.pdfRender.dprAligned && result.pdfRender.renderer === SMOKE_EXPECT_RENDERER && result.pdfRender.opaqueCanvas &&
          result.pdfRender.textLayer && result.pdfRender.annotationLayer &&
          result.pdfRender.outlineReadable && result.pdfRender.thumbnailRendered &&
          result.pdfRender.relayout && result.pdfRender.relayoutOk && result.pdfRender.dprRefresh &&
          result.pdfRender.renderingProfile && result.pdfRender.renderingProfile.engine === 'mupdf');
        const pdfWritePassed = !SMOKE_PDF || (result.pdfWrite && result.pdfWrite.written === 1 && result.pdfWrite.found === true);
        const pdfTabDetailPassed = !SMOKE_PDF || (result.pdfTabDetailFollowsActive === true && result.multiAttachmentTabsWork === true);
        // EPUB（foliate-js）：引擎常驻 + 传入真实 EPUB 时全链路（打开/翻页/进度/批注/恢复）
        const epubPassed = result.epubEnginePresent === true && (!SMOKE_EPUB || (
          result.epubReader && !result.epubReader.error && result.epubReader.relocations > 0 &&
          result.epubReader.hasCfi && result.epubReader.progressPercent != null &&
          result.epubReader.overlayDrawings >= 1 && result.epubReader.searchWorks && result.epubReader.goToResolved === true));
        // 划词浮层只在传入真实 PDF 的分支里量得到（需要真实文本层造选区）
        const selectionPopoverPassed = !SMOKE_PDF || result.selectionPopoverInsideReading === true;
        const passed = result.desktopBridge && result.modelLoaded && result.tablePresent && result.pdfColumnPresent &&
          result.tableColumnsPresent && result.compactTableRows && result.tableNarrowColumnsKeepWidth && result.tableColumnPickerWorks &&
          result.tableColumnResizeWorks && result.tableResizeDoesNotSort && result.tableHeaderStillSorts &&
           result.markdownLoaded && result.syncUiPresent && result.syncNavGroups === 4 && result.nutstoreTestPresent && result.nutstoreFolderPresent &&
           result.remoteRecoveryUiPresent && result.remoteRecoveryApiPresent && result.remotePlanProgressPresent && result.syncStopPresent &&
           result.autoSyncTogglePresent && result.syncNowInCloudPresent && result.syncRunUnconfiguredGuarded === true &&
          result.dataPathUiPresent && result.dataPathApiPresent && result.dataPathApiWorks && result.dataPathTypable &&
          result.inlineTestStatusPresent && result.nestedFolderUiPresent && result.folderTreeModulePresent &&
          result.muPdfLoaded && result.pdfLayoutTogglePresent && result.pdfReadingThemesWork && result.translationUiPresent && result.journalRankUiPresent &&
          result.searchHelpUiPresent && result.searchHelpOpens === true && result.searchHelpTryWorks === true &&
          result.wordCiteSearchUiPresent && result.wordCiteHelpOpens === true && result.wordCiteHelpTryWorks === true &&
          result.wordCiteSyntaxHintWorks === true && result.wordCiteSyntaxHintClears === true &&
          result.settingsResizeUiPresent && result.settingsResizes === true && result.settingsResizeResets === true &&
          result.bodyOverflowAtMinWidth && result.bodyOverflowAtMinWidth.docOverflow <= 1 &&
          result.modalStackCoverage && result.modalStackCoverage.unregistered && result.modalStackCoverage.unregistered.length === 0 &&
          result.escClosesTopModal === true &&
          result.agentDrawerPresent && result.agentApiPresent && result.agentFileReview && result.agentCoreLoaded &&
          result.agentProviderEditorWorks === true && result.agentProviderWideLayout === true &&
          result.embeddingZhipuPresetPresent === true && result.inlineStatusCompact === true && result.agentModelMenuWorks === true &&
          result.agentPhase2Present && result.agentGraphPresent && result.graphViewerWorks === true &&
          result.agentWebSearchPresent && result.sourceApiLinksPresent && result.updateCheckPresent && result.updateFailureLink &&
          result.agentReaderPresent && result.agentFindLiteraturePresent &&
          result.agentChatRendered === true && result.chatBodyIsFlexColumn === true &&
          result.chatMathRendered === true &&
          result.rightRailPresent && result.railToggleAtBottom && result.railSwitchWorks === true && result.sidebarCollapseWorks === true &&
          result.workspacePanesAligned === true &&
          result.readingRailOk === true &&
          result.journalRankColumnPresent && result.rankRefreshTogglePresent &&
          result.scigreatTestPresent && result.easyscholarTestPresent && result.sourcesTestPresent &&
          result.pdfAnnotationUiPresent &&
          result.pdfDownloadButtonPresent && result.detailActionsCompact && result.simpleFolderDropUi && result.statsOverviewPresent && result.sidebarTagPanelPresent &&
          result.folderImportPresent && result.folderImportContextAction && result.folderImportDropHighlight === true &&
          result.folderImportEndToEnd === true &&
          result.pdfSearchUiPresent && result.pdfSearchTogglePresent && result.pdfSearchOptionsPresent &&
          result.issuesCenterPresent && result.onboardPresent &&
          result.pdfNavigationUiPresent && result.paginationPresent &&
          result.paginationWorks && result.folderCreateOpens && result.folderCrudAndDragWorks && result.renderedRows <= 100 && result.sqliteStorageReady &&
          result.folderRowsCompact === true && result.folderContextActionsPresent === true &&
          result.libraryNavContextMenu === true &&
          result.trashNavPresent && result.smartFolderUiAbsent && result.tagManagePresent && result.cslUiPresent &&
          result.syncIndicatorPresent && result.bridgeUiPresent && result.pdfReaderExtrasPresent && result.pdfSideControlsWork &&
          result.pdfTopTabsPresent && result.titlebarControlsPresent && result.dialogUiPresent && result.zoteroWizardPresent &&
          result.docxExportPresent && result.readerNotePanelPresent && result.epubReaderPresent && result.noteEditorPresent && result.resultViewPresent && result.wordSectionPresent && result.integrationPanelsPresent && result.queryBuilderPresent && result.bulkEditPresent && result.undoPresent &&
          result.queryEnginePresent &&
          result.nestedModalStacking &&
          result.settingsEntryInTopbar && result.railSeedRow && result.railPaneSwitchesToDetail &&
          result.topbarMenuExclusive === true && result.topbarMenuOnTop === true &&
          result.topbarNarrow && result.topbarNarrow.noWrap === true && result.topbarNarrow.topSpread <= 3 &&
          result.topbarNarrow.overflow <= 1 && result.topbarNarrow.innerWidth <= 1090 &&
          result.responsiveLayout.every(layout => layout.docOverflow <= 1 && layout.barOverflow <= 1 &&
            layout.workspaceOverflow <= 1 && layout.buttonsVisible && layout.topSpread <= 3 && layout.viewportMatches) &&
          result.bibSettingsRoundTrip && result.removedSettingsAbsent && result.simplifiedBackupUiPresent &&
          result.saveLibraryWorks && result.cslVendorRender && result.quitAckWorks && result.closeRequestAckWorks && pdfPassed && pdfWritePassed && pdfTabDetailPassed && epubPassed &&
          selectionPopoverPassed;
        await finishSmokeTest(result, passed ? 0 : 1);
      } catch (error) {
        console.error('LITBOARD_SMOKE_ERROR', error);
        await finishSmokeTest({ error: String(error && error.message || error) }, 1);
      }
    });
    mainWindow.webContents.once('did-fail-load', async function (_event, code, description) {
      console.error('LITBOARD_SMOKE_LOAD_FAILED', code, description);
      await finishSmokeTest({ error: description, code: code }, 1);
    });
  }
}
module.exports = { register };
