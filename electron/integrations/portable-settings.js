/* """便携设置加密和合并。""" */
'use strict';
const crypto = require('node:crypto');
const LitAgentCfg = require('../../js/agentcfg.js');

/** 绑定当前实例的运行依赖。 */
function create({ DEFAULT_TRANSLATOR, translators, encrypt, decrypt, storedShape, storedAgentProviders,
    agentMirror, writeRawConfig, deriveConfigKey }) {
  async function encryptSyncedConfig(value, password, envelopeVersion) {
    const salt = crypto.randomBytes(16);
    const iv = crypto.randomBytes(12);
    const key = await deriveConfigKey(password, salt);
    const cipher = crypto.createCipheriv('aes-256-gcm', key, iv);
    const data = Buffer.concat([cipher.update(JSON.stringify(value), 'utf8'), cipher.final()]);
    return JSON.stringify({ version: envelopeVersion === 2 ? 2 : 1, kdf: 'scrypt', salt: salt.toString('base64'), iv: iv.toString('base64'),
      tag: cipher.getAuthTag().toString('base64'), data: data.toString('base64') });
  }
  async function decryptSyncedConfig(value, password) {
    let envelope;
    try { envelope = JSON.parse(value); } catch (error) { throw new Error('配置同步文件不是有效 JSON'); }
    if (!envelope || (envelope.version !== 1 && envelope.version !== 2) || !envelope.salt || !envelope.iv || !envelope.tag || !envelope.data) {
      throw new Error('配置同步文件格式不受支持');
    }
    try {
      const key = await deriveConfigKey(password, Buffer.from(envelope.salt, 'base64'));
      const decipher = crypto.createDecipheriv('aes-256-gcm', key, Buffer.from(envelope.iv, 'base64'));
      decipher.setAuthTag(Buffer.from(envelope.tag, 'base64'));
      const decoded = JSON.parse(Buffer.concat([decipher.update(Buffer.from(envelope.data, 'base64')), decipher.final()]).toString('utf8'));
      if (!decoded || typeof decoded !== 'object' || Array.isArray(decoded)) throw new Error('配置同步内容无效');
      return decoded;
    } catch (error) { throw new Error('无法解密云端设置，请确认坚果云应用密码与加密时一致'); }
  }
  function syncedPortableSettings(value) {
    const source = value && typeof value === 'object' ? value : {};
    const result = {};
    if (source.trashRetentionDays != null) {
      const days = Number(source.trashRetentionDays);
      if (Number.isFinite(days) && days >= 0) result.trashRetentionDays = Math.min(3650, Math.trunc(days));
    }
    if (source.autoWriteBack != null) result.autoWriteBack = source.autoWriteBack === true;
    return result;
  }
  function syncedConfigPayload(raw, portableSettings) {
    const settings = syncedPortableSettings(portableSettings || raw);
    return {
      // payload version 2 adds portable behaviour settings.  The outer
      // envelope remains v1 by default for compatibility with existing files.
      version: 2,
      updatedAt: Number(raw.configUpdatedAt) || 0,
      translatorProvider: translators[raw.translatorProvider] ? raw.translatorProvider : DEFAULT_TRANSLATOR,
      translatorModel: String(raw.translatorModel || ''),
      translatorTarget: raw.translatorTarget === 'en' ? 'en' : 'zh',
      translatorApiKey: decrypt(raw.translatorApiKey),
      scigreatApiKey: decrypt(raw.scigreatApiKey),
      easyscholarApiKey: decrypt(raw.easyscholarApiKey),
      agentProviders: storedAgentProviders(raw).map(function (provider) {
        return Object.assign({}, provider, { apiKey: decrypt(provider.apiKey) });
      }),
      agentActiveProviderId: LitAgentCfg.normalizeConfig(raw).activeId,
      embedProvider: String(raw.embedProvider || ''),
      embedBaseUrl: String(raw.embedBaseUrl || ''),
      embedModel: String(raw.embedModel || ''),
      embedApiKey: decrypt(raw.embedApiKey),
      openalexEmail: String(raw.openalexEmail || ''),
      openalexApiKey: decrypt(raw.openalexApiKey),
      elsevierApiKey: decrypt(raw.elsevierApiKey),
      tinyfishApiKey: decrypt(raw.tinyfishApiKey),
      semanticscholarApiKey: decrypt(raw.semanticscholarApiKey),
      rankProvider: 'easyscholar' === raw.rankProvider ? 'easyscholar' : 'scigreat',
      zoteroWebDavFolder: String(raw.zoteroWebDavFolder || 'zotero'),
      renameTemplate: String(raw.renameTemplate || ''),
      proxyPrefix: String(raw.proxyPrefix || ''),
      trashRetentionDays: settings.trashRetentionDays,
      autoWriteBack: settings.autoWriteBack
    };
  }
  function syncedConfigContent(value) {
    return JSON.stringify({
      version: 2,
      translatorProvider: translators[value.translatorProvider] ? value.translatorProvider : DEFAULT_TRANSLATOR,
      translatorModel: String(value.translatorModel || ''),
      translatorTarget: value.translatorTarget === 'en' ? 'en' : 'zh',
      translatorApiKey: String(value.translatorApiKey || ''),
      scigreatApiKey: String(value.scigreatApiKey || ''),
      easyscholarApiKey: String(value.easyscholarApiKey || ''),
      agentProviders: Array.isArray(value.agentProviders) ? value.agentProviders : undefined,
      agentActiveProviderId: value.agentActiveProviderId,
      embedProvider: value.embedProvider,
      embedBaseUrl: value.embedBaseUrl,
      embedModel: value.embedModel,
      embedApiKey: value.embedApiKey,
      openalexEmail: value.openalexEmail,
      openalexApiKey: value.openalexApiKey,
      elsevierApiKey: value.elsevierApiKey,
      tinyfishApiKey: value.tinyfishApiKey,
      semanticscholarApiKey: value.semanticscholarApiKey,
      rankProvider: value.rankProvider === 'easyscholar' ? 'easyscholar' : 'scigreat',
      zoteroWebDavFolder: String(value.zoteroWebDavFolder || 'zotero'),
      renameTemplate: String(value.renameTemplate || ''),
      proxyPrefix: String(value.proxyPrefix || ''),
      trashRetentionDays: value.trashRetentionDays == null ? undefined : Number(value.trashRetentionDays),
      autoWriteBack: value.autoWriteBack == null ? undefined : value.autoWriteBack === true
    });
  }
  async function applySyncedConfig(raw, remote, options) {
    // 密钥字段采用“远端非空才覆盖”的合并策略：某台设备没填 Key 时，
    // 同步绝不能把另一台设备已配置的 Key 抹掉（这是多设备同步的安全底线）。
    if (remote && remote.translatorProvider && !translators[remote.translatorProvider]) {
      // 旧版本设备可能同步来已移除的服务商：回退默认并丢弃其凭据。
      remote = Object.assign({}, remote, { translatorProvider: DEFAULT_TRANSLATOR, translatorApiKey: '' });
    }
    const local = syncedConfigPayload(raw, options && options.portableSettings);
    const localProviders = new Map(local.agentProviders.map(function (provider) { return [provider.id, provider]; }));
    const remoteProviders = Array.isArray(remote.agentProviders) ? remote.agentProviders : local.agentProviders;
    const mergedProviders = remoteProviders.map(function (provider) {
      const previous = localProviders.get(provider.id);
      return Object.assign({}, provider, { apiKey: provider.apiKey || previous && previous.apiKey || '' });
    });
    const merged = Object.assign({}, remote, {
      translatorApiKey: remote.translatorApiKey || local.translatorApiKey,
      scigreatApiKey: remote.scigreatApiKey || local.scigreatApiKey,
      easyscholarApiKey: remote.easyscholarApiKey || local.easyscholarApiKey,
      agentProviders: mergedProviders,
      agentActiveProviderId: remote.agentActiveProviderId || local.agentActiveProviderId,
      embedProvider: remote.embedProvider != null ? remote.embedProvider : local.embedProvider,
      embedBaseUrl: remote.embedBaseUrl != null ? remote.embedBaseUrl : local.embedBaseUrl,
      embedModel: remote.embedModel != null ? remote.embedModel : local.embedModel,
      embedApiKey: remote.embedApiKey || local.embedApiKey,
      openalexEmail: remote.openalexEmail != null ? remote.openalexEmail : local.openalexEmail,
      openalexApiKey: remote.openalexApiKey || local.openalexApiKey,
      elsevierApiKey: remote.elsevierApiKey || local.elsevierApiKey,
      tinyfishApiKey: remote.tinyfishApiKey || local.tinyfishApiKey,
      semanticscholarApiKey: remote.semanticscholarApiKey || local.semanticscholarApiKey,
      // v1 payloads predate these settings; absent values must not reset a
      // device's existing behaviour configuration.
      renameTemplate: remote.renameTemplate != null ? remote.renameTemplate : local.renameTemplate,
      proxyPrefix: remote.proxyPrefix != null ? remote.proxyPrefix : local.proxyPrefix,
      trashRetentionDays: remote.trashRetentionDays != null ? Number(remote.trashRetentionDays) : local.trashRetentionDays,
      autoWriteBack: remote.autoWriteBack != null ? remote.autoWriteBack === true : local.autoWriteBack
    });
    const matchesRemote = syncedConfigContent(merged) === syncedConfigContent(remote);
    const storedKey = function (value, current) {
      const plain = String(value || '');
      if (!plain) return '';
      return decrypt(current) === plain ? current : encrypt(plain);
    };
    const next = Object.assign({}, raw, {
      translatorProvider: translators[merged.translatorProvider] ? merged.translatorProvider : DEFAULT_TRANSLATOR,
      translatorModel: String(merged.translatorModel || ''),
      translatorTarget: merged.translatorTarget === 'en' ? 'en' : 'zh',
      translatorApiKey: storedKey(merged.translatorApiKey, raw.translatorApiKey || ''),
      scigreatApiKey: storedKey(merged.scigreatApiKey, raw.scigreatApiKey || ''),
      easyscholarApiKey: storedKey(merged.easyscholarApiKey, raw.easyscholarApiKey || ''),
      embedProvider: String(merged.embedProvider || ''),
      embedBaseUrl: String(merged.embedBaseUrl || ''),
      embedModel: String(merged.embedModel || ''),
      embedApiKey: storedKey(merged.embedApiKey, raw.embedApiKey || ''),
      openalexEmail: String(merged.openalexEmail || ''),
      openalexApiKey: storedKey(merged.openalexApiKey, raw.openalexApiKey || ''),
      elsevierApiKey: storedKey(merged.elsevierApiKey, raw.elsevierApiKey || ''),
      tinyfishApiKey: storedKey(merged.tinyfishApiKey, raw.tinyfishApiKey || ''),
      semanticscholarApiKey: storedKey(merged.semanticscholarApiKey, raw.semanticscholarApiKey || ''),
      rankProvider: merged.rankProvider === 'easyscholar' ? 'easyscholar' : 'scigreat',
      zoteroWebDavFolder: String(merged.zoteroWebDavFolder || raw.zoteroWebDavFolder || 'zotero'),
      renameTemplate: String(merged.renameTemplate != null ? merged.renameTemplate : raw.renameTemplate || '').trim(),
      proxyPrefix: String(merged.proxyPrefix != null ? merged.proxyPrefix : raw.proxyPrefix || '').trim(),
      trashRetentionDays: merged.trashRetentionDays == null ? raw.trashRetentionDays : Math.max(0, Math.min(3650, Number(merged.trashRetentionDays) || 0)),
      autoWriteBack: merged.autoWriteBack != null ? merged.autoWriteBack === true : raw.autoWriteBack,
      configUpdatedAt: matchesRemote
        ? Number(remote.updatedAt) || 0
        : Math.max(Number(remote.updatedAt) || 0, Number(raw.configUpdatedAt) || 0) + 1
    });
    next.agentProviders = merged.agentProviders.map(function (provider) {
      const current = storedAgentProviders(raw).find(function (item) { return item.id === provider.id; });
      return storedShape(Object.assign({}, provider, { apiKey: storedKey(provider.apiKey, current && current.apiKey) }));
    });
    Object.assign(next, agentMirror(next.agentProviders, merged.agentActiveProviderId));
    if (JSON.stringify(next) !== JSON.stringify(raw)) await writeRawConfig(next);
    return next;
  }

  return { encryptSyncedConfig, decryptSyncedConfig, syncedConfigPayload, syncedConfigContent,
    applySyncedConfig };
}

module.exports = { create };
