/* """引文网络按需加载与入口。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).graphPanel = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, toast } = ports;

  /* ===== M9 三期：引文网络双入口（右键菜单） ===== */

  /** 收集一组文献可作种子的调研身份（去重、截 50）；无身份时提示先补登记 */
  function researchSeedsForPapers(papers) {
    var seen = {};
    var seeds = [];
    (papers || []).forEach(function (p) {
      if (!p || p.deletedAt) return;
      (p.researchIds || []).forEach(function (rid) {
        if (!seen[rid]) { seen[rid] = true; seeds.push(rid); }
      });
    });
    return seeds.slice(0, 50);
  }

  /* ---- 引文网络组件按需加载 ----
   * vis-network.min.js（689KB）+ graphgen + graphview 只服务引文网络面板，却常驻
   * 启动首屏。改为首次构建时按依赖序注入 <script>（同源，CSP 不变），范式同
   * agentui.ensureMathJax：单例 Promise、失败置空允许重试。加载成功后补一次
   * LitGraphView.init（原启动期绑定，含面板关闭/导出/重建监听）。 */
  var graphLibsPromise = null;
  var graphViewInited = false;
  function ensureGraphLibs() {
    if (window.LitGraphView && window.LitGraphGen && window.vis && window.vis.Network) {
      return initGraphViewOnce();
    }
    if (graphLibsPromise) return graphLibsPromise;
    var sources = ['vendor/vis-network/vis-network.min.js', 'js/graphgen.js', 'js/graphview.js'];
    graphLibsPromise = new Promise(function (resolve, reject) {
      var index = 0;
      function loadNext() {
        if (index >= sources.length) {
          if (!(window.vis && window.vis.Network && window.LitGraphGen && window.LitGraphView)) {
            reject(new Error(T('引文网络组件加载失败')));
            return;
          }
          initGraphViewOnce().then(resolve, reject);
          return;
        }
        var script = document.createElement('script');
        script.src = sources[index++];
        script.onload = loadNext;
        script.onerror = function () { reject(new Error(T('引文网络组件加载失败'))); };
        document.head.appendChild(script);
      }
      loadNext();
    });
    // 加载失败后允许重试（下次构建再试一次）
    graphLibsPromise.catch(function () { graphLibsPromise = null; });
    return graphLibsPromise;
  }
  function initGraphViewOnce() {
    if (!graphViewInited && window.LitGraphView && desktop && desktop.researchGraph) {
      graphViewInited = true;
      window.LitGraphView.init({ desktop: desktop, toast: toast });
    }
    return Promise.resolve();
  }
  // 冒烟断言入口：smoke 直接 await window.LitBoardEnsureGraph() 后再探引文网络面板
  window.LitBoardEnsureGraph = function () { return ensureGraphLibs(); };

  function openGraphForPapers(papers) {
    if (!desktop || !desktop.researchGraph) { toast(T('引文网络需要桌面版')); return; }
    var seeds = researchSeedsForPapers(papers);
    if (!seeds.length) {
      toast(T('所选文献还没登记到调研库：请先在 设置 → 调研库 →「补登记文献库」，或通过 AI 助手收藏'));
      return;
    }
    var title = papers.length > 1 ? T('已选文献的引文网络') : (papers[0].title || T('引文网络')).slice(0, 40);
    ensureGraphLibs().then(function () {
      window.LitGraphView.build(seeds, title);
    }).catch(function (error) {
      toast('⚠ ' + (error && error.message || error));
    });
  }

  function buildFolderGraph(folder) {
    var papers = state.papers.filter(function (p) {
      return !p.deletedAt && (p.folderIds || []).indexOf(folder.id) !== -1;
    });
    openGraphForPapers(papers.slice(0, 200));
  }

  return { ensureGraphLibs, openGraphForPapers, buildFolderGraph };
});
