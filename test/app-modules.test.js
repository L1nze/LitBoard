/* """核对域模块的双出口、加载顺序、参数注入和打包范围。""" */
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const root = path.resolve(__dirname, '..');
const app = fs.readFileSync(path.join(root,'js/app.js'),'utf8');
const html = fs.readFileSync(path.join(root,'index.html'),'utf8');
const registry = {};

/** 每份脚本仅可在主入口前加载一次。 */
function moduleSource(name) {
  const file = 'js/app/' + name;
  const tag = 'src="' + file + '"';
  assert.equal(html.split(tag).length, 2, file);
  assert.ok(html.indexOf(tag) < html.indexOf('src="js/app.js"'), file);
  return fs.readFileSync(path.join(root,file),'utf8');
}

/** 检查工厂用到的静态依赖及读写端口。 */
function checkPorts(source, name, method) {
  const entry = 'window.LitAppModules.' + name + '.' + method + '({';
  const call = app.split(entry);
  assert.equal(call.length, 2, name);
  const supplied = call[1].split('});')[0];
  const names = source.match(/const \{([^}]+)\} = ports;/)?.[1].split(',').map(s => s.trim()) || [];
  for (const match of source.matchAll(/ports\.(\w+)/g)) names.push(match[1]);
  const tokens = new Set(supplied.match(/[\w$]+/g));
  for (const param of names) assert.ok(tokens.has(param), name + ' 缺少 ' + param);
  for (const [,field] of source.matchAll(/ports\.(\w+)\s*=(?!=|>)/g)) {
    assert.ok(supplied.includes('set ' + field + '('), name + ' 缺少 setter ' + field);
  }
}

test('新增界面模块装配完整，导入不提前访问 DOM', () => {
  const context = vm.createContext({window:{LitAppModules: registry}});
  for (const file of fs.readdirSync(path.join(root,'js/app')).filter(f=>f.endsWith('.js'))) {
    const source = moduleSource(file);
    if (!source.includes('root.LitAppModules')) continue;
    const name = source.match(/root\.LitAppModules \|\|= \{\}\)\.(\w+)/)[1];
    assert.equal(registry[name], undefined, '重复注册 ' + name);
    vm.runInContext(source,context,{filename:file});
    const method = file.endsWith('-events.js') ? 'bind' : 'create';
    assert.equal(typeof registry[name][method], 'function');
    assert.equal(typeof require('../js/app/' + file)[method], 'function');
    checkPorts(source,name,method);
  }
  assert.equal(Object.keys(registry).length, [...app.matchAll(/window\.LitAppModules\./g)].length);
});

test('主程序、集成以及隔离冒烟文件在打包范围内', () => {
  const {files} = require('../package.json').build;
  for (const dir of ['js/app','electron/integrations','electron/smoke']) {
    for (const name of fs.readdirSync(path.join(root,dir))) {
      const file = dir + '/' + name;
      assert.ok(files.some(glob => path.matchesGlob(file,glob)), file);
    }
  }
});
