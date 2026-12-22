/* Every call into the native side. A failed call rejects with {title, checks, detail, pagesCreated}. */

const { invoke, Channel } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

export function channel(onMessage) {
  const it = new Channel();
  it.onmessage = onMessage;
  return it;
}

export const appState = () => invoke("app_state");
export const pageReady = () => invoke("page_ready");
export const windowAction = (action) => invoke("window_action", { action });
export const openUrl = (url) => invoke("open_url", { url });
export const rememberToken = (token, remember) => invoke("remember_token", { token, remember });
export const listContent = (token) => invoke("list_content", { token });
export const pickOutput = (current) => invoke("pick_output", { current });
export const unusedOutput = (path) => invoke("unused_output", { path });
export const pickPackage = () => invoke("pick_package");
export const inspectPackage = (path) => invoke("inspect_package", { path });
export const reveal = (path) => invoke("reveal", { path });
export const exportFromNotion = (params, onStep) => invoke("export_from_notion", { params, steps: channel(onStep) });
export const createInNotion = (params, onStep) => invoke("create_in_notion", { params, steps: channel(onStep) });
export const stopRun = () => invoke("stop_run");
export const checkForUpdate = () => invoke("check_for_update");
export const installUpdate = (onPercent) => invoke("install_update", { percent: channel(onPercent) });

export const on = (event, handler) => listen(event, ({ payload }) => handler(payload));
