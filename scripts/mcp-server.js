'use strict';

/* LitBoard 本地只读 MCP Server (JSON-RPC 2.0 over stdio) 与 CLI 入口。 */

const readline = require('node:readline');
const { createMcpHandlers } = require('../electron/mcp-core.js');
const pkg = require('../package.json');

function parseArgs(argv) {
  const out = { dataDir: '', cliTool: '', cliJson: '{}' };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--data-dir' && argv[i + 1]) out.dataDir = argv[++i];
    else if (argv[i] === '--cli' && argv[i + 1]) {
      out.cliTool = argv[++i];
      if (argv[i + 1] && !argv[i + 1].startsWith('--')) out.cliJson = argv[++i];
    }
  }
  return out;
}

function sendJson(obj) {
  process.stdout.write(JSON.stringify(obj) + '\n');
}

async function handleRpc(handlers, msg) {
  if (!msg || typeof msg !== 'object') return;
  const id = msg.id;
  const method = msg.method;
  if (method === 'notifications/initialized') return;
  try {
    if (method === 'initialize') {
      sendJson({
        jsonrpc: '2.0',
        id: id,
        result: {
          protocolVersion: '2024-11-05',
          capabilities: { tools: {} },
          serverInfo: { name: 'litboard-mcp', version: pkg.version }
        }
      });
      return;
    }
    if (method === 'ping') {
      sendJson({ jsonrpc: '2.0', id: id, result: {} });
      return;
    }
    if (method === 'tools/list') {
      sendJson({ jsonrpc: '2.0', id: id, result: { tools: handlers.tools } });
      return;
    }
    if (method === 'tools/call') {
      const name = msg.params && msg.params.name;
      const args = (msg.params && msg.params.arguments) || {};
      const data = await handlers.callTool(name, args);
      sendJson({
        jsonrpc: '2.0',
        id: id,
        result: { content: [{ type: 'text', text: JSON.stringify(data, null, 2) }] }
      });
      return;
    }
    if (id !== undefined) {
      sendJson({ jsonrpc: '2.0', id: id, error: { code: -32601, message: 'Method not found: ' + method } });
    }
  } catch (error) {
    if (id !== undefined) {
      sendJson({ jsonrpc: '2.0', id: id, error: { code: -32000, message: String(error && error.message || error) } });
    }
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const handlers = createMcpHandlers(opts.dataDir);
  if (opts.cliTool) {
    try {
      const result = await handlers.callTool(opts.cliTool, JSON.parse(opts.cliJson || '{}'));
      process.stdout.write(JSON.stringify(result, null, 2) + '\n');
    } catch (error) {
      process.stderr.write(String(error && error.message || error) + '\n');
      process.exitCode = 1;
    } finally {
      await handlers.close();
    }
    return;
  }
  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
  for await (const line of rl) {
    if (!line.trim()) continue;
    let msg;
    try { msg = JSON.parse(line); } catch (_e) {
      sendJson({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'Parse error' } });
      continue;
    }
    await handleRpc(handlers, msg);
  }
  await handlers.close();
}

if (require.main === module) main();
module.exports = { parseArgs: parseArgs, handleRpc: handleRpc };
