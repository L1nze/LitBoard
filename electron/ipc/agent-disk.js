/* """从主进程读取持久化审批策略，将文件操作绑定到真实会话和轮次。""" */
'use strict';

const { app, dialog, shell } = require('electron');
const ctx = require('./context.js');
const operations = require('../agent-operations.js');
const { createFileAccess } = require('../agent-file-access.js');
const permissions = require('../../js/agentpermissions.js');
const outputs = require('../agent-outputs.js');
let access;

/** 读取敏感位置前展示实际目标。 */
async function approveRead(target, input, searching = false) {
  const answer = await dialog.showMessageBox(ctx.mainWindow, {
    type: 'question', buttons: [ctx.T('取消'), ctx.T('允许读取')], defaultId: 0, cancelId: 0,
    message: searching ? ctx.T('允许递归检索此位置并将命中结果提供给模型？') : ctx.T('允许此会话将该位置的内容提供给模型？'),
    detail: [input.sessionTitle, target.title, target.file].filter(Boolean).join('\n')
  });
  return answer.response === 1;
}

/** 一次性选择保存位置，取消不产生输出。 */
async function chooseDestination(input) {
  const dir = await ctx.agentSessions.outputDirectory(input.sessionId);
  const answer = await dialog.showMessageBox(ctx.mainWindow, { type: 'question', message: ctx.T('将内容保存到哪个文件夹？'),
    detail: [input.sessionTitle, dir].join('\n'), buttons: [ctx.T('当前会话文件夹'), ctx.T('选择其他文件夹…'), ctx.T('取消')],
    defaultId: 0, cancelId: 2 });
  if (answer.response === 0) return { session: true };
  if (answer.response !== 1) return null;
  const picked = await dialog.showOpenDialog(ctx.mainWindow, { title: ctx.T('选择保存文件夹'), properties: ['openDirectory', 'createDirectory'] });
  return !picked.canceled && picked.filePaths[0] ? { path: picked.filePaths[0] } : null;
}

/** 验证持久化轮次并清理底层错误中的路径。 */
async function invoke(method, input) {
  const session = await ctx.agentSessions.fileContext(input.sessionId);
  if (!session || !session.turnId || session.turnId !== input.turnId) throw new Error(ctx.T('文件请求的会话轮次已失效'));
  try {
    const bound = Object.assign({}, input, { sessionTitle: session.title });
    const run = () => operations.run(bound, signal => access[method](bound, signal));
    const result = method === 'decide' && (bound.approved === true || bound.automatic === true)
      ? await ctx.agentSessions.writeOutput(bound.sessionId, bound.turnId, run) : await run();
    if (result.attachment) ctx.lastLibraryWriteAt = Date.now();
    return result;
  } catch (error) {
    if (error.code) throw new Error(ctx.T('文件访问失败') + ' (' + error.code + ')');
    throw error;
  }
}

/** 注册读取、预览、提交端点。 */
function register(sessionRoot) {
  access = createFileAccess({
    db: () => ctx.libraryDb, configDir: () => ctx.dataPathState.configDir, approveRead, chooseDestination,
    sessionDir: id => ctx.agentSessions.outputDirectory(id),
    mode: () => ctx.libraryDb.getSetting(permissions.key), documentsDir: () => app.getPath('documents'),
    sensitiveDirs: () => [ctx.dataPathState.configDir, ctx.dataPathState.libraryDir, sessionRoot(), app.getAppPath(),
      app.getPath('appData'), process.env.LOCALAPPDATA, process.env.SystemRoot, process.env.ProgramFiles,
      process.env['ProgramFiles(x86)']].filter(Boolean)
  });
  ctx.handle('agent-file:read', (_event, input) => invoke('read', input));
  ctx.handle('agent-file:search', (_event, input) => invoke('search', input));
  ctx.handle('agent-file:preview', (_event, input) => invoke('preview', input));
  ctx.handle('agent-file:decide', (_event, input) => invoke('decide', input));
  ctx.handle('agent-file:open-output', (_event, url) => outputs.open(url, ctx.agentSessions, ctx.libraryDb, shell));
}

module.exports = { register, revoke: id => access?.revoke(id), cancel: (id, turn) => access?.cancel(id, turn) };
