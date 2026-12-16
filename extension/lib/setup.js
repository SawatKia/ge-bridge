// First-run guidance for the popup: which setup step comes next, in plain words.
// Classic script loaded by popup.html; pure, so tests/unit/setup.test.mjs can load it in Node.
var GeBridgeSetup = globalThis.GeBridgeSetup || (() => {
  const START_HINT = 'Start ge-bridge: double-click ge-bridge.exe on Windows. On Linux or macOS run ./ge-bridge in a terminal (or scripts/<os>/run.sh from the repo).';

  // `s` is the POPUP_STATE answer from background.js.
  // Returns { step, total, done, title, detail, action } where action names a popup button id or ''.
  function nextStep(s) {
    const total = 4;
    const state = s || {};
    const models = Array.isArray(state.scannedModels) ? state.scannedModels.filter((m) => m && m.id) : [];
    if (!state.serverUp) {
      return { step: 1, total, done: false, title: 'Start the ge-bridge server', detail: START_HINT, action: 'pingSrvBtn' };
    }
    if (!state.wsConnected) {
      return {
        step: 1,
        total,
        done: false,
        title: 'Pairing with the server',
        detail: state.lastHint || 'This happens by itself within about 20 seconds. If it does not, paste the token from `ge-bridge-cli token` under Advanced.',
        action: 'pingSrvBtn'
      };
    }
    if (!state.geminiTabs) {
      return {
        step: 2,
        total,
        done: false,
        title: 'Open Gemini Enterprise and sign in',
        detail: state.homeUrl
          ? 'Your home page is saved. Open it and keep the tab in a window that is not minimized.'
          : 'Open your organization’s Gemini Enterprise page (it looks like vertexaisearch.cloud.google/…/home/cid/…). ge-bridge learns the address from the tab.',
        action: 'openBtn'
      };
    }
    if (!state.homeUrl) {
      return {
        step: 2,
        total,
        done: false,
        title: 'Open your Gemini home page once',
        detail: 'A Gemini tab is open, but not on the home page with /home/cid/…?csesidx=… in its address. Open that page, or paste it under Advanced → Gemini URL.',
        action: 'openBtn'
      };
    }
    if (models.length === 0) {
      return {
        step: 3,
        total,
        done: false,
        title: 'Scan the models your tenant offers',
        detail: 'Do this before you connect a harness: most harnesses read the model list only once.',
        action: 'scanBtn'
      };
    }
    return {
      step: 4,
      total,
      done: true,
      title: 'Ready: connect your harness',
      detail: `Base URL http://${state.host || '127.0.0.1:8787'}/v1 (OpenAI) or http://${state.host || '127.0.0.1:8787'} (Anthropic). API key: \`ge-bridge-cli token\`, or the tray on Windows. ${models.length} models scanned.`,
      action: ''
    };
  }

  return { nextStep, START_HINT };
})();
