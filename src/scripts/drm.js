// Engines without DRM (WebKitGTK): when a site asks for protected video, tell the browser so it
// can offer to open the page in the default browser, then answer "not supported" like any
// browser without that key system would. Messages carry the per-launch secret (see key.js).
(() => {
  const token = '__LB_TOKEN__';
  let raw;
  try {
    const wv = window.chrome?.webview || window.webkit?.messageHandlers?.ipc;
    raw = wv.postMessage.bind(wv);
  } catch (_) {
    return;
  }
  const refuse = function requestMediaKeySystemAccess() {
    try { raw('k:' + token + ':drm'); } catch (_) {}
    return Promise.reject(new DOMException('Unsupported keySystem or supportedConfigurations.', 'NotSupportedError'));
  };
  try {
    Object.defineProperty(Navigator.prototype, 'requestMediaKeySystemAccess', { value: refuse, configurable: true, writable: true });
  } catch (_) {}
})();
