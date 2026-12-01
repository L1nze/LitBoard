/* """处理侧栏文件夹拖放，用固定行与单一落点提示排序、嵌套和根级移动。""" */
(function (root, factory) {
  var tree = typeof module === 'object' && module.exports ? require('../foldertree.js') : root.LitFolderTree;
  var api = factory(tree);
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (root) root.LitFolderDrag = api;
})(typeof window !== 'undefined' ? window : null, function (tree) {
  'use strict';

  const rowSelector = '.folder-item[data-folder]';
  const mark = { before: 'drag-before', after: 'drag-after', inside: 'drag-over', rootEnd: 'folder-root-drop' };

  /** 从行间空隙找下方第一行，末尾空白返回空。 */
  function nextRow(list, y) {
    let low = 0, high = list.children.length;
    while (low < high) {
      const mid = Math.floor((low + high) / 2);
      if (list.children[mid].getBoundingClientRect().bottom <= y) low = mid + 1;
      else high = mid;
    }
    return list.children[low] || null;
  }

  /** 同级后插的指示线位于整棵可见子树之后。 */
  function markerRow(row, mode) {
    if (mode !== 'after') return row;
    const level = Number(row.getAttribute('aria-level'));
    let end = row;
    while (end.nextElementSibling && Number(end.nextElementSibling.getAttribute('aria-level')) > level) end = end.nextElementSibling;
    return end;
  }

  class FolderDrag {
    /** 绑定目录树和明确的根级落区。 */
    constructor(options) {
      this.options = options;
      this.list = options.list;
      this.ids = [];
      this.marked = [];
      this.hover = null;
      this.timer = null;
      this.finish = () => this.end();
      this.list.addEventListener('dragstart', event => this.start(event));
      this.list.addEventListener('dragend', this.finish);
      [this.list].concat(options.roots).forEach(zone => {
        zone.addEventListener('dragenter', event => this.over(event));
        zone.addEventListener('dragover', event => this.over(event));
        zone.addEventListener('dragleave', event => this.leave(event));
        zone.addEventListener('drop', event => this.drop(event));
      });
    }

    /** 供外部文件导入识别内部拖动。 */
    get active() { return this.ids.length > 0; }

    /** 固定源集合与禁放子树，保留原行节点。 */
    start(event) {
      const row = event.target.closest(rowSelector);
      if (!row || !event.dataTransfer) return;
      if (event.target.closest('.folder-toggle')) { event.preventDefault(); return; }
      this.end();
      const id = row.dataset.folder, selected = this.options.selected();
      this.ids = selected.includes(id) ? selected.slice() : [id];
      this.blocked = tree.collectSubtreeIds(this.options.folders(), this.ids);
      event.dataTransfer.setData('application/x-litboard-folder', JSON.stringify(this.ids));
      event.dataTransfer.effectAllowed = 'move';
      this.marked = Array.from(this.list.children).filter(item => this.blocked[item.dataset.folder]);
      this.marked.forEach(item => item.classList.add('dragging'));
      this.source = row;
      row.addEventListener('dragend', this.finish);
      if (this.ids.length > 1) row.dataset.dragCount = String(this.ids.length);
      this.list.classList.add('folder-reordering');
    }

    /** 同一套坐标判定用于提示与松手提交。 */
    target(event) {
      const zone = event.currentTarget;
      let row = zone === this.list && event.target.closest(rowSelector);
      if (!row && zone === this.list) row = nextRow(this.list, event.clientY);
      if (!row) return { zone, row: zone, id: null, mode: 'rootEnd' };
      const rect = row.getBoundingClientRect(), y = event.clientY - rect.top;
      if (y < 0 && this.blocked[row.dataset.folder]) {
        const previous = row.previousElementSibling;
        if (previous && !this.blocked[previous.dataset.folder]) return { zone, row: previous, id: previous.dataset.folder, mode: 'after' };
      }
      if (this.blocked[row.dataset.folder] || !rect.height) return null;
      const last = this.hover && this.hover.row === row ? this.hover.mode : '';
      const mode = y < 0 ? 'before' : tree.dropModeFromRatio(y / rect.height, last, 2 / rect.height);
      return { zone, row, id: row.dataset.folder, mode };
    }

    /** 同时只绘制一个插入位置或放入目标。 */
    paint(next) {
      const old = this.hover;
      if (old && next && old.row === next.row && old.mode === next.mode && old.marker.isConnected) return;
      clearTimeout(this.timer);
      this.timer = null;
      if (old) {
        old.marker.classList.remove(mark[old.mode]);
        old.marker.style.removeProperty('--drop-depth');
      }
      this.hover = next;
      if (!next) return;
      next.marker = markerRow(next.row, next.mode);
      if (next.mode === 'before' || next.mode === 'after') {
        next.marker.style.setProperty('--drop-depth', String(Number(next.row.getAttribute('aria-level')) - 1));
      }
      next.marker.classList.add(mark[next.mode]);
      if (next.mode === 'inside' && next.row.classList.contains('collapsed') && !next.row.querySelector('.folder-toggle').disabled) {
        this.timer = setTimeout(() => {
          if (this.hover === next && next.row.isConnected) this.options.expand(next.id);
        }, 600);
      }
    }

    /** 更新可投放反馈，自身与后代保持禁放。 */
    over(event) {
      if (!this.active) return;
      const next = this.target(event);
      this.paint(next);
      if (event.dataTransfer) event.dataTransfer.dropEffect = next ? 'move' : 'none';
      if (next) event.preventDefault();
      event.stopPropagation();
    }

    /** 仅在指针真正离开当前落区时清除提示。 */
    leave(event) {
      if (!this.hover || this.hover.zone !== event.currentTarget) return;
      if (event.relatedTarget?.nodeType && event.currentTarget.contains(event.relatedTarget)) return;
      const rect = event.currentTarget.getBoundingClientRect();
      if (event.clientX >= rect.left && event.clientX < rect.right && event.clientY >= rect.top && event.clientY < rect.bottom) return;
      this.paint(null);
    }

    /** 清理拖动态后一次性提交有效移动。 */
    drop(event) {
      if (!this.active) return;
      event.preventDefault();
      event.stopPropagation();
      const next = this.target(event), ids = this.ids;
      this.end();
      if (next) this.options.move(ids, next.id, next.mode);
    }

    /** 结束、取消和无效松手使用相同清理。 */
    end() {
      this.paint(null);
      if (this.source) {
        this.source.removeEventListener('dragend', this.finish);
        this.source.removeAttribute('data-drag-count');
      }
      this.marked.forEach(item => item.classList.remove('dragging'));
      this.list.classList.remove('folder-reordering');
      this.marked = [];
      this.ids = [];
      this.source = this.blocked = null;
    }
  }

  return { bind: options => new FolderDrag(options) };
});
