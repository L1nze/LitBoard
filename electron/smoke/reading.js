/* """PDF 和 EPUB 样本阅读冒烟。由主进程在隔离窗口执行。""" */
/* global document, window, Event */
'use strict';

/** 核验PDF 和 EPUB 样本阅读。 */
module.exports = async function reading(input) {
  const { pdfResourceRequests, pdfPath, epubPath, shotWanted, result } = input;
  if (pdfPath) {
    result.workerSrc = 'mupdf-worker';
    const container = document.createElement('div');
    if (shotWanted) {
      // pointer-events:none：这层只给截图用，不参与命中测试，免得挡住 elementFromPoint 探针
      container.style.cssText = 'position:fixed;inset:0;z-index:9999;background:#777;overflow:auto;padding:24px;pointer-events:none;';
      document.body.appendChild(container);
      window.__smokeShotContainer = container;
    }
    const handle = window.LitPdf.renderPdf(pdfPath, container, {
      scale: input.scale,
      textLayer: true,
      annotations: [{ id: 'smokeannotation', type: 'highlight', color: '#ffd400', text: 'test', comment: '',
        position: { pageIndex: 0, rects: [[10, 10, 60, 25]] }, createdAt: 1, updatedAt: 1 }]
    });
    try {
      const doc = await handle.promise;
      const canvas = container.querySelector('canvas');
      result.pdfRender = {
        pages: doc && doc.numPages,
        canvases: container.querySelectorAll('canvas').length,
        pixelRatio: canvas ? Number(canvas.dataset.pixelRatio) : 0,
        // 1:1 物理像素不变量：位图边长 = CSS 尺寸 × dpr（±1px 取整误差）
        // 默认冒烟容器未挂 DOM，getBoundingClientRect().width 会是 0；读取实际设置的 CSS 宽度。
        dprAligned: canvas ? Math.abs(canvas.width - Math.round(parseFloat(canvas.style.width) * (Number(window.devicePixelRatio) || 1))) <= 1 : false,
        renderer: canvas ? canvas.dataset.renderer || 'mupdf' : '',
        opaqueCanvas: canvas ? canvas.getContext('2d').getContextAttributes().alpha === false : false,
        renderingProfile: { engine: window.LitPdf.engine },
        textLayer: !!container.querySelector('.pdf-text-layer'),
        annotationLayer: !!container.querySelector('.pdf-annotation-mark')
      };
      const outline = await doc.getOutline();
      const thumbPage = await doc.getPage(1);
      const thumbCanvas = document.createElement('canvas');
      await thumbPage.renderToCanvas(thumbCanvas, 0.2, 0);
      result.pdfRender.outlineReadable = Array.isArray(outline);
      result.pdfRender.thumbnailRendered = thumbCanvas.width > 0 && thumbCanvas.height > 0;
      result.pdfRender.pageError = (container.querySelector('.pdf-page-sheet') || {}).dataset
        ? (container.querySelector('.pdf-page-sheet').dataset.renderError || '') : '';
      // relayout（缩放原位重排）：复用文档、旧 canvas 原子替换，数量不增不减
      const firstPageCanvas = container.querySelector('canvas.pdf-page');
      const widthBefore = firstPageCanvas ? firstPageCanvas.width : 0;
      const relaidOut = handle.relayout ? handle.relayout({ scale: input.scale + 0.3 }) : false;
      let relayoutOk = false;
      if (relaidOut) {
        await handle.goToPage(1); // 触发第 1 页按新缩放重绘
        const reCanvas = container.querySelector('canvas.pdf-page');
        relayoutOk = !!reCanvas && container.querySelectorAll('canvas.pdf-page').length === 1 &&
          reCanvas.width > widthBefore && reCanvas.dataset.renderer === input.renderer;
      }
      result.pdfRender.relayout = relaidOut;
      result.pdfRender.relayoutOk = relayoutOk;
      // 模拟把窗口从低 DPI 屏幕移到高 DPI 屏幕：现有文档原位重绘位图。
      const dprDescriptor = Object.getOwnPropertyDescriptor(window, 'devicePixelRatio');
      const originalDpr = Number(window.devicePixelRatio) || 1;
      try {
        Object.defineProperty(window, 'devicePixelRatio', { configurable: true, value: Math.max(2, originalDpr + 1) });
        const beforeDprCanvas = container.querySelector('canvas.pdf-page');
        window.dispatchEvent(new Event('resize'));
        await handle.goToPage(1);
        const afterDprCanvas = container.querySelector('canvas.pdf-page');
        result.pdfRender.dprRefresh = !!afterDprCanvas && afterDprCanvas !== beforeDprCanvas &&
          Math.abs(Number(afterDprCanvas.dataset.pixelRatio) - window.LitPdf.renderPixelRatio(
            afterDprCanvas.parentElement._litViewport, window.devicePixelRatio)) < 0.02;
      } finally {
        if (dprDescriptor) Object.defineProperty(window, 'devicePixelRatio', dprDescriptor);
        else delete window.devicePixelRatio;
        window.dispatchEvent(new Event('resize'));
      }
      result.pdfResourceRequests = pdfResourceRequests;
      const writeBytes = await window.litboardDesktop.readFileBytes(pdfPath);
      const writeResult = await window.LitPdf.writeAnnotations(new Uint8Array(writeBytes), [{
        id: 'smoke-mupdf-annotation', type: 'highlight', color: '#ffd400', text: 'test', comment: 'smoke',
        position: { pageIndex: 0, rects: [[20, 20, 100, 40]] }, createdAt: 1, updatedAt: 1
      }]);
      const readBack = await window.LitPdf.readAnnotations(null, new Uint8Array(writeResult.bytes));
      result.pdfWrite = { written: writeResult.written, found: readBack.some(function (item) { return item.id === 'smoke-mupdf-annotation'; }) };
    } catch (error) {
      result.pdfRender = { error: String(error && error.message || error) };
    }
  } else {
    await new Promise(function (resolve) { setTimeout(resolve, 300); });
  }
  // EPUB 阅读链（foliate-js）：打开 → 翻页 → 进度 → 批注高亮 → 恢复阅读位置
  result.epubEnginePresent = !!window.LitFoliate && !!window.LitEpub;
  if (epubPath && result.epubEnginePresent) {
    const epubHost = document.createElement('div');
    epubHost.style.cssText = 'position:fixed;left:-9999px;top:0;width:640px;height:800px;';
    document.body.appendChild(epubHost);
    try {
      const epubBytes = await window.litboardDesktop.readFileBytes(epubPath);
      let relocated = 0;
      let lastCfi = '';
      const epubApi = window.LitEpub.openEpub(epubBytes, {
        container: epubHost,
        onRelocated: function (cfi) { relocated++; lastCfi = cfi; }
      });
      await epubApi.display();
      const tocList = await epubApi.toc();
      await epubApi.next();
      await new Promise(function (resolve) { setTimeout(resolve, 300); });
      const progAfterNext = epubApi.progress();
      const visibleAfterNext = epubApi.visibleText();
      const lookup = visibleAfterNext.trim().split(/\s+/)[0].slice(0, 4);
      let searchWorks = !lookup;
      if (lookup) {
        const hits = await epubApi.search(lookup);
        searchWorks = !!hits.length && await epubApi.highlightSearchMatch(hits[0]);
        await epubApi.clearSearchHighlight();
      }
      // 批注高亮：add 后 overlayer 应有 SVG 绘制内容
      if (lastCfi) epubApi.rendition.annotations.add('highlight', lastCfi, { id: 'smoke-epub-ann' }, null, 'lb-epub-ann', { fill: '#ffd400' });
      await new Promise(function (resolve) { setTimeout(resolve, 400); });
      let overlayDrawings = 0;
      try {
        const fv = epubHost.querySelector('foliate-view');
        const c = fv && fv.renderer && fv.renderer.getContents ? fv.renderer.getContents() : [];
        const ol = c.find(function (x) { return x.overlayer; });
        overlayDrawings = ol ? ol.overlayer.element.childElementCount : 0;
      } catch (e) {}
      // 恢复阅读位置（goTo 上一处 cfi）
      const gone = lastCfi ? await epubApi.goTo(lastCfi) : null;

      await new Promise(function (resolve) { setTimeout(resolve, 300); });
      result.epubReader = {
        relocations: relocated,
        hasCfi: !!lastCfi,
        tocItems: tocList.length,
        progressPercent: progAfterNext ? Math.round(progAfterNext.percent) : null,
        visibleTextPreview: (visibleAfterNext || '').slice(0, 24),
        searchWorks: searchWorks,
        overlayDrawings: overlayDrawings,
        goToResolved: !!gone
      };
      epubApi.destroy();
    } catch (error) {
      result.epubReader = { error: String(error && error.message || error) };
    } finally {
      if (epubHost.parentNode) epubHost.parentNode.removeChild(epubHost);
    }
  }
};
