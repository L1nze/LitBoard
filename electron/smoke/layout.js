/* """验证窗口缩放、工具栏和弹窗栈。""" */
'use strict';
/** 检查小窗口和布局。 */
module.exports = async function layout(mainWindow, result) {
  // 顶栏在最小窗宽（minWidth 1080）下必须仍单行且不横向溢出——顶栏加按钮后守住这条
  mainWindow.webContents.send('update:status', { packaged: true, status: 'error', error: 'fixture: HTTP 403 / DNS' });
  result.updateFailureLink = await mainWindow.webContents.executeJavaScript(`(async function () {
    const link = document.querySelector('#topbar-update-download');
    for (let n = 0; link && link.hidden && n < 30; n++) await new Promise(r => setTimeout(r, 15));
    return !!link && !link.hidden && link.href === 'https://github.com/L1nze/LitBoard/releases/latest' &&
      link.target === '_blank' && document.querySelector('#topbar-check-update').title.includes('HTTP 403 / DNS');
  })()`);
  mainWindow.webContents.send('update:status', { packaged: true, status: 'up-to-date' });
  const sizeBefore = mainWindow.getContentSize();
  mainWindow.setContentSize(1080, sizeBefore[1]);
  await new Promise(function (resolve) { setTimeout(resolve, 300); });
  result.topbarNarrow = await mainWindow.webContents.executeJavaScript(`(function () {
    const bar = document.querySelector('.topbar');
    const actions = Array.prototype.slice.call(document.querySelectorAll('.topbar-actions'));
    const tops = Array.prototype.slice.call(document.querySelectorAll('.topbar .btn'))
      .filter(function (b) { return !b.hidden && b.getBoundingClientRect().height > 0; })
      .map(function (b) { return b.getBoundingClientRect().top; });
    return {
      innerWidth: window.innerWidth,
      overflow: bar.scrollWidth - bar.clientWidth,
      // 换行会让两行按钮的 top 相差约一行高（30px 上下）；未换行时各按钮高度不同，
      // 居中后 top 仍有 ±1px 出入，故用「最大间距」判定而不是去重计数
      topSpread: Math.round(Math.max.apply(null, tops) - Math.min.apply(null, tops)),
      noWrap: actions.every(function (a) { return getComputedStyle(a).flexWrap === 'nowrap'; })
    };
  })()`);
  // 最小窗宽下正文不得横向溢出（三栏网格 + 轨栏的宽度预算必须落在 1080 内）——仍处于上面的 1080 尺寸
  result.bodyOverflowAtMinWidth = await mainWindow.webContents.executeJavaScript(`(function () {
    var ws = document.querySelector('.workspace');
    return {
      innerWidth: window.innerWidth,
      docOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      workspaceOverflow: ws ? ws.scrollWidth - ws.clientWidth : 0
    };
  })()`);
  // 字体缩放会改变 CSS 视口宽度；同时覆盖顶栏断点两侧和补全中的长文案。
  result.responsiveLayout = [];
  const zoomBefore = mainWindow.webContents.getZoomFactor();
  const toolbarBefore = await mainWindow.webContents.executeJavaScript(`(() => {
    const label = document.querySelector('#btn-enrich .btn-label');
    const stop = document.querySelector('#btn-enrich-stop');
    const issues = document.querySelector('#btn-issues');
    const ws = document.querySelector('.workspace');
    const before = { label: label.textContent, stop: stop.hidden, issues: issues.hidden, transition: ws.style.transition };
    // 隐藏窗口可能暂停动画帧；直接验证最终轨道宽度，避免采到过渡中间态。
    ws.style.transition = 'none';
    label.textContent = 'Enriching 10000/10000';
    stop.hidden = false;
    issues.hidden = false;
    return before;
  })()`);
  for (const zoom of [1, 1.2, 1.3]) {
    mainWindow.webContents.setZoomFactor(zoom);
    for (const width of [1080, 1240, 1280, 1512]) {
      mainWindow.setContentSize(width, sizeBefore[1]);
      // 隐藏窗口的原生 resize 派发可能滞后；截图刷新视口，再走真实的 resize handler。
      await mainWindow.webContents.capturePage();
      await mainWindow.webContents.executeJavaScript(`window.dispatchEvent(new Event('resize'));`);
      await new Promise(resolve => setTimeout(resolve, 500));
      const layout = await mainWindow.webContents.executeJavaScript(`(() => {
        const bar = document.querySelector('.topbar');
        const ws = document.querySelector('.workspace');
        const buttons = [...bar.querySelectorAll('button')].filter(b => b.getBoundingClientRect().height > 0);
        const rects = buttons.map(b => b.getBoundingClientRect());
        const tops = rects.map(r => r.top);
        return {
          innerWidth,
          docOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
          barOverflow: bar.scrollWidth - bar.clientWidth,
          workspaceOverflow: ws.scrollWidth - ws.clientWidth,
          workspaceWidth: ws.clientWidth,
          gridColumns: getComputedStyle(ws).gridTemplateColumns,
          sideWidths: [ws.dataset.leftWidth, ws.dataset.rightWidth],
          buttonsVisible: rects.every(r => r.left >= -1 && r.right <= innerWidth + 1 && r.width >= 30),
          topSpread: Math.round(Math.max(...tops) - Math.min(...tops))
        };
      })()`);
      const viewportMatches = Math.abs(layout.innerWidth - mainWindow.getContentSize()[0] / zoom) <= 3;
      result.responsiveLayout.push({ width, zoom, viewportMatches, ...layout });
    }
  }
  await mainWindow.webContents.executeJavaScript(`(() => {
    const before = ${JSON.stringify(toolbarBefore)};
    document.querySelector('#btn-enrich .btn-label').textContent = before.label;
    document.querySelector('#btn-enrich-stop').hidden = before.stop;
    document.querySelector('#btn-issues').hidden = before.issues;
    document.querySelector('.workspace').style.transition = before.transition;
  })()`);
  mainWindow.webContents.setZoomFactor(zoomBefore);
  mainWindow.setContentSize(sizeBefore[0], sizeBefore[1]);
  // 弹窗栈覆盖：DOM 里每个 .modal-mask 都必须在 LitModal 登记（漏登记 = Esc 关不掉 + 单键快捷键穿透）
  result.modalStackCoverage = await mainWindow.webContents.executeJavaScript(`(function () {
    var api = window.LitModal;
    if (!api) return { skipped: true };
    var stack = api._stack || api;
    if (typeof stack.list !== 'function') return { skipped: true };
    var registered = stack.list().map(function (entry) { return entry.id; });
    var ids = Array.prototype.map.call(document.querySelectorAll('.modal-mask'), function (el) { return el.id; })
      .filter(function (id) { return !!id; });
    return {
      maskCount: ids.length,
      unregistered: ids.filter(function (id) { return registered.indexOf(id) === -1; })
    };
  })()`);
  // Esc 必须关掉最顶层弹窗（含曾经漏登记的引文网络面板）
  result.escClosesTopModal = await mainWindow.webContents.executeJavaScript(`new Promise(function (resolve) {
    var mask = document.querySelector('#graph-mask');
    if (!mask || !window.LitModal) return resolve(false);
    mask.hidden = false;
    setTimeout(function () {
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      setTimeout(function () { resolve(mask.hidden === true); }, 200);
    }, 200);
  })`);
};
