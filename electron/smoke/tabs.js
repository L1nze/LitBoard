/* """多附件标签页与目录导入冒烟。由主进程在隔离窗口执行。""" */
/* global document, NodeFilter, window, MouseEvent, requestAnimationFrame */
'use strict';

/** 核验多附件标签页与目录导入。 */
module.exports = async function tabs(input) {
  const { pdfPath, folderPath, secondPdfPath, result, settle } = input;
  // 阅读标签切换必须同步详情抽屉：先分别打开 A/B，再通过顶部标签回切。
  // 这只在传入真实 PDF 的 smoke 中运行，避免标准启动冒烟额外加载 PDF。
  result.pdfTabDetailFollowsActive = !pdfPath;
  result.multiAttachmentTabsWork = !secondPdfPath;
  if (pdfPath) {
    try {
      const smokePdfPath = String(pdfPath).split(String.fromCharCode(92)).join('/');
      const tabTitleA = 'Smoke PDF Tab A';
      const tabTitleB = 'Smoke PDF Tab B';
      document.querySelector('#btn-paste').click();
      document.querySelector('#paste-area').value =
        '@article{smokePdfTabA, title={' + tabTitleA + '}, author={Doe, Jane}, year={2026}, journal={Smoke}, file={' + smokePdfPath +
          (secondPdfPath ? ';' + String(secondPdfPath).split(String.fromCharCode(92)).join('/') : '') + '}}' + String.fromCharCode(10) +
        '@article{smokePdfTabB, title={' + tabTitleB + '}, author={Doe, John}, year={2026}, journal={Smoke}, file={' + smokePdfPath + '}}';
      document.querySelector('#paste-ok').click();
      await settle();
      document.querySelector('#import-folder-ok').click();
      for (let i = 0; i < 60 && !Array.prototype.some.call(document.querySelectorAll('#table-body tr.lit-row'), function (row) {
        return row.textContent.indexOf(tabTitleB) !== -1;
      }); i++) await settle();
      const waitFor = async function (predicate) {
        for (let i = 0; i < 120; i++) {
          if (predicate()) return true;
          await new Promise(function (resolve) { setTimeout(resolve, 25); });
        }
        return false;
      };
      const selectAndOpen = async function (title) {
        const row = Array.prototype.find.call(document.querySelectorAll('#table-body tr.lit-row'), function (item) {
          return item.textContent.indexOf(title) !== -1;
        });
        if (!row) return false;
        (row.querySelector('td') || row).click();
        await settle();
        const readButton = document.querySelector('#d-links [data-act="read-pdf"]');
        if (!readButton) return false;
        readButton.click();
        return waitFor(function () {
          return !document.querySelector('#pdf-overlay').hidden &&
            document.querySelector('#pdf-title').textContent.indexOf(title) !== -1;
        });
      };
      const firstOpened = await selectAndOpen(tabTitleA);
      // 划词翻译浮层必须收在阅读视图内：它 z-index 低于右栏浮层与顶栏，越界的部分会被压住
      // （真机截图里顶栏菜单就是这样被右栏裁掉的）。造一个真实选区触发它，再量四个边。
      result.selectionPopoverInsideReading = false;
      result.selectionPopoverDiag = 'skipped';
      if (firstOpened) {
        const scroll = document.querySelector('#pdf-scroll');
        // 先把页面放大几档：小页面上「最右的文本」离阅读区右缘还很远，浮层根本不会越界，
        // 断言就没有咬合力；放大到文本贴住右缘，不钳制时浮层必然伸到侧栏底下。
        for (let i = 0; i < 3; i++) {
          document.querySelector('#pdf-zoom-in').click();
          await new Promise(function (resolve) { setTimeout(resolve, 120); });
        }
        // 文本层是渲染完成后异步挂上的（缩放会重建）：span 要等 MuPDF 把整页
        // 结构文本走完才写进 DOM，大文档首屏能差出几百毫秒。必须等到层里真的有
        // span 再取样，否则量到的是刚建出来的空层，断言恒假。
        let layer = scroll && scroll.querySelector('.pdf-text-layer');
        for (let i = 0; i < 120 && !(layer && layer.querySelector('span')); i++) {
          await new Promise(function (resolve) { setTimeout(resolve, 50); });
          layer = scroll.querySelector('.pdf-text-layer');
        }
        const walker = layer ? document.createTreeWalker(layer, NodeFilter.SHOW_TEXT) : null;
        // 挑「最靠右的一行文本」并选它的尾部：只有选区贴着阅读区右缘，浮层才有越界风险
        // （不钳制时会伸到浮层侧栏底下 / 顶栏之上），断言才有咬合力
        let textNode = null;
        let bestRight = -Infinity;
        let node = walker ? walker.nextNode() : null;
        while (node) {
          if (String(node.textContent || '').trim()) {
            const probeRange = document.createRange();
            probeRange.selectNodeContents(node);
            const probeRect = probeRange.getBoundingClientRect();
            if (probeRect.width > 0 && probeRect.right > bestRight) {
              bestRight = probeRect.right;
              textNode = node;
            }
          }
          node = walker.nextNode();
        }
        if (!textNode) {
          result.selectionPopoverDiag = layer ? 'no-text-node' : 'no-text-layer';
        } else {
          const range = document.createRange();
          range.setStart(textNode, Math.max(0, textNode.textContent.length - 8));
          range.setEnd(textNode, textNode.textContent.length);
          const selection = window.getSelection();
          selection.removeAllRanges();
          selection.addRange(range);
          const selectionRect = range.getBoundingClientRect();
          scroll.dispatchEvent(new MouseEvent('mouseup', { bubbles: true }));
          const popover = document.querySelector('#pdf-translation-popover');
          for (let i = 0; i < 40 && popover.hidden; i++) {
            await new Promise(function (resolve) { setTimeout(resolve, 25); });
          }
          if (popover.hidden) {
            result.selectionPopoverDiag = 'not-shown';
          } else {
            const popRect = popover.getBoundingClientRect();
            const viewRect = document.querySelector('#pdf-overlay').getBoundingClientRect();
            const inside = popRect.left >= viewRect.left - 1 && popRect.right <= viewRect.right + 1 &&
              popRect.top >= viewRect.top - 1 && popRect.bottom <= viewRect.bottom + 1;
            const hit = document.elementFromPoint(Math.round(popRect.left + popRect.width / 2), Math.round(popRect.top + 16));
            const uncovered = !!hit && (hit === popover || popover.contains(hit));
            // 模拟选区靠近底部时的初始落点，再让异步译文撑高弹层。
            // 旧实现只在选区出现时定位一次，译文填入后会越过阅读区底边。
            popover.style.top = Math.max(viewRect.top + 12, viewRect.bottom - popRect.height - 12) + 'px';
            const translation = document.querySelector('#pdf-translation-result');
            translation.hidden = false;
            translation.textContent = 'Translated passage. '.repeat(200);
            await new Promise(function (resolve) { requestAnimationFrame(function () { requestAnimationFrame(resolve); }); });
            const expandedRect = popover.getBoundingClientRect();
            const expandedInside = expandedRect.top >= viewRect.top - 1 && expandedRect.bottom <= viewRect.bottom + 1;
            result.selectionPopoverInsideReading = inside && uncovered && expandedInside;
            result.selectionPopoverDiag = {
              inside: inside, uncovered: uncovered, expandedInside: expandedInside,
              pop: [Math.round(popRect.left), Math.round(popRect.top), Math.round(popRect.right), Math.round(popRect.bottom)],
              expanded: [Math.round(expandedRect.top), Math.round(expandedRect.bottom)],
              view: [Math.round(viewRect.left), Math.round(viewRect.top), Math.round(viewRect.right), Math.round(viewRect.bottom)],
              selection: [Math.round(selectionRect.left), Math.round(selectionRect.right)]
            };
            selection.removeAllRanges();
            popover.hidden = true;
          }
        }
      }
      document.querySelector('#pdf-tabs .pdf-tab:first-child .pdf-tab-title').click();
      await settle();
      const secondOpened = await selectAndOpen(tabTitleB);
      const tabButton = function (title) {
        return Array.prototype.find.call(document.querySelectorAll('#pdf-tabs .pdf-tab-title'), function (button) {
          return button.title === title;
        });
      };
      const tabA = tabButton(tabTitleA);
      if (tabA) tabA.click();
      const switchedToA = await waitFor(function () {
        return document.querySelector('#pdf-title').textContent.indexOf(tabTitleA) !== -1 &&
          document.querySelector('#d-title').textContent === tabTitleA;
      });
      const tabB = tabButton(tabTitleB);
      if (tabB) tabB.click();
      const switchedToB = await waitFor(function () {
        return document.querySelector('#pdf-title').textContent.indexOf(tabTitleB) !== -1 &&
          document.querySelector('#d-title').textContent === tabTitleB;
      });
      result.pdfTabDetailFollowsActive = firstOpened && secondOpened && switchedToA && switchedToB;
      if (secondPdfPath) {
        const visible = file => document.querySelector('#pdf-title').textContent.endsWith(' · ' + file.split(/[\\/]/).pop());
        document.querySelector('#pdf-tabs .pdf-tab:first-child .pdf-tab-title').click();
        await selectAndOpen(tabTitleA);
        const opens = Array.from(document.querySelectorAll('#drawer [data-att-action="open"]'));
        result.multiAttachmentDiag = { opens: opens.length };
        if (opens.length === 2) {
          const secondId = opens[1].dataset.attId;
          opens[1].click();
          const openedSecond = await waitFor(() => visible(secondPdfPath) &&
            !!document.querySelector('#pdf-scroll canvas'));
          const samePaperTabs = Array.from(document.querySelectorAll('#pdf-tabs .pdf-tab-title')).filter(button => button.title === tabTitleA);
          result.multiAttachmentDiag.openedSecond = openedSecond;
          result.multiAttachmentDiag.tabs = samePaperTabs.length;
          result.multiAttachmentDiag.title = document.querySelector('#pdf-title').textContent;
          if (samePaperTabs.length === 2) {
            samePaperTabs[0].click();
            const restoredFirst = await waitFor(() => visible(pdfPath));
            samePaperTabs[1].click();
            const restoredSecond = await waitFor(() => visible(secondPdfPath));
            const stored = await window.litboardDesktop.loadLibrary();
            const papers = stored.papers.filter(p => p.title === tabTitleA && !p.deletedAt);
            Object.assign(result.multiAttachmentDiag, { restoredFirst, restoredSecond, papers: papers.length,
              attachments: papers.map(p => p.attachments.map(a => ({ id: a.id, fileName: a.fileName }))) });
            result.multiAttachmentTabsWork = openedSecond && restoredFirst && restoredSecond && papers.length === 1 &&
              papers[0].attachments.length === 2 && papers[0].attachments.some(a => a.id === secondId);
          }
        }
      }
    } catch (error) {
      result.pdfTabDetailFollowsActive = false;
      result.pdfTabDetailDiag = String(error && error.message || error);
    }
  }
  // 底部模型徽标 = 切换入口：点开必须列出刚在设置里加的服务商与模型（分组菜单 + 管理模型…）
  document.querySelector('#btn-agent').click();
  await settle();
  document.querySelector('#agent-model-btn').click();
  await settle();
  const modelMenu = document.querySelector('#ctx-menu');
  const menuText = modelMenu ? modelMenu.textContent : '';
  result.agentModelMenuWorks = !!modelMenu &&
    menuText.indexOf('Smoke Provider') !== -1 && menuText.indexOf('deepseek-smoke') !== -1 &&
    menuText.indexOf('管理模型…') !== -1;
  // 诊断留痕：菜单没出来时能直接看出是「徽标文案不对」还是「菜单根本没开」
  result.agentModelMenuDiag = {
    button: document.querySelector('#agent-model-btn') ? 'ok' : 'missing',
    label: String(document.querySelector('#agent-model').textContent),
    menu: menuText.slice(0, 200)
  };
  // 点菜单外任意处即收起（app.js 的全局 click 监听）
  document.querySelector('.workspace').dispatchEvent(new MouseEvent('click', { bubbles: true }));
  await settle();
  result.folderImportEndToEnd = !folderPath;
  if (folderPath && window.litboardSmokeImportFolder) {
    const scanned = await window.litboardDesktop.scanFolder({ path: folderPath });
    const planned = window.LitFolderImport.planFolderImport({ scan: scanned, folders: [], targetFolderId: '' });
    await window.litboardSmokeImportFolder(folderPath, '');
    const loaded = await window.litboardDesktop.loadLibrary();
    const root = loaded.folders.find(folder => folder.name === 'folder-import-fixture' && !folder.deletedAt);
    const child = root && loaded.folders.find(folder => folder.name === 'Nested' && folder.parentId === root.id);
    const titles = ['smoke-folder-alpha', 'smoke-folder-beta'];
    const papers = loaded.papers.filter(paper => titles.includes(paper.title) && !paper.deletedAt);
    const firstPass = scanned.ok && scanned.hiddenSkipped === 1 && scanned.files.length === 3 &&
      scanned.files.every(file => /^[a-f0-9]{64}$/.test(file.sourceKey)) &&
      planned.files.length === 2 && planned.skippedUnsupported === 1 &&
      !!child && papers.length === 2 && papers.every(paper =>
      paper.folderIds.includes(child.id) && paper.attachments.length === 1 &&
      paper.attachments[0].path && paper.sourceMeta.folderImportKey);
    await window.litboardSmokeImportFolder(folderPath, '');
    const reloaded = await window.litboardDesktop.loadLibrary();
    result.folderImportEndToEnd = firstPass &&
      reloaded.folders.filter(folder => !folder.deletedAt && (folder.id === root.id || folder.id === child.id)).length === 2 &&
      reloaded.papers.filter(paper => titles.includes(paper.title) && !paper.deletedAt).length === 2;
  }
};
