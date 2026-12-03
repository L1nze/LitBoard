#!/usr/bin/env node
'use strict';

/* M4 性能基准采集：在隔离目录重复运行功能冒烟，收集分段计时并输出 P50/P95。
 * 指标：mainBootMs（主进程启动→页面加载完成）、libraryLoadMs（渲染层就绪时刻）、
 *       loadLibraryMs（整库读取）、saveLibraryMs（全量保存）。
 * 用法：node scripts/perf-baseline.js --rounds 5 --size 10000 [--electron 路径] [--output 新证据目录]。
 * 每轮使用新隔离库，默认空库。
 */

const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const { generateSyntheticLibrary } = require('./gen-synthetic-lib.js');

const projectRoot = path.resolve(__dirname, '..');
const rawArgs = process.argv.slice(2);
let rounds = 5;
let size = 0;
let warm = false;
let evidenceDir = '';
let electronPath = path.join(
  process.env.LOCALAPPDATA || '', 'LitBoardBuildTools', 'node_modules', 'electron', 'dist', 'electron.exe');
for (let i = 0; i < rawArgs.length; i++) {
  if (rawArgs[i] === '--rounds' && rawArgs[i + 1]) rounds = Math.max(1, Number(rawArgs[++i]) || 5);
  else if (rawArgs[i] === '--size' && rawArgs[i + 1]) size = Math.max(0, Number(rawArgs[++i]) || 0);
  else if (rawArgs[i] === '--output' && rawArgs[i + 1]) evidenceDir = path.resolve(rawArgs[++i]);
  else if (rawArgs[i] === '--warm') warm = true;
  else if (rawArgs[i] === '--electron' && rawArgs[i + 1]) electronPath = rawArgs[++i];
  else if (i === 0 && /^\d+$/.test(rawArgs[i])) rounds = Math.max(1, Number(rawArgs[i]) || 5);
  else if (i === 1 && !rawArgs[i].startsWith('--')) electronPath = rawArgs[i];
}

if (!fs.existsSync(electronPath)) {
  console.error('perf-baseline: 找不到 electron.exe（%s）', electronPath);
  process.exit(2);
}

const METRICS = ['mainBootMs', 'libraryLoadMs', 'loadLibraryMs', 'saveLibraryMs'];
const samples = [];
let fails = 0;

/** 回收本次分配的临时目录。 */
function cleanWorkDir(dir) {
  const absolute = path.resolve(dir);
  if (path.dirname(absolute) !== path.resolve(os.tmpdir()) || !path.basename(absolute).startsWith('litboard-perf-')) throw Error('Unexpected temp directory');
  fs.rmSync(absolute, { recursive: true, force: true, maxRetries: 8, retryDelay: 150 });
}

/** 在临时目录之外保留原始 JSON 与进程退出码。 */
function measureRound(workDir, udDir, name) {
  const resultFile = path.join(workDir, name + '.json');
  const proc = spawnSync(electronPath, ['.', '--user-data-dir=' + udDir], {
    cwd: projectRoot, encoding: 'utf8', timeout: 120000,
    env: { ...process.env, LITBOARD_SMOKE_TEST: '1', LITBOARD_SMOKE_RESULT: resultFile }
  });
  if (evidenceDir) {
    const status = { exe: path.resolve(electronPath), mode: warm ? 'warm' : 'cold', size, exitCode: proc.status, signal: proc.signal, error: proc.error?.message };
    fs.writeFileSync(path.join(evidenceDir, name + '-status.json'), JSON.stringify(status, null, 2), {flag:'wx'});
    if (fs.existsSync(resultFile)) fs.copyFileSync(resultFile, path.join(evidenceDir, name + '.json'), fs.constants.COPYFILE_EXCL);
  }
  if (proc.error) throw proc.error;
  const payload = JSON.parse(fs.readFileSync(resultFile, 'utf8'));
  if (proc.status !== 0) throw Error(payload.error || Object.keys(payload).filter(k => payload[k] === false).join(', ') || 'smoke failed');
  if (!METRICS.every(k => Number.isFinite(payload[k]) && payload[k] >= 0)) throw Error('missing numeric timing');
  return { payload, exitCode: proc.status };
}

async function run() {
  if (evidenceDir) fs.mkdirSync(evidenceDir); // 专用新目录，防止混入旧样本
  let sharedWorkDir = '';
  let sharedUdDir = '';
  if (warm) {
    sharedWorkDir = fs.mkdtempSync(path.join(os.tmpdir(), 'litboard-perf-warm-'));
    sharedUdDir = path.join(sharedWorkDir, 'ud');
    if (size > 0) await generateSyntheticLibrary(sharedUdDir, size, { ftsCount: Math.min(size, 200) });
    // 预热 1 轮（不计入样本）
    try {
      measureRound(sharedWorkDir, sharedUdDir, 'warmup');
    } catch (error) {
      cleanWorkDir(sharedWorkDir);
      throw error;
    }
  }
  for (let i = 0; i < rounds; i++) {
    const workDir = warm ? sharedWorkDir : fs.mkdtempSync(path.join(os.tmpdir(), 'litboard-perf-'));
    const udDir = warm ? sharedUdDir : path.join(workDir, 'ud');
    if (warm) {
      // 保留已预热的 litboard.sqlite，清理上一轮冒烟写入的配置与列状态，避免 UI 断言受污染
      fs.rmSync(path.join(udDir, 'integrations.json'), { force: true });
      fs.rmSync(path.join(udDir, 'Local Storage'), { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    } else if (size > 0) {
      await generateSyntheticLibrary(udDir, size, { ftsCount: Math.min(size, 200) });
    }
    try {
      const { payload } = measureRound(workDir, udDir, 'result-' + i);
      samples.push(payload);
      console.log('round %d: %s', i + 1, METRICS.map(function (m) { return m + '=' + payload[m]; }).join(' '));
    } catch (error) {
      fails++;
      console.error('round %d: FAILED (%s)', i + 1, error.message);
    }
    if (!warm) cleanWorkDir(workDir);
  }
  if (sharedWorkDir) cleanWorkDir(sharedWorkDir);

  if (!samples.length) {
    console.error('perf-baseline: 无有效样本');
    process.exit(1);
  }

  console.log('\n=== 基准汇总（mode=%s，size=%d，n=%d，失败 %d）===', warm ? 'warm' : 'cold', size, samples.length, fails);
  for (const metric of METRICS) {
    const values = samples.map(function (s) { return Number(s[metric]); }).filter(Number.isFinite);
    if (!values.length) continue;
    const line = metric.padEnd(16) +
      ' P50=' + percentile(values, 50) + 'ms' +
      ' P95=' + percentile(values, 95) + 'ms' +
      ' min=' + Math.min.apply(null, values) +
      ' max=' + Math.max.apply(null, values);
    console.log(line);
  }
  process.exit(fails > 0 ? 1 : 0);
}

function percentile(list, p) {
  const sorted = list.slice().sort(function (a, b) { return a - b; });
  const idx = Math.min(sorted.length - 1, Math.ceil((p / 100) * sorted.length) - 1);
  return sorted[Math.max(0, idx)];
}

run().catch(function (err) {
  console.error('perf-baseline:', err);
  process.exit(1);
});
