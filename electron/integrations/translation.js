/* """翻译服务、限流与结果缓存。""" */
'use strict';
const crypto = require('node:crypto');
const LitTranslate = require('../../js/translate.js');

/** 绑定当前实例的运行依赖。 */
function create({ request, DEFAULT_TRANSLATOR, translators, FREE_PROVIDER_LABELS, decrypt, loadRawConfig }) {
  function aliyunPercentEncode(value) {
    return encodeURIComponent(String(value)).replace(/[!'()*]/g, function (character) {
      return '%' + character.charCodeAt(0).toString(16).toUpperCase();
    });
  }

  function aliyunTranslationRequest(provider, credential, text, target) {
    const separator = credential.indexOf('@');
    const accessKeyId = separator > 0 ? credential.slice(0, separator).trim() : '';
    const accessKeySecret = separator > 0 ? credential.slice(separator + 1).trim() : '';
    if (!accessKeyId || !accessKeySecret) {
      throw new Error('阿里云机器翻译凭据格式应为 AccessKey ID@AccessKey Secret');
    }
    const parameters = {
      AccessKeyId: accessKeyId,
      Action: 'TranslateGeneral',
      Format: 'JSON',
      FormatType: 'text',
      Scene: 'general',
      SignatureMethod: 'HMAC-SHA1',
      SignatureNonce: crypto.randomUUID ? crypto.randomUUID() : crypto.randomBytes(16).toString('hex'),
      SignatureVersion: '1.0',
      SourceLanguage: 'auto',
      SourceText: text,
      TargetLanguage: target,
      Timestamp: new Date().toISOString().replace(/\.\d{3}Z$/, 'Z'),
      Version: '2018-10-12'
    };
    const canonical = Object.keys(parameters).sort().map(function (key) {
      return aliyunPercentEncode(key) + '=' + aliyunPercentEncode(parameters[key]);
    }).join('&');
    const stringToSign = 'POST&%2F&' + aliyunPercentEncode(canonical);
    parameters.Signature = crypto.createHmac('sha1', accessKeySecret + '&').update(stringToSign).digest('base64');
    return request(provider.url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded; charset=utf-8' },
      body: Object.keys(parameters).sort().map(function (key) {
        return aliyunPercentEncode(key) + '=' + aliyunPercentEncode(parameters[key]);
      }).join('&')
    });
  }

  // ============ 免费翻译接口（无需凭据，请求构建/解析在 js/translate.js） ============

  async function readTranslationBody(response, label) {
    const body = await response.text();
    let data = {};
    try { data = body ? JSON.parse(body) : {}; } catch (error) { throw new Error(label + '返回了无效 JSON'); }
    if (!response.ok) {
      const detail = (data && data.error && data.error.message) || (data && (data.message || data.Message)) || '';
      throw new Error(label + '请求失败（' + response.status + '）' + (detail ? '：' + detail : ''));
    }
    return data;
  }

  let cnkiTokenCache = { value: '', t: 0 };
  let cnkiTokenPromise = null;
  async function getCnkiToken() {
    // 令牌复用 4 分钟（zotero-pdf-translate 缓存 5 分钟，留安全余量）；
    // 并发分块下首个取令牌的请求在途时后来者共用同一 promise，不重复请求
    if (cnkiTokenCache.value && Date.now() - cnkiTokenCache.t < 4 * 60 * 1000) return cnkiTokenCache.value;
    if (!cnkiTokenPromise) {
      cnkiTokenPromise = (async function () {
        try {
          const tokenRequest = LitTranslate.buildCnkiTokenRequest();
          const response = await request(tokenRequest.url, tokenRequest.init);
          const token = LitTranslate.parseCnkiToken(await readTranslationBody(response, 'CNKI 学术翻译'));
          cnkiTokenCache = { value: token, t: Date.now() };
          return token;
        } finally {
          cnkiTokenPromise = null; // 失败/成功都允许下一轮重取
        }
      })();
    }
    return cnkiTokenPromise;
  }

  function cnkiWords(text) {
    const cipher = crypto.createCipheriv('aes-128-ecb', Buffer.from('4e87183cfd3a45fe', 'utf8'), null);
    return LitTranslate.toUrlSafeBase64(cipher.update(String(text), 'utf8', 'base64') + cipher.final('base64'));
  }

  async function translateFreeChunk(providerName, chunk, targetCode) {
    const label = FREE_PROVIDER_LABELS[providerName] || providerName;
    let parsed = null;
    if (providerName === 'google') {
      parsed = LitTranslate.parseGoogleText(await readTranslationBody(await request(LitTranslate.buildGoogleUrl(chunk, targetCode), { method: 'GET' }), label));
    } else if (providerName === 'tencent') {
      const req = LitTranslate.buildTencentRequest(chunk, targetCode);
      parsed = LitTranslate.parseTencentText(await readTranslationBody(await request(req.url, req.init), label));
    } else if (providerName === 'volc') {
      const req = LitTranslate.buildVolcRequest(chunk, targetCode);
      parsed = LitTranslate.parseVolcText(await readTranslationBody(await request(req.url, req.init), label));
    } else if (providerName === 'cnki') {
      const token = await getCnkiToken();
      const req = LitTranslate.buildCnkiRequest(cnkiWords(chunk), token);
      parsed = LitTranslate.parseCnkiText(await readTranslationBody(await request(req.url, req.init), label));
    } else if (providerName === 'mymemory') {
      parsed = LitTranslate.parseMyMemoryText(await readTranslationBody(await request(LitTranslate.buildMyMemoryUrl(chunk, targetCode), { method: 'GET' }), label));
    } else {
      throw new Error('未知免费翻译服务商：' + providerName);
    }
    if (!parsed || !String(parsed).trim()) throw new Error(label + '未返回结果');
    return String(parsed);
  }

  // 免费接口分块并发数：保守 2（总速率仍受服务商限制约束）。块间保持 200ms
  // 的请求起始间隔（与旧串行版的礼貌限速一致），重叠的只是上一块的网络往返。
  const TRANSLATE_CHUNK_CONCURRENCY = 2;
  const TRANSLATE_CHUNK_GAP_MS = 200;

  async function translateFreeText(providerName, text, config) {
    const spec = LitTranslate.FREE_SERVICES[providerName];
    const label = FREE_PROVIDER_LABELS[providerName] || providerName;
    if (text.length > spec.max) throw new Error(label + '单次不能超过 ' + spec.max + ' 个字符');
    const targetCode = LitTranslate.freeTargetCode(providerName, config.translatorTarget === 'en' ? 'en' : 'zh');
    const chunks = LitTranslate.splitChunks(text, spec.chunk);
    const outputs = new Array(chunks.length);
    let nextIndex = 0;
    let failed = false;
    // 下一次块请求的最早开始时刻：拿槽位时排入 200ms 后的队，保证任意两个
    // 请求的起始间隔 ≥200ms（首个块立即开始，与旧串行实现相同）。
    let startGate = Promise.resolve();
    const runWorker = async function () {
      while (!failed) {
        const index = nextIndex++;
        if (index >= chunks.length) return;
        const gate = startGate;
        startGate = gate.then(function () {
          return new Promise(function (resolve) { setTimeout(resolve, TRANSLATE_CHUNK_GAP_MS); });
        });
        await gate;
        try {
          outputs[index] = await translateFreeChunk(providerName, chunks[index], targetCode);
        } catch (error) {
          // 与旧串行实现一致的失败语义：任一块失败即整体失败，其余 worker
          // 完成手头块后不再拉取新块（至多多发一个已在途的请求）
          failed = true;
          throw error;
        }
      }
    };
    const workers = [];
    for (let w = 0; w < Math.min(TRANSLATE_CHUNK_CONCURRENCY, chunks.length); w++) workers.push(runWorker());
    await Promise.all(workers);
    return outputs.join('').trim();
  }

  async function requestTranslation(text, config, apiKey) {
    const providerName = translators[config.translatorProvider] ? config.translatorProvider : DEFAULT_TRANSLATOR;
    const provider = translators[providerName];
    if (provider.free) {
      return { provider: providerName, translation: await translateFreeText(providerName, text, config) };
    }
    if (!apiKey) throw new Error('请先在 设置 → 集成与服务 中填写划词翻译凭据');
    if (providerName === 'aliyun' && text.length > 5000) throw new Error('阿里云机器翻译单次不能超过 5000 个字符');
    if (providerName !== 'aliyun' && text.length > 12000) throw new Error('单次翻译不能超过 12000 个字符');
    if (providerName === 'aliyun') {
      const response = await aliyunTranslationRequest(provider, apiKey, text, config.translatorTarget === 'en' ? 'en' : 'zh');
      const body = await response.text();
      let data = {};
      try { data = body ? JSON.parse(body) : {}; } catch (error) { throw new Error('翻译服务返回了无效 JSON'); }
      if (!response.ok || (data.Code && String(data.Code) !== '200')) {
        throw new Error(data.Message || data.message || ('翻译服务请求失败（' + response.status + '）'));
      }
      const translated = data.Data && (data.Data.Translated || data.Data.translated);
      if (!translated || !String(translated).trim()) throw new Error('翻译服务未返回结果');
      return { provider: providerName, translation: String(translated).trim() };
    }
    const target = config.translatorTarget === 'en' ? 'English' : 'Simplified Chinese';
    const model = String(config.translatorModel || provider.model).trim() || provider.model;
    const response = await request(provider.url, {
      method: 'POST',
      headers: { Authorization: 'Bearer ' + apiKey, 'Content-Type': 'application/json' },
      body: JSON.stringify({
        model: model,
        temperature: 0.2,
        messages: [
          { role: 'system', content: 'Translate the user text into ' + target + '. Preserve academic terminology, citations, formulas, and paragraph breaks. Return only the translation.' },
          { role: 'user', content: text }
        ]
      })
    });
    const body = await response.text();
    let data = {};
    try { data = body ? JSON.parse(body) : {}; } catch (error) { throw new Error('翻译服务返回了无效 JSON'); }
    if (!response.ok) throw new Error((data.error && data.error.message) || ('翻译服务请求失败（' + response.status + '）'));
    const translated = data && data.choices && data.choices[0] && data.choices[0].message && data.choices[0].message.content;
    if (!translated || !String(translated).trim()) throw new Error('翻译服务未返回结果');
    return { provider: providerName, translation: String(translated).trim() };
  }

  /* 划词翻译结果 LRU：同段文字反复划词不再重复等待网络往返。键 =
   * provider+target+sha1(text)，只在内容完全命中时使用（部分命中不拼接）；
   * 故意不含模型名/凭据——切换模型或账号后沿用已缓存译文，划词场景可接受。
   * testTranslationConnection 不走此缓存（连接测试必须真实出网）。 */
  const TRANSLATION_CACHE_LIMIT = 200;
  const translationCache = new Map();
  function translationCacheKey(providerName, target, text) {
    return providerName + '\n' + (target === 'en' ? 'en' : 'zh') + '\n' +
      crypto.createHash('sha1').update(text, 'utf8').digest('hex');
  }
  function translationCacheGet(key) {
    if (!translationCache.has(key)) return undefined;
    const value = translationCache.get(key);
    translationCache.delete(key); // LRU：命中即移到最新端
    translationCache.set(key, value);
    return value;
  }
  function translationCachePut(key, value) {
    if (translationCache.has(key)) translationCache.delete(key);
    translationCache.set(key, value);
    if (translationCache.size > TRANSLATION_CACHE_LIMIT) {
      translationCache.delete(translationCache.keys().next().value); // 淘汰最旧
    }
  }

  async function translateText(input) {
    const text = String(input && input.text || '').trim();
    if (!text) throw new Error('请选择需要翻译的文字');
    const config = await loadRawConfig();
    const providerName = translators[config.translatorProvider] ? config.translatorProvider : DEFAULT_TRANSLATOR;
    const cacheKey = translationCacheKey(providerName, config.translatorTarget, text);
    const cached = translationCacheGet(cacheKey);
    if (cached !== undefined) return { provider: providerName, translation: cached };
    const result = await requestTranslation(text, config, decrypt(config.translatorApiKey));
    translationCachePut(cacheKey, result.translation);
    return result;
  }

  async function testTranslationConnection(input) {
    const current = await loadRawConfig();
    const providerName = translators[input && input.translatorProvider]
      ? input.translatorProvider
      : (translators[current.translatorProvider] ? current.translatorProvider : DEFAULT_TRANSLATOR);
    const config = {
      translatorProvider: providerName,
      translatorModel: String(input && input.translatorModel || '').trim(),
      translatorTarget: input && input.translatorTarget === 'en' ? 'en' : 'zh'
    };
    const supplied = String(input && input.translatorApiKey || '');
    const credential = supplied || decrypt(current.translatorApiKey);
    const sample = config.translatorTarget === 'en' ? '这是一次翻译连接测试。' : 'This is a translation connection test.';
    const result = await requestTranslation(sample, config, credential);
    return { ok: true, provider: result.provider, translation: result.translation };
  }

  return { translateText, testTranslationConnection };
}

module.exports = { create };
