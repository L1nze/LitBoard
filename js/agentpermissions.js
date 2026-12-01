/* """定义助手的三档审批策略，输入栏与设置页共用一个持久化选项。""" */
(function (root, factory) {
  var api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (root) root.LitAgentPermissions = api;
})(typeof window !== 'undefined' ? window : null, function () {
  'use strict';

  var key = 'agentPermissionMode';
  var modes = [
    { id: 'ask', label: '请求批准', detail: '写入文件、变更文献库或调用联网工具前询问。' },
    { id: 'auto', label: '自动批准', detail: '日常读取、检索和新建普通文档自动执行，敏感操作需批准。' },
    { id: 'full', label: '完全访问', detail: '本机文件和已启用的联网工具直接执行。' }
  ];

  /** 旧库默认自动批准，无效值回退到询问。 */
  function normalize(value) {
    if (value == null || value === '') return 'auto';
    return modes.some(mode => mode.id === value) ? value : 'ask';
  }

  /** 按当前设置判断本次操作是否需要批准。 */
  function needsApproval(mode, action, sensitive) {
    mode = normalize(mode);
    return mode !== 'full' && (!!sensitive || (mode === 'ask' && !!action));
  }

  /** 在输入栏按钮上方展开三档选择。 */
  function openPicker(button, current, showMenu, choose, T) {
    var rect = button.getBoundingClientRect();
    var items = modes.map(mode => ({ label: T(mode.label), description: T(mode.detail),
      checked: mode.id === current, fn: () => choose(mode.id) }));
    showMenu(rect.left, rect.top, items, { anchor: rect, radio: true, trigger: button });
  }

  /** 联动输入栏菜单和设置页，写入成功才显示新档位。 */
  function bindPicker(desk, button, select, showMenu, T, onError) {
    var current = 'auto', revision = 0;
    function paint(value) {
      current = normalize(value);
      var item = modes.find(mode => mode.id === current);
      button.textContent = T(item.label);
      button.title = T('助手权限') + ' · ' + T(item.detail);
      button.setAttribute('aria-label', T('助手权限') + ' · ' + T(item.label));
      if (select) { select.value = current; select.title = T(item.detail); }
    }
    async function choose(id) {
      revision++;
      button.disabled = true;
      if (select) select.disabled = true;
      try { await desk.setSetting(key, id); paint(id); }
      catch (error) { paint(current); onError(error); }
      finally { button.disabled = false; if (select) select.disabled = false; }
    }
    button.addEventListener('click', function (event) {
      event.stopPropagation();
      openPicker(button, current, showMenu, choose, T);
    });
    if (select) bindSelect(select, T, choose);
    paint(current);
    desk.getSetting(key).then(value => { if (!revision) paint(value); }).catch(error => {
      if (!revision) paint('ask');
      onError(error);
    });
  }

  /** 从同一份选项生成设置页下拉框。 */
  function bindSelect(select, T, choose) {
    modes.forEach(function (mode) {
      var option = document.createElement('option');
      option.value = mode.id; option.textContent = T(mode.label); option.title = T(mode.detail);
      select.appendChild(option);
    });
    select.addEventListener('change', () => choose(select.value));
  }

  return { key, modes, normalize, needsApproval, bindPicker };
});
