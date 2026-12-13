/* """弹窗和设置布局冒烟。由主进程在隔离窗口执行。""" */
/* global getComputedStyle, requestAnimationFrame, document, Event, PointerEvent, window, MouseEvent */
'use strict';

/** 核验弹窗和设置布局。 */
module.exports = async function dialogs(input) {
  const { result } = input;
  // 弹窗栈：嵌套打开时后开者必须盖住先开者（设置 → Zotero 导入向导），与 DOM 顺序无关
  const zIndexOf = function (el) { return Number(getComputedStyle(el).zIndex) || 0; };
  const settle = function () { return new Promise(function (resolve) { requestAnimationFrame(resolve); }); };
  // 检索语法速查：? 按钮能开浮层（常用层 + 折叠的高级层），示例点选即填入搜索框
  document.querySelector('#btn-search-help').click();
  await settle();
  const helpPop = document.querySelector('#search-help-pop');
  result.searchHelpOpens = !!helpPop && !helpPop.hidden &&
    helpPop.textContent.indexOf('常用') !== -1 &&
    helpPop.textContent.indexOf('高级语法') !== -1 &&
    helpPop.querySelectorAll('.search-help-try').length >= 15;
  result.searchHelpDiag = {
    hidden: helpPop ? helpPop.hidden : 'missing',
    tries: helpPop ? helpPop.querySelectorAll('.search-help-try').length : -1,
    hasCommon: helpPop ? helpPop.textContent.indexOf('常用') !== -1 : false,
    hasAdv: helpPop ? helpPop.textContent.indexOf('高级语法') !== -1 : false
  };
  helpPop.querySelector('.search-help-try').click();
  await settle();
  result.searchHelpTryWorks = document.querySelector('#search-help-pop').hidden &&
    document.querySelector('#search').value.length > 0;
  document.querySelector('#search').value = '';
  document.querySelector('#search').dispatchEvent(new Event('input', { bubbles: true }));
  // 「插入引文」的检索框共用同一个速查浮层：示例要写回弹窗自己的输入框，不是主搜索框。
  // 直接显示弹窗（不经顶栏按钮——那条路要求真机装着 Word 且开着文档）。
  const wordCiteMask = document.querySelector('#word-cite-mask');
  const wordCiteInput = document.querySelector('#word-cite-search');
  wordCiteMask.hidden = false;
  await settle();
  document.querySelector('#btn-word-cite-help').click();
  await settle();
  result.wordCiteHelpOpens = !document.querySelector('#search-help-pop').hidden;
  document.querySelector('#search-help-pop').querySelector('.search-help-try').click();
  await settle();
  result.wordCiteHelpTryWorks = document.querySelector('#search-help-pop').hidden &&
    wordCiteInput.value.length > 0 &&
    document.querySelector('#search').value === '';
  // 语法走 js/query.js：写错的语法挂出提示（与主检索框同一条反馈），写对了收回
  wordCiteInput.value = '(';
  wordCiteInput.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  result.wordCiteSyntaxHintWorks = !document.querySelector('#word-cite-hint').hidden;
  wordCiteInput.value = 'tag:综述';
  wordCiteInput.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  result.wordCiteSyntaxHintClears = document.querySelector('#word-cite-hint').hidden;
  wordCiteInput.value = '';
  wordCiteInput.dispatchEvent(new Event('input', { bubbles: true }));
  wordCiteMask.hidden = true;
  await settle();
  document.querySelector('#btn-sync').click();
  await settle();
  const settingsMask = document.querySelector('#sync-mask');
  // 设置框拖右下角手柄改尺寸：拖小 → 拖大（撞视口上限即钳制）→ 双击复位回默认
  const settingsModal = settingsMask.querySelector('.sync-modal');
  const grip = document.querySelector('#sync-resize-grip');
  // 手柄改变布局尺寸，入场动画仅缩放绘制层。
  const layoutSize = () => ({ width: settingsModal.offsetWidth, height: settingsModal.offsetHeight });
  const modalRect = layoutSize();
  result.settingsResizeUiPresent = !!grip &&
    getComputedStyle(settingsModal).position === 'relative' &&
    getComputedStyle(grip).cursor === 'nwse-resize';
  if (grip) {
    // 弹窗由遮罩居中，尺寸 = 指针到中心的距离 ×2；合成 PointerEvent 走同一条链路
    const maskRect = settingsMask.getBoundingClientRect();
    const cx = maskRect.left + maskRect.width / 2;
    const cy = maskRect.top + maskRect.height / 2;
    const pointer = function (type, x, y) {
      grip.dispatchEvent(new PointerEvent(type, {
        bubbles: true, cancelable: true, pointerId: 1, clientX: x, clientY: y
      }));
    };
    pointer('pointerdown', cx + modalRect.width / 2, cy + modalRect.height / 2);
    pointer('pointermove', cx + 300, cy + 180);
    pointer('pointerup', cx + 300, cy + 180);
    await settle();
    const small = layoutSize();
    pointer('pointerdown', cx + small.width / 2, cy + small.height / 2);
    pointer('pointermove', cx + 900, cy + 450);
    pointer('pointerup', cx + 900, cy + 450);
    await settle();
    const big = layoutSize();
    result.settingsResizeDiag = {
      before: [Math.round(modalRect.width), Math.round(modalRect.height)],
      small: [Math.round(small.width), Math.round(small.height)],
      big: [Math.round(big.width), Math.round(big.height)],
      viewport: [window.innerWidth, window.innerHeight]
    };
    result.settingsResizes = small.width < modalRect.width - 100 && small.height < modalRect.height - 100 &&
      big.width > small.width + 100 && big.height > small.height + 100;
    grip.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await settle();
    const reset = layoutSize();
    result.settingsResizeDiag.reset = [Math.round(reset.width), Math.round(reset.height)];
    result.settingsResizeResets = !settingsModal.style.width && !settingsModal.style.height &&
      Math.abs(reset.width - modalRect.width) < 1 && Math.abs(reset.height - modalRect.height) < 1;
  }
  document.querySelector('#sync-import-zotero').click();
  await settle();
  const wizardMask = document.querySelector('#zotero-import-mask');
  const nestedVisibleStacked = !settingsMask.hidden && !wizardMask.hidden &&
    zIndexOf(wizardMask) > zIndexOf(settingsMask) && zIndexOf(settingsMask) > 0;
  document.querySelector('#zotero-wiz-cancel').click();
  await settle();
  // 关掉向导后设置框重新成为最上层
  const parentRestored = !settingsMask.hidden && zIndexOf(settingsMask) > 0 && zIndexOf(wizardMask) === 210;
  document.querySelector('#sync-close').click();
  await settle();
  // 全部关闭后内联 z-index 复位回 css 默认，不留长期覆盖
  result.nestedModalStacking = nestedVisibleStacked && parentRestored &&
    zIndexOf(wizardMask) === 210 && zIndexOf(settingsMask) === 210;
  input.settle = settle;
};
