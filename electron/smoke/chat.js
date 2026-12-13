/* """聊天组件挂载与数学排版冒烟。由主进程在隔离窗口执行。""" */
/* global window, document, PointerEvent, MouseEvent */
'use strict';

/** 核验聊天组件挂载与数学排版。 */
module.exports = async function chat(input) {
  Object.assign(input.result, {
    // AI 对话层渲染冒烟：隔离容器强制挂载 assistant-ui（无需 Key），用含
    // text/reasoning/tool-call 三种 part 的真实消息驱动渲染——组件 API 漂移、
    // part props 形态错误、渲染崩溃都在这里拦截（必须渲染出消息 DOM）
    agentChatRendered: await (async function () {
      try {
        if (!window.LitAgentChat) return false;
        const probe = document.createElement('div');
        document.body.appendChild(probe);
        const messages = [
          {
            id: 't1:u1', role: 'user',
            content: [{ type: 'text', text: '找电池文献' }],
            metadata: { custom: { turnId: 't1', forkIndex: 0 } }
          },
          {
            // H1 回归：同轮第二条 user 消息（工具注入的截图形态）——快照 id 必须唯一，
            // 重复 id 会让 MessageRepository 抛错进错误边界
            id: 't1:u2', role: 'user',
            content: [{ type: 'text', text: '[已附加页面截图]' }],
            metadata: { custom: { turnId: 't1', synthetic: true } }
          },
          {
            id: 't1:a1', role: 'assistant',
            content: [
              { type: 'reasoning', text: '先检索……' },
              { type: 'text', text: '**结果**如下' },
              { type: 'tool-call', toolCallId: 'c1', toolName: 'search_papers', args: { query: 'x' }, argsText: '{"query":"x"}', result: '{"works":[]}' }
            ],
            metadata: { custom: { turnId: 't1', forkIndex: 2 } }
          }
        ];
        const fileUrl = window.LitAgentOutputs.link('chat', 'o' + 'a'.repeat(32));
        const fileCall = { name: 'edit_file', callId: 'save', status: 'ok', result: JSON.stringify({ saved: true, name: '调研报告.md', link: fileUrl }) };
        const savedReply = window.LitAgentSnapshot.convertRun({ id: 'chat', core: { messages: [
          { role: 'assistant', turnId: 't', toolCalls: [fileCall] }, { role: 'assistant', turnId: 't', content: '已保存。' }] } });
        messages[2].content.push(savedReply[1].content.at(-1));
        const forkedMessages = [];
        window.LitAgentChat.mount(probe, {
          getSnapshot: function () { return { messages: messages, isRunning: false }; },
          subscribe: function (cb) {
            setTimeout(function () { cb({ messages: messages, isRunning: false }); }, 0);
            return function () {};
          },
          T: function (s) { return s; },
          sendSuggestion: function () {}, retry: function () {},
          onFork: function (input) { forkedMessages.push(input.messageId); },
          onCancel: function () {}, onNew: function () {}, onEdit: function () {}, onReload: function () {}
        });
        await new Promise(function (resolve) { setTimeout(resolve, 500); });
        let ok = !!probe.querySelector('.aui-root') && !!probe.querySelector('.aui-composer') &&
          !!probe.querySelector('a[data-internal="1"][href="' + fileUrl + '"]') &&
          !!probe.querySelector('.aui-md') &&            // 正文 part 真的渲染了
          !!probe.querySelector('.aui-tool-name') &&     // 工具卡渲染了
          !probe.querySelector('.aui-crash');            // 没有落到错误边界
        // H2 端到端：悬停消息 →「编辑」可见 → 点击必须出现编辑输入框（此前只挂了
        // 按钮没挂编辑组件，点了原文仍只读、编辑重发走不通）；合成消息不出现编辑钮。
        // autohide 的 hover 态挂在 MessagePrimitive.Root 元素上（enter 类事件不冒泡，
        // 模拟悬停要发到它本人）：Root 自 v1.0.14 起就是最外层 .aui-msg.user 容器
        // （气泡内层 div 只是老结构的兼容回退）
        if (ok) {
          const userRoot = probe.querySelector('.aui-msg.user') ||
            probe.querySelector('.aui-msg.user .aui-bubble > div') ||
            probe.querySelector('.aui-msg.user .aui-bubble');
          if (userRoot) {
            userRoot.dispatchEvent(new PointerEvent('pointerenter', { bubbles: false }));
            userRoot.dispatchEvent(new MouseEvent('mouseenter', { bubbles: false }));
            userRoot.dispatchEvent(new PointerEvent('pointerover', { bubbles: true }));
          }
          await new Promise(function (resolve) { setTimeout(resolve, 400); });
          const editBtn = Array.prototype.slice.call(probe.querySelectorAll('.aui-msg.user .aui-act'))
            .find(function (btn) { return btn.textContent === '编辑'; });
          ok = !!editBtn;                                  // 真人消息悬停后有编辑钮
          if (ok) {
            const buttons = Array.from(probe.querySelectorAll('.aui-fork'));
            buttons.forEach(function (button) { button.click(); });
            ok = buttons.length === 2 && forkedMessages.join(',') === 't1:u1,t1:a1' &&
              buttons.every(function (button) { return button.textContent === '从此处分叉'; });
          }
          if (ok) {
            editBtn.click();
            await new Promise(function (resolve) { setTimeout(resolve, 400); });
            ok = !!probe.querySelector('.aui-edit-wrap textarea'); // 编辑框真的出现
            const cancelBtn = probe.querySelector('.aui-edit-wrap .aui-send');
            if (cancelBtn) { cancelBtn.click(); await new Promise(function (r) { setTimeout(r, 200); }); }
          }
        }
        // 输入区必须钉在面板底部：曾因 .agent-body 自身滚动 + 高度按内容收缩，
        // 输入框浮在半空、下面留一大片空白。这里用**真实样式链**量几何：
        // 给探针加 .agent-chat-root 并固定高度，输入区底边须与容器底边基本齐平
        // （若 composer 落回滚动视口内、或链上某层不再拉伸，gap 会立刻变大）。
        if (ok) {
          try {
            const box = document.createElement('div');
            box.className = 'agent-chat-root';
            box.style.cssText = 'position:fixed;left:-9999px;top:0;width:320px;height:600px;';
            document.body.appendChild(box);
            const unmountProbe = window.LitAgentChat.mount(box, {
              getSnapshot: function () { return { messages: messages, isRunning: false }; },
              subscribe: function () { return function () {}; },
              T: function (s) { return s; },
              sendSuggestion: function () {}, retry: function () {},
              onCancel: function () {}, onNew: function () {}, onEdit: function () {}, onReload: function () {}
            });
            await new Promise(function (resolve) { setTimeout(resolve, 400); });
            const wrap = box.querySelector('.aui-composer-wrap');
            const gap = wrap
              ? Math.abs(box.getBoundingClientRect().bottom - wrap.getBoundingClientRect().bottom)
              : NaN;
            ok = !!wrap && gap <= 3;
            unmountProbe();
            box.remove();
          } catch (error) { ok = false; }
        }
        probe.remove();
        return ok;
      } catch (error) { return String(error && error.message || error); }
    })(),
    // 聊天公式渲染端到端：LitMarkdown 出 .lb-math/.lb-math-block → agentui 的
    // typesetMath 懒加载 vendor/mathjax/tex-svg.js；SVG 引用的字形必须在 SVG 内有定义，
    // 否则只生成空壳节点，隐藏辅助 MathML 后公式会彻底不可见。
    chatMathRendered: await (async function () {
      try {
        if (!window.LitAgentUi || !window.LitAgentUi.typesetMath || !window.LitMarkdown) return false;
        const probe = document.createElement('div');
        probe.className = 'aui-md';
        const slash = String.fromCharCode(92);
        probe.innerHTML = window.LitMarkdown.render('行内 $x_1 + y_2 = z_3$ 与块级 $$E = mc^2$$ 结束') +
          window.LitMarkdown.render('粗体 $' + slash + 'boldsymbol{' + slash + 'sigma}$');
        document.body.appendChild(probe);
        const done = await window.LitAgentUi.typesetMath(probe);
        const inline = probe.querySelector('.lb-math:not(.lb-math-block) mjx-container');
        const svg = inline && inline.querySelector('svg');
        const boldSvg = probe.querySelector('p:last-child .lb-math svg');
        const glyphsVisible = Array.from(probe.querySelectorAll('.lb-math svg')).every(function (formula) {
          const ids = new Set(Array.from(formula.querySelectorAll('defs [id]')).map(function (node) { return node.id; }));
          const uses = Array.from(formula.querySelectorAll('use'));
          return uses.length > 0 && uses.every(function (node) {
            return ids.has(String(node.getAttribute('xlink:href') || '').slice(1));
          });
        });
        const ok = done === true &&
          !!inline && !!svg &&
          Math.abs(inline.getBoundingClientRect().width - svg.getBoundingClientRect().width) < 2 &&
          !!probe.querySelector('.lb-math-block mjx-container') && glyphsVisible &&
          !!boldSvg && !!boldSvg.querySelector('defs path[id*="-TEX-BI-"]');
        probe.remove();
        return ok;
      } catch (error) { return false; }
    })(),
  });
};
