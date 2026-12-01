/* """在隔离渲染窗口按像素回放拖动，验证排序、嵌套和悬停展开。""" */
'use strict';

module.exports = class FolderDragProbe {
  /** 复用冒烟夹具创建的三个文件夹。 */
  constructor(ids, row, click) {
    this.ids = ids;
    this.row = row;
    this.click = click;
    this.doc = row(ids[0]).ownerDocument;
    this.view = this.doc.defaultView;
  }

  /** 从指定文件夹开始内部拖动。 */
  start(id, also) {
    if (also) this.click(also);
    this.click(id, also ? { ctrlKey: true } : undefined);
    this.source = this.row(id);
    this.transfer = new this.view.DataTransfer();
    this.source.dispatchEvent(new this.view.DragEvent('dragstart', { bubbles: true, dataTransfer: this.transfer }));
  }

  /** 根据行的实时屏幕位置取指针坐标。 */
  point(id, ratio) {
    const rect = this.row(id).getBoundingClientRect();
    return { x: Math.floor(rect.left + rect.width / 2), y: Math.floor(rect.top + rect.height * ratio) };
  }

  /** 用实际命中元素发出动作，不指定目标行。 */
  send(type, point) {
    const hit = this.doc.elementFromPoint(point.x, point.y);
    hit.dispatchEvent(new this.view.DragEvent(type, { bubbles: true, cancelable: true,
      clientX: point.x, clientY: point.y, dataTransfer: this.transfer }));
  }

  /** 模拟松手或取消后的源端清理。 */
  end() {
    this.source.dispatchEvent(new this.view.DragEvent('dragend', { bubbles: true, dataTransfer: this.transfer }));
  }

  /** 将鼠标从排序线滑入同一行中央并落下。 */
  async edgeToCenter() {
    const [a, , c] = this.ids;
    this.start(a);
    this.row(c).scrollIntoView({ block: 'nearest' });
    const edge = this.point(c, 0.92), center = this.point(c, 0.5);
    this.send('dragover', edge);
    await new Promise(resolve => setTimeout(resolve, 240));
    this.send('dragover', edge);
    const stable = this.row(c).classList.contains('drag-after');
    this.send('dragover', center);
    const inside = this.row(c).matches('.drag-over:not(.drag-before):not(.drag-after)');
    this.send('drop', center);
    this.end();
    return stable && inside && this.row(c).nextElementSibling === this.row(a) && this.row(a).getAttribute('aria-level') === '2';
  }

  /** 落在真实行间空隙，检查显示顺序立即更新。 */
  sortInGap() {
    const [a, b, c] = this.ids;
    this.start(a);
    const gap = this.point(c, 0);
    gap.y = Math.floor((this.row(b).getBoundingClientRect().bottom + this.row(c).getBoundingClientRect().top) / 2);
    this.send('dragover', gap);
    const marked = this.row(c).matches('.drag-before') && !this.doc.querySelector('.folder-root-drop');
    this.send('drop', gap);
    this.end();
    return marked && this.row(b).nextElementSibling === this.row(a) && this.row(a).nextElementSibling === this.row(c);
  }

  /** 检查整组嵌套、防环与展开子树后的同级插入。 */
  multiAndOuterEdge() {
    const [a, b, c] = this.ids;
    this.start(b, a);
    this.send('dragover', this.point(c, 0.5));
    this.send('drop', this.point(c, 0.5));
    this.end();
    if (this.row(c).nextElementSibling !== this.row(a) || this.row(a).nextElementSibling !== this.row(b) ||
        this.row(a).getAttribute('aria-level') !== '2' || this.row(b).getAttribute('aria-level') !== '2') return false;
    this.start(c);
    this.send('dragover', this.point(a, 0.5));
    const blocked = !this.doc.querySelector('#folder-list .drag-over, #folder-list .drag-before, #folder-list .drag-after');
    this.send('drop', this.point(a, 0.5));
    this.end();
    if (!blocked || this.row(c).getAttribute('aria-level') !== '1') return false;
    this.start(a);
    const edge = this.point(c, 0.94);
    this.send('dragover', edge);
    const marked = this.row(b).classList.contains('drag-after') && this.row(b).style.getPropertyValue('--drop-depth') === '0';
    this.send('drop', edge);
    this.end();
    return marked && this.row(b).nextElementSibling === this.row(a) && this.row(a).getAttribute('aria-level') === '1';
  }

  /** 折叠夹只在中央展开，源节点保持连接并可取消。 */
  async expandFromCenter() {
    const [a, b, c] = this.ids;
    this.row(a).querySelector('.folder-toggle').click();
    this.start(c);
    this.send('dragover', this.point(a, 0.08));
    await new Promise(resolve => setTimeout(resolve, 700));
    const edgeClosed = !this.row(b);
    this.send('dragenter', this.point(a, 0.5));
    await new Promise(resolve => setTimeout(resolve, 700));
    const opened = !!this.row(b) && this.row(c) === this.source && this.source.isConnected;
    this.end();
    return edgeClosed && opened && !this.doc.querySelector('#folder-list .dragging, #folder-list .drag-over');
  }
};
