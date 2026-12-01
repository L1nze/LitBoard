/* """生成会话文件链接、定位上一份完整答复，并为聊天展示已保存文件。""" */
(function (root, factory) {
  var api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (root) root.LitAgentOutputs = api;
})(typeof window !== 'undefined' ? window : null, function () {
  'use strict';
  var prefix = 'litboard://open/output/';
  var idPattern = /^[A-Za-z0-9_-]{1,120}$/;
  var transform = /改写|修改|精简|翻译|整合|提炼|rewrite|translate|condense/i;
  var declinesSave = /(?:不要|不需要|不用|不必|无需|别)(?:再)?(?:保存|写入|落盘|导出)(?!到|在|至)|只在对话|(?:do not|don't) save/i;

  /** 文档使用默认查看器，运行型文件只定位。 */
  function openAction(name) {
    return /\.(?:md|markdown|txt|csv|tsv|bib|ris|json|xml|yaml|yml|toml|ini|log|tex|rst|rtf|pdf|epub|docx|xlsx|pptx|png|jpe?g|gif|webp|html?)$/i.test(name) ? 'open' : 'reveal';
  }

  /** 生成仅包含会话和登记标识的文件链接。 */
  function link(sessionId, id) {
    return idPattern.test(sessionId || '') && /^o[0-9a-f]{32}$/.test(id || '') ? prefix + sessionId + '/' + id : '';
  }

  /** 用主库条目及附件身份生成打开链接。 */
  function paperLink(paperId, attachmentId) {
    return idPattern.test(paperId || '') && idPattern.test(attachmentId || '') ? 'litboard://open/item-file/' + paperId + '/' + attachmentId : '';
  }

  /** 为已有会话附件生成内部链接。 */
  function attachmentLink(sessionId, file) {
    var match = /^附件[/\\]([^/\\<>:"|?*\x00-\x1f]+)$/.exec(String(file || ''));
    if (!match || match[1] === '.' || match[1] === '..' || !idPattern.test(sessionId || '')) return '';
    return 'litboard://open/session-file/' + sessionId + '/' + encodeURIComponent(match[1]).replace(/[()']/g, ch => '%' + ch.charCodeAt(0).toString(16).toUpperCase());
  }

  /** 解析链接并拒绝绝对路径和伪造协议。 */
  function parse(value) {
    var saved = /^litboard:\/\/open\/output\/([\w-]{1,120})\/(o[a-f0-9]{32})$/.exec(value);
    if (saved) return { sessionId: saved[1], id: saved[2] };
    var paper = /^litboard:\/\/open\/item-file\/([\w-]{1,120})\/([\w-]{1,120})$/.exec(value);
    if (paper) return { paperId: paper[1], attachmentId: paper[2] };
    var att = /^litboard:\/\/open\/session-file\/([\w-]{1,120})\/([^/?#]+)$/.exec(value);
    if (!att) return null;
    try {
      var file = '附件/' + decodeURIComponent(att[2]);
      return attachmentLink(att[1], file) === value ? { sessionId: att[1], file } : null;
    } catch (error) { return null; }
  }

  /** 用实际精读结果识别单篇论文。 */
  function sourcePaper(messages, turnId, frozenPaper) {
    var ids = new Set(), inspected = new Set(), request = '', uploaded = false;
    for (var msg of messages) {
      if (msg.turnId !== turnId) continue;
      if (msg.role === 'user' && !msg.synthetic) request = String(msg.content || '');
      if (msg.role !== 'tool' || msg.error) continue;
      if (['find_literature', 'read_work_fulltext'].includes(msg.name)) return '';
      if (msg.name === 'read_session_file') uploaded = true;
      if (msg.name === 'get_paper') {
        try { var id = JSON.parse(msg.content).id; if (id) inspected.add(id); } catch (error) { /* 无条目。 */ }
      }
      if (msg.name !== 'summarize_paper') continue;
      try {
        var read = JSON.parse(msg.content);
        if (read.paperId && read.pages?.length) ids.add(read.paperId);
      } catch (error) { /* 非正文结果不提供条目身份。 */ }
    }
    if (/调研报告|多篇|比较几篇|literature review|research report/i.test(request)) return '';
    if (ids.size) return ids.size === 1 ? Array.from(ids)[0] : '';
    if (!/(?:总结|精读|解读|梳理)|summari[sz]e/i.test(request)) return '';
    if (inspected.size) return inspected.size === 1 ? Array.from(inspected)[0] : '';
    return !uploaded && /这篇|本文|当前文献|this (?:paper|article)/i.test(request) ? frozenPaper || '' : '';
  }

  /** 只从当轮真人请求提取保存意图。 */
  function requestText(context) {
    return (context.messages || []).filter(m => m.turnId === context.turnId &&
      m.role === 'user' && (!m.synthetic || m.kind === 'steering'))
      .map(m => String(m.content || '').split('\n\n[参考文件')[0]).join('\n');
  }

  /** 明确要求保存上一份内容时直接取原文。 */
  function copyRequested(request) {
    if (transform.test(request)) return false;
    return /(?:保存|导出|落盘)(?:一下)?(?:上面|上述|刚才|上一条|前面)(?:的)?(?:内容|调研|答复|回答|报告|总结)|(?:把|将)(?:上面|上述|刚才|上一条)(?:的)?(?:内容|调研|答复|回答|报告|总结).{0,12}(?:保存|导出|落盘)|(?:save|export) (?:the |your )?(?:previous|above|last) (?:answer|response|report)/i.test(request);
  }

  /** 检查本轮之前的最后一份答复是否询问过保存。 */
  function offeredSave(context) {
    const messages = context.messages || [], start = messages.findIndex(m => m.turnId === context.turnId);
    const previous = messages.slice(0, start < 0 ? messages.length : start).findLast(m =>
      m.role === 'assistant' && !m.tool_calls?.length && !m.toolCalls?.length && m.content?.trim());
    return !!previous && /(?:保存|save).{0,90}[？?][*_\s]*$/i.test(previous.content.slice(-180));
  }

  /** 将对保存询问的肯定答复绑定到上一份原文。 */
  function acceptsOffer(context, request) {
    if (transform.test(request) || declinesSave.test(request)) return false;
    return /^(?:是[的]?|好[的啊]?|可以|确认|确定|(?:请|帮我)?保存|存吧|yes|ok|sure|save it)(?:吧|一下|下来|到|为|[，。！,.!\s]|$)/i.test(request.trim()) && offeredSave(context);
  }

  /** 仅将用户明确选定的会话位置视为已选。 */
  function choseSession(request) {
    if (/(?:不要|别|not|instead of).{0,15}(?:会话|对话|chat|session)/i.test(request)) return false;
    return /(?:本次?|当前|本|这个)?(?:会话|对话|聊天)(?:的)?(?:文件夹|目录)|^(?:就|按|用|就用)?默认(?:位置|文件夹|目录)?[。！.!\s]*$|(?:this|current) (?:chat|session|conversation) (?:folder|directory)/i.test(request);
  }

  /** 区分普通精读、明确保存和只在聊天中展示。 */
  function summaryIntent(context) {
    var all = context.messages || [], turn = all.filter(m => m.turnId === context.turnId);
    var request = requestText(context);
    if (!request) return '';
    if (offeredSave(context) && (declinesSave.test(request) || /^(?:不|不用了?|算了|不了|no)[。.!！\s]*$/i.test(request.trim()))) return 'chat';
    var read = turn.some(m => m.name === 'summarize_paper' && m.role === 'tool');
    if (!read && !/(?:总结|精读|解读|梳理).{0,18}(?:这篇|论文|文章)|summari[sz]e.{0,20}(?:paper|article)/i.test(request)) return '';
    if (declinesSave.test(request)) return 'chat';
    if (/(?:保存|另存|导出|落盘|落文件|写入|写到|存[到为成]|挂[到在为]|(?:创建|生成|输出|写|整理|总结)(?:成|为)?[^。！？\n]{0,18}(?:文件|附件)|(?:^|\s)(?:save|export|attach|write to)\b)/i.test(request)) return 'file';
    if (acceptsOffer(context, request)) return 'file';
    return /(?:综合调研|调研报告|文献综述|多篇比较|research report|literature review)/i.test(request) ? '' : 'ask';
  }

  /** 精读已结束时补上遗漏的保存询问。 */
  function finishAnswer(run) {
    var messages = run.core.messages, turnId = run.core.turnId, answer = messages[messages.length - 1];
    if (answer?.role !== 'assistant' || !answer.content?.trim() || summaryIntent({ messages, turnId }) !== 'ask') return;
    var evidence = messages.some(m => m.turnId === turnId && m.role === 'tool' && !m.error &&
      ['summarize_paper', 'read_session_file', 'get_research_work', 'read_work_fulltext', 'get_paper'].includes(m.name));
    if ((!evidence && answer.content.length < 160) || /(?:保存|save|export).{0,90}[？?]/i.test(answer.content.slice(-200))) return;
    answer.content += /[\u3400-\u9fff]/.test(answer.content) ? '\n\n是否保存？' : '\n\nWould you like to save this summary?';
  }

  /** 提取请求之前的完整答复，保留其排版与引用。 */
  function previousAnswer(context) {
    var messages = context.messages || [], failed = new Set();
    for (var i = messages.length - 1; i >= 0; i--) {
      var m = messages[i];
      if (m.turnId === context.turnId) continue;
      if (m.role === 'error') { failed.add(m.turnId); continue; }
      if (m.role !== 'assistant' || m.tool_calls?.length || m.toolCalls?.length || !m.content?.trim()) continue;
      if (m.partial || failed.has(m.turnId)) throw new Error('上一份回复未完成，请指明要保存的内容');
      var body = m.content, paperId = sourcePaper(messages, m.turnId, context.turnMeta?.[m.turnId]?.paper?.id);
      if (body.length < 140 && /(?:哪个(?:目录|文件夹)|保存到哪里|which (?:folder|directory)|where .*save).*[？?]/i.test(body)) continue;
      var paperSummary = !!summaryIntent({ messages, turnId: m.turnId });
      var text = paperId || paperSummary ? body.replace(/(?:\r?\n)+[^\n]{0,12}(?:是否(?:需要|要)?保存|是否(?:要|需要)?将这份总结保存|would you like (?:me )?to save)[^\n]{0,100}[？?]\s*$/i, '') : body;
      return { text, paperId, paperSummary };
    }
    throw new Error('当前会话没有可保存的上一份完整答复');
  }

  /** 在成功工具结果下提供可点击的文件名。 */
  function savedLinks(call, sessionId) {
    if (call.status !== 'ok' || !['edit_file', 'download_pdfs', 'add_pdfs_to_folder', 'build_graph', 'fetch_page'].includes(call.name)) return '';
    var result;
    try { result = JSON.parse(call.result); } catch (error) { return ''; }
    if (!result) return '';
    var items = [];
    if (call.name === 'edit_file' && result.saved && parse(result.link)?.sessionId === sessionId) items.push([result.name, result.link]);
    if (call.name === 'fetch_page' && parse(result.link)?.paperId) items.push([result.title || '网页快照', result.link]);
    if (call.name === 'add_pdfs_to_folder') (result.files || []).forEach(f => { if (parse(f.link)?.paperId) items.push([f.name, f.link]); });
    if (call.name !== 'edit_file') {
      var files = (Array.isArray(result.results) ? result.results : []).map(r => r && r.file).concat([result.snapshot, result.savedTo]);
      files.filter(file => typeof file === 'string').forEach(file => { var url = attachmentLink(sessionId, file); if (url) items.push([file.slice(3), url]); });
    }
    return items.map(([name, url]) => '[' + String(name).replace(/[\\[\]\x60*_<>]/g, '\\$&') + '](' + url + ')').join('\n\n');
  }

  /** 把文件链接放到最终回答，未收尾时紧跟工具结果。 */
  function displayLinks(messages, sessionId) {
    var placed = new Map(), pending = new Map();
    function place(msg, item) {
      if (!placed.has(msg)) placed.set(msg, new Set());
      if (!String(msg.content || '').includes(item.slice(item.lastIndexOf('](')))) placed.get(msg).add(item);
    }
    for (var msg of messages) {
      if (msg.role !== 'assistant') continue;
      var files = pending.get(msg.turnId) || [];
      for (var call of msg.toolCalls || []) {
        var text = savedLinks(call, sessionId);
        if (text) for (var item of text.split('\n\n')) files.push({ msg, item });
      }
      if (files.length && msg.content && !msg.toolCalls?.length && !msg.tool_calls?.length) {
        files.forEach(file => place(msg, file.item));
        pending.delete(msg.turnId);
      } else if (files.length) pending.set(msg.turnId, files);
    }
    for (var remaining of pending.values()) remaining.forEach(file => place(file.msg, file.item));
    return placed;
  }

  return { link, paperLink, attachmentLink, parse, openAction, requestText, copyRequested, acceptsOffer, choseSession,
    sourcePaper, summaryIntent, finishAnswer, previousAnswer, displayLinks };
});
