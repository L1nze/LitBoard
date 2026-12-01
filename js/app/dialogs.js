/* LitBoard 通用对话框：确认、输入和列表选择共用一份可等待状态。 */
(function (root, factory) {
  var api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (root) root.LitDialogs = api;
})(typeof window !== 'undefined' ? window : null, function () {
  'use strict';

  function create(options) {
    var state = null;
    var waitingReviews = [];
    function $(selector) { return options.$(selector); }
    function settle(value) {
      if (!state) return;
      var current = state;
      state = null;
      $('#dlg-mask').hidden = true;
      current.resolve(value);
      waitingReviews.splice(0).forEach(function (wake) { wake(); });
    }
    function cancel() {
      if (!state) return;
      settle(state.mode === 'confirm' ? false : null);
    }
    function open(input) {
      if (state) cancel();
      return new Promise(function (resolve) {
        var mode = input.list ? 'list' : (input.input ? 'input' : 'confirm');
        var opened = { resolve: resolve, mode: mode };
        state = opened;
        $('#dlg-title').textContent = input.title || options.T('确认');
        var body = $('#dlg-body');
        body.textContent = input.body || '';
        body.hidden = !input.body;
        var diff = $('#dlg-file-diff');
        diff.textContent = input.diff || '';
        diff.hidden = input.diff == null;
        var field = $('#dlg-input');
        field.hidden = !input.input;
        if (input.input) {
          field.placeholder = input.input.placeholder || '';
          field.value = input.input.value || '';
        }
        var list = $('#dlg-list');
        list.innerHTML = '';
        list.hidden = !input.list;
        if (input.list) {
          input.list.forEach(function (item) {
            var button = document.createElement('button');
            button.type = 'button';
            button.className = 'dlg-option';
            button.textContent = item.label;
            button.addEventListener('click', function () { settle(item.id); });
            list.appendChild(button);
          });
        }
        var ok = $('#dlg-ok');
        ok.hidden = mode === 'list';
        ok.textContent = input.okText || options.T('确定');
        ok.className = 'btn ' + (input.danger ? 'btn-danger-solid' : 'btn-primary');
        $('#dlg-mask').hidden = false;
        setTimeout(function () {
          if (state !== opened) return;
          if (mode === 'input') { field.focus(); field.select(); }
          else if (mode === 'list') { var first = list.querySelector('.dlg-option'); if (first) first.focus(); }
          else if (input.diff != null) $('#dlg-cancel').focus();
          else ok.focus();
        }, 0);
      });
    }
    /** 等上一份确认结束，再展示本次文件差异。 */
    async function reviewFile(title, body, diff, stopped) {
      if (stopped && stopped()) return false;
      if (state) {
        await new Promise(function (wake) { waitingReviews.push(wake); });
        return reviewFile(title, body, diff, stopped);
      }
      return open({ title: title, body: body, diff: diff, okText: options.T('应用修改') });
    }
    return {
      cancel: cancel,
      confirm: function (title, body, okText, danger) { return open({ title: title, body: body, okText: okText, danger: danger }); },
      reviewFile: reviewFile,
      mode: function () { return state ? state.mode : ''; },
      pick: function (title, body, items) { return open({ title: title, body: body, list: items }); },
      prompt: function (title, body, placeholder, value) { return open({ title: title, body: body, input: { placeholder: placeholder, value: value } }); },
      submit: function () {
        if (!state) return;
        settle(state.mode === 'input' ? $('#dlg-input').value : true);
      }
    };
  }

  return { create: create };
});
